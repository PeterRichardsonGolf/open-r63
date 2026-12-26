//! Shared helpers: a fake game dir + overlay in a fresh temp directory.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use guest_mem::GuestMemory;
use win_api::ProcessConfig;
use x86_jit::Machine;

pub struct Dirs {
    pub root: PathBuf,
    pub game: PathBuf,
    pub overlay: PathBuf,
}

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `game/` holds `System/Core.u`, `System/RavenShield.ini` and `Maps/m01.rsm`.
pub fn dirs() -> Dirs {
    static N: AtomicU32 = AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "rs3-winapi-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    let game = root.join("game");
    let overlay = root.join("overlay");
    std::fs::create_dir_all(game.join("System")).unwrap();
    std::fs::create_dir_all(game.join("Maps")).unwrap();
    std::fs::create_dir_all(&overlay).unwrap();
    std::fs::write(game.join("System/Core.u"), b"core").unwrap();
    std::fs::write(game.join("System/RavenShield.ini"), b"[Engine]\n").unwrap();
    std::fs::write(game.join("Maps/m01.rsm"), b"map").unwrap();
    Dirs {
        root,
        game,
        overlay,
    }
}

/// A guest path as a test may compare it. Windows ignores case itself: a name that is there in
/// any spelling is taken as it was asked for, so there only the letters count.
pub fn spelled(guest: &str) -> String {
    if cfg!(windows) { guest.to_ascii_lowercase() } else { guest.to_owned() }
}

/// [`spelled`] for a host path, after a look that the file is there.
pub fn on_disk(host: PathBuf) -> PathBuf {
    assert!(host.exists(), "{} is not there", host.display());
    if cfg!(windows) { host.to_string_lossy().to_ascii_lowercase().into() } else { host }
}

pub fn machine(d: &Dirs) -> Machine {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    win_api::install(&mut m, ProcessConfig::new(&d.game, &d.overlay));
    m
}

/// Like [`machine`] with read-only mod `layers` between the game and the overlay.
pub fn machine_with_layers(d: &Dirs, layers: Vec<PathBuf>) -> Machine {
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    let mut pc = ProcessConfig::new(&d.game, &d.overlay);
    pc.layers = layers;
    win_api::install(&mut m, pc);
    m
}

/// Every file under `dir` with its contents, sorted, for before/after comparisons.
pub fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// One step of a guest routine made by [`routine`].
pub enum Op<'a> {
    /// Calls a hosted stdcall function with constant arguments.
    Std(&'a str, &'a str, &'a [u32]),
    /// `++*addr`
    Inc(u32),
    /// `*addr = eax`
    Save(u32),
    /// `*addr = *addr * 10 + digit`: the order things ran in, as a decimal number.
    Digit(u32, u8),
}

/// Guest code that runs `ops`, returns `result` and pops `pops` bytes of arguments.
pub fn routine(m: &mut Machine, ops: &[Op], result: u32, pops: u16) -> u32 {
    let mut code = Vec::new();
    for op in ops {
        match *op {
            Op::Std(dll, name, args) => {
                for a in args.iter().rev() {
                    code.push(0x68); // push imm32
                    code.extend(a.to_le_bytes());
                }
                code.push(0xB8); // mov eax, thunk; call eax
                code.extend(m.thunk_for(dll, name).to_le_bytes());
                code.extend([0xFF, 0xD0]);
            }
            Op::Inc(addr) => {
                code.extend([0xFF, 0x05]);
                code.extend(addr.to_le_bytes());
            }
            Op::Save(addr) => {
                code.push(0xA3);
                code.extend(addr.to_le_bytes());
            }
            Op::Digit(addr, digit) => {
                code.extend([0x6B, 0x05]); // imul eax, [addr], 10; add eax, digit; mov [addr], eax
                code.extend(addr.to_le_bytes());
                code.extend([10, 0x83, 0xC0, digit, 0xA3]);
                code.extend(addr.to_le_bytes());
            }
        }
    }
    code.push(0xB8);
    code.extend(result.to_le_bytes());
    code.push(0xC2);
    code.extend(pops.to_le_bytes());
    win_api::testing::scratch(m, &code)
}

