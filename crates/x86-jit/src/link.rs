//! Module linker: loads translated PE images, binds their imports, and runs `DllMain`.
//!
//! Import resolution order for `dll!name`:
//! 1. `dll` is a loaded module (or the [`ModuleSource`] can provide it, which loads it first):
//!    its export `name`. A missing export becomes a trap thunk that names it.
//! 2. Otherwise a hosted data import (fallback CRT mode only), then the host thunk for
//!    `dll!name`: a registered Rust function, or a trap reporting `dll!name` when called.
//!
//! `DllMain(base, DLL_PROCESS_ATTACH, 0)` runs after the module's dependencies have run theirs
//! (load-order post-order). A forwarded export (`dll.symbol`, as in a proxy DLL) resolves to the
//! target module's export, loading the target from the module source as a dependency. Imports by
//! ordinal from translated modules are not supported yet; ordinals bind to a `dll!#n` trap.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use pe_loader::{ImportSymbol, LoadedImage, StaticTls};

use crate::{ExecError, Machine};

const DLL_PROCESS_ATTACH: u32 = 1;
/// Forwarder chains longer than this are treated as loops.
const MAX_FORWARD_HOPS: usize = 8;

/// Provides the bytes of DLLs that are translated (the game's own and the Microsoft CRTs).
/// DLLs it does not provide are the hosted OS layer.
pub trait ModuleSource {
    fn bytes(&self, dll: &str) -> Option<Vec<u8>>;
}

/// In-memory modules, keyed by file name (matched case-insensitively).
impl ModuleSource for HashMap<String, Vec<u8>> {
    fn bytes(&self, dll: &str) -> Option<Vec<u8>> {
        self.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(dll))
            .map(|(_, v)| v.clone())
    }
}

/// Modules read from one directory (the game's `System/`), file names matched
/// case-insensitively.
#[derive(Debug, Clone)]
pub struct DirSource {
    dir: PathBuf,
}

impl DirSource {
    pub fn new(dir: impl AsRef<Path>) -> Self {
        Self {
            dir: dir.as_ref().to_path_buf(),
        }
    }
}

impl ModuleSource for DirSource {
    fn bytes(&self, dll: &str) -> Option<Vec<u8>> {
        let entry = std::fs::read_dir(&self.dir)
            .ok()?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(dll))?;
        std::fs::read(entry.path()).ok()
    }
}

/// Canonical module key: the base file name, lowercase, with `.dll` appended when the name has
/// no extension (as `LoadLibrary` does).
pub fn module_key(name: &str) -> String {
    let base = name.rsplit(['\\', '/']).next().unwrap_or(name);
    let mut key = base.to_ascii_lowercase();
    if !key.contains('.') {
        key.push_str(".dll");
    }
    key
}

/// An import no module exports and no host function implements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedImport {
    /// The importing module (its key).
    pub module: String,
    /// The DLL it imports from (lowercase key).
    pub dll: String,
    pub name: String,
}

/// Gives every guest thread its copy of a module's static thread-local storage. Set by the hosted
/// OS layer, which owns the threads.
pub type TlsHook = fn(&mut Machine, &StaticTls) -> Result<(), ExecError>;

#[derive(Default)]
pub struct Linker {
    unresolved: Vec<UnresolvedImport>,
    modules: Vec<LoadedImage>,
    by_name: HashMap<String, usize>,
    source: Option<Box<dyn ModuleSource>>,
    tls_hook: Option<TlsHook>,
}

impl Linker {
    fn index_of_base(&self, base: u32) -> Option<usize> {
        self.modules.iter().position(|m| m.base == base)
    }
}

impl Machine {
    /// Sets where translated DLLs come from. Without a source, every import is hosted.
    pub fn set_module_source(&mut self, source: Box<dyn ModuleSource>) {
        self.linker.source = Some(source);
    }

    /// Called for each module with static TLS, after its imports are bound and before any of its
    /// code runs.
    pub fn set_tls_hook(&mut self, hook: TlsHook) {
        self.linker.tls_hook = Some(hook);
    }

    /// Every loaded module, in load order.
    pub fn modules(&self) -> &[LoadedImage] {
        &self.linker.modules
    }

    /// The loaded module whose base is `base`.
    pub fn module(&self, base: u32) -> Option<&LoadedImage> {
        self.linker
            .index_of_base(base)
            .map(|i| &self.linker.modules[i])
    }

    /// `GetModuleHandle`: base of a loaded module, or of the main executable for `None`.
    pub fn module_handle(&self, name: Option<&str>) -> Option<u32> {
        match name {
            Some(n) => self
                .linker
                .by_name
                .get(&module_key(n))
                .map(|&i| self.linker.modules[i].base),
            None => self
                .linker
                .modules
                .iter()
                .find(|m| !m.is_dll)
                .map(|m| m.base),
        }
    }

