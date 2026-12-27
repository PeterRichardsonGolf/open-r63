//! Maps 32-bit PE images into a [`GuestMemory`]: headers and sections at the preferred base
//! (or a free 64 KiB-aligned base, with relocations applied), plus export and import tables.

use std::collections::HashMap;

use guest_mem::{GuestMemory, MemError, Prot};
use object::LittleEndian as LE;
use object::pe::{
    IMAGE_DIRECTORY_ENTRY_TLS, IMAGE_REL_BASED_ABSOLUTE, IMAGE_REL_BASED_HIGHLOW, ImageNtHeaders32,
};
use object::read::pe::{ImageNtHeaders, ImageOptionalHeader, ImageThunkData, PeFile32};
use thiserror::Error;

/// Lowest base tried when the preferred base is taken.
const RELOCATE_ABOVE: u32 = 0x1000_0000;
const IMAGE_ALIGN: u32 = 0x1_0000;

#[derive(Debug, Error)]
pub enum LoadError {
    #[error("PE parse error: {0}")]
    Parse(#[from] object::Error),
    #[error("guest memory: {0}")]
    Mem(#[from] MemError),
    #[error("no room for a {size:#x}-byte image")]
    NoRoom { size: u32 },
    #[error("image needs relocation but has no relocation table")]
    NotRelocatable,
    #[error("unsupported relocation type {kind} at RVA {rva:#x}")]
    BadRelocation { kind: u16, rva: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportSymbol {
    Name(String),
    Ordinal(u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// Lowercase DLL name, e.g. `msvcr71.dll`.
    pub dll: String,
    pub symbol: ImportSymbol,
    /// Guest address of the IAT slot to fill.
    pub iat: u32,
}

#[derive(Debug, Clone)]
pub struct LoadedImage {
    pub name: String,
    pub base: u32,
    pub preferred_base: u32,
    pub size: u32,
    pub entry: Option<u32>,
    /// `IMAGE_FILE_DLL` is set: the entry point is `DllMain`, not the program's start.
    pub is_dll: bool,
    /// Export name (verbatim, MSVC-mangled where applicable) -> guest address.
    pub exports: HashMap<String, u32>,
    /// Forwarded export name -> (target DLL as written, no extension needed; target symbol,
    /// `#n` for a forward by ordinal). Proxy DLLs such as the DARE chain are made of these.
    pub forwarders: HashMap<String, (String, String)>,
    pub imports: Vec<Import>,
    /// The image's static thread-local storage (`__declspec(thread)`), if it has any.
    pub tls: Option<StaticTls>,
}

/// An image's TLS directory: what every thread needs a private copy of, as guest addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticTls {
    /// The initialised bytes a thread's copy starts with.
    pub template: u32,
    pub template_len: u32,
    /// Zero bytes after them.
    pub zero_fill: u32,
    /// Where the loader stores the module's TLS index.
    pub index_at: u32,
    /// The zero-terminated list of callbacks (0: none).
    pub callbacks: u32,
}

pub fn load_image(
    mem: &mut GuestMemory,
    name: &str,
    bytes: &[u8],
) -> Result<LoadedImage, LoadError> {
    let pe = PeFile32::parse(bytes)?;
    let nt = pe.nt_headers();
    let opt = nt.optional_header();
    let preferred_base = opt.image_base() as u32;
    let size = opt.size_of_image();
    let base = if mem.is_mapped(preferred_base, 1)
        || mem.find_free(size, IMAGE_ALIGN, preferred_base) != Some(preferred_base)
    {
        mem.find_free(size, IMAGE_ALIGN, RELOCATE_ABOVE)
            .ok_or(LoadError::NoRoom { size })?
    } else {
        preferred_base
    };

    // Protections are recorded but not enforced yet (see guest-mem), so map the image once.
    mem.map(base, size, Prot::RWX)?;
    let headers = opt.size_of_headers() as usize;
    mem.write_bytes(base, &bytes[..headers.min(bytes.len())])?;
    for section in pe.section_table().iter() {
        let va = section.virtual_address.get(LE);
        let raw_off = section.pointer_to_raw_data.get(LE) as usize;
        let raw_len = section.size_of_raw_data.get(LE) as usize;
        let vsize = section.virtual_size.get(LE) as usize;
        let take = raw_len.min(if vsize == 0 { raw_len } else { vsize });
        if take > 0 {
            let end = (raw_off + take).min(bytes.len());
            mem.write_bytes(base + va, &bytes[raw_off.min(end)..end])?;
        }
    }

    if base != preferred_base {
        let delta = base.wrapping_sub(preferred_base);
        let sections = pe.section_table();
        let mut blocks = pe
            .data_directories()
            .relocation_blocks(bytes, &sections)?
            .ok_or(LoadError::NotRelocatable)?;
        while let Some(block) = blocks.next()? {
            for reloc in block {
                match reloc.typ {
                    IMAGE_REL_BASED_ABSOLUTE => {}
                    IMAGE_REL_BASED_HIGHLOW => {
                        let at = base + reloc.virtual_address;
                        let v = mem.read_u32(at)?;
                        mem.write_u32(at, v.wrapping_add(delta))?;
                    }
                    kind => {
                        return Err(LoadError::BadRelocation {
                            kind,
                            rva: reloc.virtual_address,
                        });
                    }
                }
            }
        }
    }

    let mut exports = HashMap::new();
    let mut forwarders = HashMap::new();
    if let Some(table) = pe.export_table()? {
        for export in table.exports()? {
            let Some(name) = export.name else { continue };
            let name = String::from_utf8_lossy(name).into_owned();
            match export.target {
                object::read::pe::ExportTarget::Address(rva) => {
                    exports.insert(name, base + rva);
                }
                object::read::pe::ExportTarget::ForwardByName(dll, sym) => {
                    forwarders.insert(
                        name,
                        (
                            String::from_utf8_lossy(dll).into_owned(),
                            String::from_utf8_lossy(sym).into_owned(),
                        ),
                    );
                }
                object::read::pe::ExportTarget::ForwardByOrdinal(dll, ord) => {
                    forwarders.insert(
                        name,
                        (String::from_utf8_lossy(dll).into_owned(), format!("#{ord}")),
                    );
                }
            }
        }
    }

    let mut imports = Vec::new();
    if let Some(table) = pe.import_table()? {
        let mut descriptors = table.descriptors()?;
        while let Some(desc) = descriptors.next()? {
            let dll = String::from_utf8_lossy(table.name(desc.name.get(LE))?).to_ascii_lowercase();
            let first_thunk = desc.first_thunk.get(LE);
            let lookup = match desc.original_first_thunk.get(LE) {
                0 => first_thunk,
                n => n,
            };
            let mut thunks = table.thunks(lookup)?;
            let mut i = 0u32;
            while let Some(thunk) = thunks.next::<ImageNtHeaders32>()? {
                let symbol = if thunk.is_ordinal() {
                    ImportSymbol::Ordinal(thunk.ordinal())
                } else {
                    ImportSymbol::Name(
                        String::from_utf8_lossy(table.hint_name(thunk.address())?.1).into_owned(),
                    )
                };
                imports.push(Import {
                    dll: dll.clone(),
                    symbol,
                    iat: base + first_thunk + 4 * i,
                });
                i += 1;
            }
        }
    }

    // Read back from the mapped image: its addresses are relocated with everything else.
    let tls = match pe
        .data_directory(IMAGE_DIRECTORY_ENTRY_TLS)
        .map(|d| d.virtual_address.get(LE))
    {
        None | Some(0) => None,
        Some(rva) => {
            let field = |i: u32| mem.read_u32(base + rva + 4 * i);
            let (start, end) = (field(0)?, field(1)?);
            Some(StaticTls {
                template: start,
                template_len: end.saturating_sub(start),
                index_at: field(2)?,
                callbacks: field(3)?,
                zero_fill: field(4)?,
            })
        }
    };

    let entry = match opt.address_of_entry_point() {
        0 => None,
        rva => Some(base + rva),
    };
    let is_dll = nt.file_header().characteristics.get(LE) & object::pe::IMAGE_FILE_DLL != 0;
    Ok(LoadedImage {
        name: name.to_owned(),
        base,
        preferred_base,
        size,
        entry,
        is_dll,
        exports,
        forwarders,
        imports,
        tls,
    })
}

/// Writes `resolve(import)` into every IAT slot of `img`.
pub fn bind_imports(
    mem: &mut GuestMemory,
    img: &LoadedImage,
    resolve: &mut dyn FnMut(&Import) -> u32,
) -> Result<(), LoadError> {
    for import in &img.imports {
        mem.write_u32(import.iat, resolve(import))?;
    }
    Ok(())
}