/// A critical section whose owner, another thread, sleeps `ms` in it, and a second thread that waits
/// for it. Both then count in the returned cell: (section, cell).
pub fn sleeping_owner_and_a_waiter(m: &mut Machine, ms: u32) -> (u32, u32) {
    use win_api::testing::{scratch, stdcall};
    const K: &str = "kernel32.dll";
    let (cs, count) = (scratch(m, &[0u8; 24]), scratch(m, &[0u8; 4]));
    stdcall(m, K, "InitializeCriticalSection", &[cs]).unwrap();
    for sleep in [ms, 0] {
        let start = routine(
            m,
            &[
                Op::Std(K, "EnterCriticalSection", &[cs]),
                Op::Std(K, "Sleep", &[sleep]),
                Op::Inc(count),
                Op::Std(K, "LeaveCriticalSection", &[cs]),
            ],
            0,
            4,
        );
        assert_ne!(
            stdcall(m, K, "CreateThread", &[0, 0, start, 0, 0, 0]).unwrap(),
            0
        );
    }
    stdcall(m, K, "Sleep", &[0]).unwrap();
    assert_eq!(m.mem().read_u32(count).unwrap(), 0, "the owner sleeps");
    (cs, count)
}

pub const PE_BASE: u32 = 0x1000_0000;
/// Where [`tiny_dll`] puts its code, its imported function's address and its thread-local data.
pub const PE_CODE: u32 = PE_BASE + 0x1000;
pub const PE_IAT: u32 = PE_BASE + 0x1208;
pub const PE_TLS_INDEX: u32 = PE_BASE + 0x1300;

/// A DLL without an entry point: `code` at [`PE_CODE`], one import (`dll!name`) at [`PE_IAT`] and,
/// with `tls`, static thread-local storage that starts as those bytes and 4 zero ones.
pub fn tiny_dll(code: &[u8], import: (&str, &str), tls: Option<&[u8]>) -> Vec<u8> {
    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }
    let u32s = |v: &[u32]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let mut b = vec![0u8; 0x800];
    put(&mut b, 0, b"MZ");
    put(&mut b, 0x3C, &0x40u32.to_le_bytes());
    put(&mut b, 0x40, b"PE\0\0");
    // File header: i386, one section, a 224-byte optional header, executable 32-bit DLL.
    put(&mut b, 0x44, &[0x4C, 1, 1, 0]);
    put(&mut b, 0x54, &[224, 0, 0x02, 0x21]);
    let opt = 0x58;
    put(&mut b, opt, &[0x0B, 1]);
    // Image base, section and file alignment; image and header sizes; 16 data directories.
    put(&mut b, opt + 28, &u32s(&[PE_BASE, 0x1000, 0x200]));
    put(&mut b, opt + 40, &[4, 0, 0, 0, 0, 0, 0, 0, 4]);
    put(&mut b, opt + 56, &u32s(&[0x2000, 0x200]));
    put(&mut b, opt + 92, &u32s(&[16]));
    put(&mut b, opt + 96 + 8, &u32s(&[0x1180, 40]));
    // The one section: 0x600 bytes at 0x1000, readable, writable and executable.
    let section = opt + 224;
    put(&mut b, section, b".all");
    put(&mut b, section + 8, &u32s(&[0x1000, 0x1000, 0x600, 0x200]));
    put(&mut b, section + 36, &u32s(&[0xE000_0020]));

    let at = |rva: usize| rva - 0x1000 + 0x200;
    put(&mut b, at(0x1000), code);
    // Import descriptor, lookup table, address table, names.
    put(&mut b, at(0x1180), &u32s(&[0x1200, 0, 0, 0x1240, 0x1208]));
    put(&mut b, at(0x1200), &u32s(&[0x1260, 0, 0x1260, 0]));
    put(&mut b, at(0x1240), import.0.as_bytes());
    put(&mut b, at(0x1262), import.1.as_bytes());
    if let Some(data) = tls {
        put(&mut b, opt + 96 + 9 * 8, &u32s(&[0x1320, 24]));
        put(&mut b, at(0x1300), &u32s(&[0xDEAD_BEEF]));
        let start = PE_BASE + 0x1360;
        put(
            &mut b,
            at(0x1320),
            &u32s(&[start, start + data.len() as u32, PE_TLS_INDEX, 0, 4, 0]),
        );
        put(&mut b, at(0x1360), data);
    }
    b
}

/// Writes `bytes` as `mod.dll`, lets the guest `LoadLibrary` it, and returns the module handle.
pub fn load_dll(m: &mut Machine, d: &Dirs, bytes: &[u8]) -> u32 {
    let dir = d.root.join("dlls");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("mod.dll"), bytes).unwrap();
    m.set_module_source(Box::new(x86_jit::DirSource::new(&dir)));
    let name = win_api::testing::guest_str(m, "mod.dll");
    win_api::testing::stdcall(m, "kernel32.dll", "LoadLibraryA", &[name]).unwrap()
}