    /// `GetProcAddress` by name on a loaded module.
    pub fn get_proc_address(&self, base: u32, name: &str) -> Option<u32> {
        let mut img = self.module(base)?;
        let mut name = name.to_owned();
        for _ in 0..MAX_FORWARD_HOPS {
            if let Some(&addr) = img.exports.get(&name) {
                return Some(addr);
            }
            let (dll, sym) = img.forwarders.get(&name)?;
            img = self.module(self.module_handle(Some(dll))?)?;
            name = sym.clone();
        }
        None
    }

    /// `LoadLibrary`: the module's base, loading it (and its dependencies) from the module
    /// source if it is not loaded yet.
    pub fn load_library(&mut self, name: &str) -> Result<u32, ExecError> {
        if let Some(base) = self.module_handle(Some(name)) {
            return Ok(base);
        }
        let key = module_key(name);
        let bytes = self
            .source_bytes(&key)
            .ok_or_else(|| ExecError::Host(format!("{key}: not found in the module source")))?;
        self.load_module(&key, &bytes)
    }

    fn source_bytes(&self, key: &str) -> Option<Vec<u8>> {
        self.linker.source.as_ref()?.bytes(key)
    }

    /// Maps `bytes` as module `name`, loads its translated dependencies, binds its imports and
    /// runs `DllMain` (DLLs only). Returns the image base. Loading an already loaded name
    /// returns its base without running anything.
    pub fn load_module(&mut self, name: &str, bytes: &[u8]) -> Result<u32, ExecError> {
        let key = module_key(name);
        if let Some(&i) = self.linker.by_name.get(&key) {
            return Ok(self.linker.modules[i].base);
        }
        let img = pe_loader::load_image(self.mem_mut(), &key, bytes)
            .map_err(|e| ExecError::Host(format!("{key}: {e}")))?;
        let (base, entry, is_dll) = (img.base, img.entry, img.is_dll);
        let mut deps: Vec<String> = Vec::new();
        for imp in &img.imports {
            if !deps.contains(&imp.dll) {
                deps.push(imp.dll.clone());
            }
        }
        // A forwarder's target is loaded with the module, as the Windows loader does.
        for (dll, _) in img.forwarders.values() {
            let dll = module_key(dll);
            if !deps.contains(&dll) {
                deps.push(dll);
            }
        }
        let imports = img.imports.clone();
        let tls = img.tls;
        // Registered before its dependencies load, so import cycles terminate.
        self.linker
            .by_name
            .insert(key.clone(), self.linker.modules.len());
        self.linker.modules.push(img);

        for dll in &deps {
            let dep = module_key(dll);
            if !self.linker.by_name.contains_key(&dep)
                && let Some(b) = self.source_bytes(&dep)
            {
                self.load_module(&dep, &b)?;
            }
        }

        for imp in &imports {
            let addr = self.resolve_import(&key, &imp.dll, &imp.symbol)?;
            self.mem_mut().write_u32(imp.iat, addr)?;
        }
        if let Some(tls) = &tls {
            match self.linker.tls_hook {
                Some(hook) => hook(self, tls)?,
                None => eprintln!("[link] {key}: its static thread-local storage is not set up"),
            }
        }
        // Its copy of the CRT's `_ftol`, before any of its code runs.
        if let Some(at) = crate::ftol::find_ftol(self.mem(), base, &key) {
            self.add_ftol(at);
        }
        // Native mode: the module's `cpuid` sites on the patched path.
        crate::native::NativeState::module_loaded(self, base)?;

        if let (true, Some(entry)) = (is_dll, entry) {
            let ok = self.call(entry, &[base, DLL_PROCESS_ATTACH, 0])?;
            if ok == 0 {
                return Err(ExecError::Host(format!("{key}: DllMain returned FALSE")));
            }
        }
        Ok(base)
    }

    fn resolve_import(
        &mut self,
        module: &str,
        dll: &str,
        symbol: &ImportSymbol,
    ) -> Result<u32, ExecError> {
        let key = module_key(dll);
        let name = match symbol {
            ImportSymbol::Name(n) => n.clone(),
            ImportSymbol::Ordinal(o) => format!("#{o}"),
        };
        if let Some(&i) = self.linker.by_name.get(&key) {
            let base = self.linker.modules[i].base;
            if let Some(addr) = self.get_proc_address(base, &name) {
                return Ok(addr);
            }
        }
        if !self.linker.by_name.contains_key(&key)
            && let Some(addr) = self.guest_stub(&key, &name)
        {
            return Ok(addr);
        }
        if !self.linker.by_name.contains_key(&key)
            && let Some(addr) = crate::crt::data_import(self, &key, &name)?
        {
            return Ok(addr);
        }
        if self.host_thunk(&key, &name).is_none() {
            // Never silent: the module will crash with this name if it ever calls it.
            eprintln!("[link] {module}: unresolved import {key}!{name} (traps when called)");
            self.linker.unresolved.push(UnresolvedImport {
                module: module.to_owned(),
                dll: key.clone(),
                name: name.clone(),
            });
        }
        Ok(self.thunk_for(&key, &name))
    }

    /// Every import that bound to a trap because nothing implements it, in load order.
    pub fn unresolved_imports(&self) -> &[UnresolvedImport] {
        &self.linker.unresolved
    }
}
