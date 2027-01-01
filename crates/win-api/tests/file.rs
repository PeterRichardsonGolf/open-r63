//! kernel32 file functions through real stdcall thunks.

mod common;

use win_api::testing::{guest_str, guest_wstr, stdcall};
use win_api::{Win32Error, last_error};

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const CREATE_ALWAYS: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const INVALID_HANDLE_VALUE: u32 = 0xFFFF_FFFF;

#[test]
fn missing_file_sets_last_error() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = guest_wstr(&mut m, r"C:\RS3\System\Nope.u");
    let h = stdcall(
        &mut m,
        "kernel32.dll",
        "CreateFileW",
        &[p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0],
    )
    .unwrap();
    assert_eq!(h, INVALID_HANDLE_VALUE);
    assert_eq!(last_error(&m), Win32Error::FILE_NOT_FOUND.0);
    assert_eq!(
        stdcall(&mut m, "kernel32.dll", "GetLastError", &[]).unwrap(),
        2
    );

    let p = guest_wstr(&mut m, r"C:\RS3\NoDir\Nope.u");
    stdcall(
        &mut m,
        "kernel32.dll",
        "CreateFileW",
        &[p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0],
    )
    .unwrap();
    assert_eq!(last_error(&m), Win32Error::PATH_NOT_FOUND.0);
}

#[test]
fn open_existing_and_close() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    stdcall(&mut m, "kernel32.dll", "SetLastError", &[1234]).unwrap();
    assert_eq!(last_error(&m), 1234);
    let p = guest_str(&mut m, r"core.u");
    let h = stdcall(
        &mut m,
        "kernel32.dll",
        "CreateFileA",
        &[p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0],
    )
    .unwrap();
    assert_eq!(h, 0x100, "first handle");
    assert_eq!(
        stdcall(&mut m, "kernel32.dll", "CloseHandle", &[h]).unwrap(),
        1
    );
    assert_eq!(
        stdcall(&mut m, "kernel32.dll", "CloseHandle", &[h]).unwrap(),
        0
    );
    assert_eq!(last_error(&m), Win32Error::INVALID_HANDLE.0);
}

#[test]
fn only_listed_opens_are_kept() {
    let d = common::dirs();
    let layer = d.root.join("mods/ce-base");
    std::fs::create_dir_all(layer.join("Animations")).unwrap();
    std::fs::write(layer.join("Animations/Hands_UKX.ukx"), b"0123456789").unwrap();
    let mut m = common::machine_with_layers(&d, vec![layer.clone()]);
    let open = |m: &mut x86_jit::Machine, path: &str| {
        let p = guest_wstr(m, path);
        let args = [p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0];
        stdcall(m, "kernel32.dll", "CreateFileW", &args).unwrap()
    };
    let hands = r"..\Animations\HANDS_ukx.UKX";
    open(&mut m, hands);
    assert!(win_api::take_opens(&mut m).is_empty(), "nothing is watched yet");

    win_api::watch_opens(&mut m, vec!["hands_ukx.ukx".into(), "gone.utx".into()]);
    assert_ne!(open(&mut m, hands), INVALID_HANDLE_VALUE);
    assert_ne!(open(&mut m, r"C:\RS3\System\Core.u"), INVALID_HANDLE_VALUE);
    assert_eq!(open(&mut m, "gone.utx"), INVALID_HANDLE_VALUE);
    let opened = win_api::Opened {
        name: "hands_ukx.ukx".into(),
        host: common::on_disk(layer.join("Animations/Hands_UKX.ukx")),
        bytes: 10,
    };
    let mut taken = win_api::take_opens(&mut m);
    taken.iter_mut().for_each(|o| o.host = common::on_disk(std::mem::take(&mut o.host)));
    assert_eq!(taken, [opened]);
    assert!(win_api::take_opens(&mut m).is_empty(), "taken once");
}

#[test]
fn failed_opens_of_listed_names_are_kept_once() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let open = |m: &mut x86_jit::Machine, path: &str| {
        let p = guest_wstr(m, path);
        let args = [p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0];
        stdcall(m, "kernel32.dll", "CreateFileW", &args).unwrap()
    };
    let names = ["gone.utx", "core.u", "never.utx"];
    win_api::watch_opens(&mut m, names.map(String::from).to_vec());
    // The second try of a path is answered from the memory of missing files: still one entry.
    for path in ["Gone.utx", "Gone.utx", r"..\Textures\GONE.UTX", "unlisted.utx"] {
        assert_eq!(open(&mut m, path), INVALID_HANDLE_VALUE);
    }
    assert_eq!(win_api::failed_opens(&m), ["gone.utx"]);
    // A name tried in the wrong folder first is in both.
    assert_eq!(open(&mut m, r"..\Maps\Core.u"), INVALID_HANDLE_VALUE);
    assert_ne!(open(&mut m, "Core.u"), INVALID_HANDLE_VALUE);
    assert_eq!(win_api::failed_opens(&m), ["gone.utx", "core.u"]);
    assert_eq!(win_api::take_opens(&mut m).len(), 1);
}

#[test]
fn create_always_truncates_in_overlay_only() {
    let d = common::dirs();
    let before = common::snapshot(&d.game);
    let mut m = common::machine(&d);
    let p = guest_wstr(&mut m, r"C:\RS3\System\RavenShield.ini");
    let h = stdcall(
        &mut m,
        "kernel32.dll",
        "CreateFileW",
        &[p, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0x80, 0],
    )
    .unwrap();
    assert_ne!(h, INVALID_HANDLE_VALUE);
    // CREATE_ALWAYS over an existing file succeeds with ERROR_ALREADY_EXISTS.
    assert_eq!(last_error(&m), 183);
    assert_eq!(
        std::fs::read(d.overlay.join("System/RavenShield.ini")).unwrap(),
        b""
    );
    assert_eq!(common::snapshot(&d.game), before);
}

fn k32(m: &mut x86_jit::Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn cstr_at(m: &x86_jit::Machine, at: u32) -> String {
    let mut s = String::new();
    for i in 0.. {
        match m.mem().read_u8(at + i).unwrap() {
            0 => break,
            b => s.push(char::from(b)),
        }
    }
    s
}

/// Names from a FindFirstFileA/FindNextFileA enumeration (WIN32_FIND_DATAA: name at 44).
fn find_all(m: &mut x86_jit::Machine, pattern: &str) -> Vec<(String, u32, u32)> {
    let p = win_api::testing::guest_str(m, pattern);
    let data = win_api::testing::scratch(m, &[0u8; 320]);
    let h = k32(m, "FindFirstFileA", &[p, data]);
    if h == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut out = Vec::new();
    loop {
        let attrs = m.mem().read_u32(data).unwrap();
        let size = m.mem().read_u32(data + 32).unwrap();
        out.push((cstr_at(m, data + 44), attrs, size));
        if k32(m, "FindNextFileA", &[h, data]) == 0 {
            assert_eq!(last_error(m), Win32Error::NO_MORE_FILES.0);
            break;
        }
    }
    assert_eq!(k32(m, "FindClose", &[h]), 1);
    out
}

#[test]
fn find_files_merges_overlay_and_sorts() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = guest_str(&mut m, r"C:\RS3\System\UCC.log");
    let h = k32(
        &mut m,
        "CreateFileA",
        &[p, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0x80, 0],
    );
    k32(&mut m, "CloseHandle", &[h]);
    let names: Vec<String> = find_all(&mut m, r"C:\RS3\System\*.*")
        .into_iter()
        .map(|(n, _, _)| n)
        .collect();
    assert_eq!(names, [".", "..", "Core.u", "RavenShield.ini", "UCC.log"]);
    let u = find_all(&mut m, "*.u");
    assert_eq!(u, [("Core.u".to_string(), 0x20, 4)]);
    let dirs = find_all(&mut m, r"C:\RS3\*");
    assert!(dirs.contains(&("Maps".to_string(), 0x10, 0)), "{dirs:?}");
    assert!(find_all(&mut m, "*.nope").is_empty());
    assert_eq!(last_error(&m), Win32Error::FILE_NOT_FOUND.0);
}

#[test]
fn current_directory_and_full_path() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let buf = win_api::testing::scratch(&mut m, &[0u8; 260]);
    assert_eq!(k32(&mut m, "GetCurrentDirectoryA", &[260, buf]), 13);
    assert_eq!(cstr_at(&m, buf), r"C:\RS3\System");
    assert_eq!(
        k32(&mut m, "GetCurrentDirectoryA", &[5, buf]),
        14,
        "size needed"
    );
    let up = guest_str(&mut m, r"..\maps");
    assert_eq!(k32(&mut m, "SetCurrentDirectoryA", &[up]), 1);
    k32(&mut m, "GetCurrentDirectoryA", &[260, buf]);
    assert_eq!(common::spelled(&cstr_at(&m, buf)), common::spelled(r"C:\RS3\Maps"));
    let rel = guest_str(&mut m, r"..\System\Core.u");
    let fp = win_api::testing::scratch(&mut m, &[0u8; 4]);
    assert_eq!(k32(&mut m, "GetFullPathNameA", &[rel, 260, buf, fp]), 20);
    assert_eq!(cstr_at(&m, buf), r"C:\RS3\System\Core.u");
    assert_eq!(m.mem().read_u32(fp).unwrap(), buf + 14);
    let nowhere = guest_wstr(&mut m, r"C:\nowhere");
    assert_eq!(k32(&mut m, "SetCurrentDirectoryW", &[nowhere]), 0);
    assert_eq!(last_error(&m), Win32Error::PATH_NOT_FOUND.0);
    let wbuf = win_api::testing::scratch(&mut m, &[0u8; 520]);
    assert_eq!(k32(&mut m, "GetCurrentDirectoryW", &[260, wbuf]), 11);
}

#[test]
fn attributes_directories_and_deletes() {
    let d = common::dirs();
    let before = common::snapshot(&d.game);
    let mut m = common::machine(&d);
    let core = guest_str(&mut m, "Core.u");
    assert_eq!(k32(&mut m, "GetFileAttributesA", &[core]), 0x20);
    let maps = guest_wstr(&mut m, r"C:\RS3\Maps");
    assert_eq!(k32(&mut m, "GetFileAttributesW", &[maps]), 0x10);
    let missing = guest_str(&mut m, "Nope.u");
    assert_eq!(k32(&mut m, "GetFileAttributesA", &[missing]), 0xFFFF_FFFF);
    assert_eq!(last_error(&m), Win32Error::FILE_NOT_FOUND.0);

    let save = guest_str(&mut m, r"C:\RS3\Save");
    assert_eq!(k32(&mut m, "CreateDirectoryA", &[save, 0]), 1);
    assert_eq!(k32(&mut m, "CreateDirectoryA", &[save, 0]), 0);
    assert_eq!(last_error(&m), Win32Error::ALREADY_EXISTS.0);
    assert!(d.overlay.join("Save").is_dir());
    assert_eq!(k32(&mut m, "RemoveDirectoryA", &[save]), 1);
    assert!(!d.overlay.join("Save").exists());

    assert_eq!(
        k32(&mut m, "DeleteFileA", &[core]),
        0,
        "game files cannot be deleted"
    );
    assert_eq!(last_error(&m), Win32Error::ACCESS_DENIED.0);
    let tmp = guest_str(&mut m, "tmp.txt");
    let h = k32(
        &mut m,
        "CreateFileA",
        &[tmp, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0x80, 0],
    );
    k32(&mut m, "CloseHandle", &[h]);
    let moved = guest_str(&mut m, "moved.txt");
    assert_eq!(k32(&mut m, "MoveFileA", &[tmp, moved]), 1);
    assert_eq!(k32(&mut m, "GetFileAttributesA", &[tmp]), 0xFFFF_FFFF);
    assert_eq!(k32(&mut m, "DeleteFileA", &[moved]), 1);
    let copy = guest_str(&mut m, "copy.u");
    assert_eq!(k32(&mut m, "CopyFileA", &[core, copy, 1]), 1);
    assert_eq!(
        k32(&mut m, "CopyFileA", &[core, copy, 1]),
        0,
        "fail if exists"
    );
    assert_eq!(
        std::fs::read(d.overlay.join("System/copy.u")).unwrap(),
        b"core"
    );
    assert_eq!(common::snapshot(&d.game), before);

    let root = guest_str(&mut m, r"C:\");
    assert_eq!(k32(&mut m, "GetDriveTypeA", &[root]), 3, "DRIVE_FIXED");
    assert_eq!(k32(&mut m, "GetLogicalDrives", &[]), 1 << 2);
}

#[test]
fn read_write_seek_and_size() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let p = guest_str(&mut m, "t.bin");
    let h = k32(
        &mut m,
        "CreateFileA",
        &[
            p,
            GENERIC_READ | GENERIC_WRITE,
            0,
            0,
            CREATE_ALWAYS,
            0x80,
            0,
        ],
    );
    let data = win_api::testing::scratch(&mut m, b"0123456789");
    let n = win_api::testing::scratch(&mut m, &[0u8; 4]);
    assert_eq!(k32(&mut m, "WriteFile", &[h, data, 10, n, 0]), 1);
    assert_eq!(k32(&mut m, "SetFilePointer", &[h, 2, 0, 0]), 2);
    let out = win_api::testing::scratch(&mut m, &[0u8; 8]);
    assert_eq!(k32(&mut m, "ReadFile", &[h, out, 3, n, 0]), 1);
    assert_eq!(m.mem().read_u32(n).unwrap(), 3);
    assert_eq!(cstr_at(&m, out), "234");
    assert_eq!(k32(&mut m, "GetFileSize", &[h, 0]), 10);
    assert_eq!(k32(&mut m, "SetFilePointer", &[h, (-1i32) as u32, 0, 2]), 9);
    assert_eq!(k32(&mut m, "SetEndOfFile", &[h]), 1);
    assert_eq!(k32(&mut m, "GetFileSize", &[h, 0]), 9);
    assert_eq!(k32(&mut m, "FlushFileBuffers", &[h]), 1);
    let info = win_api::testing::scratch(&mut m, &[0u8; 52]);
    assert_eq!(k32(&mut m, "GetFileInformationByHandle", &[h, info]), 1);
    assert_eq!(m.mem().read_u32(info + 36).unwrap(), 9, "nFileSizeLow");
    let wt = win_api::testing::scratch(&mut m, &[0u8; 8]);
    assert_eq!(k32(&mut m, "GetFileTime", &[h, 0, 0, wt]), 1);
    assert!(m.mem().read_u64(wt).unwrap() > 130_000_000_000_000_000);
    assert_eq!(
        k32(&mut m, "SetFilePointer", &[h, (-20i32) as u32, 0, 1]),
        0xFFFF_FFFF
    );
    assert_eq!(last_error(&m), 131, "ERROR_NEGATIVE_SEEK");
    k32(&mut m, "CloseHandle", &[h]);
}

#[test]
fn windows_and_system_directories() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let buf = win_api::testing::scratch(&mut m, &[0u8; 64]);
    assert_eq!(k32(&mut m, "GetWindowsDirectoryA", &[buf, 64]), 10);
    assert_eq!(cstr_at(&m, buf), r"C:\WINDOWS");
    assert_eq!(k32(&mut m, "GetSystemDirectoryA", &[buf, 64]), 19);
    assert_eq!(cstr_at(&m, buf), r"C:\WINDOWS\system32");
    assert_eq!(
        k32(&mut m, "GetWindowsDirectoryA", &[buf, 4]),
        11,
        "size needed"
    );
    let w = win_api::testing::scratch(&mut m, &[0u8; 128]);
    assert_eq!(k32(&mut m, "GetWindowsDirectoryW", &[w, 64]), 10);
    assert_eq!(k32(&mut m, "GetSystemDirectoryW", &[w, 64]), 19);
}

#[test]
fn skip_movies_hides_bik_files_so_the_game_plays_none() {
    let d = common::dirs();
    std::fs::create_dir_all(d.game.join("Videos")).unwrap();
    std::fs::write(d.game.join("Videos/Logos.bik"), b"BIKi").unwrap();
    let mut m = common::machine(&d);
    let open = |m: &mut x86_jit::Machine| {
        let p = guest_str(m, r"..\Videos\Logos.bik");
        stdcall(
            m,
            "kernel32.dll",
            "CreateFileA",
            &[p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0],
        )
        .unwrap()
    };
    assert_ne!(open(&mut m), INVALID_HANDLE_VALUE, "plays by default");
    win_api::set_skip_movies(&mut m, true);
    assert_eq!(open(&mut m), INVALID_HANDLE_VALUE);
    assert_eq!(last_error(&m), Win32Error::FILE_NOT_FOUND.0);
}

/// The game opens PunkBuster's update files (`pb\pbclnew.dll`, `pb\pbsvnew.dll`) every frame.
/// A missing read-only open is answered from memory until the guest changes the file system.
#[test]
fn a_missing_file_is_not_looked_up_again_until_the_guest_writes() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let open = |m: &mut x86_jit::Machine, p: u32| {
        stdcall(m, "kernel32.dll", "CreateFileA", &[p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0])
            .unwrap()
    };
    let p = guest_str(&mut m, r"C:\RS3\System\Later.u");
    assert_eq!(open(&mut m, p), INVALID_HANDLE_VALUE);
    // Appears behind the guest's back in the player's folder (no guest write): still the remembered answer.
    std::fs::create_dir_all(d.overlay.join("System")).unwrap();
    std::fs::write(d.overlay.join("System/Later.u"), b"x").unwrap();
    assert_eq!(open(&mut m, p), INVALID_HANDLE_VALUE);
    assert_eq!(last_error(&m), Win32Error::FILE_NOT_FOUND.0);
    let w = guest_str(&mut m, r"C:\RS3\System\other.txt");
    let h = k32(&mut m, "CreateFileA", &[w, 0x4000_0000, 0, 0, 2, 0x80, 0]);
    k32(&mut m, "CloseHandle", &[h]);
    let h = open(&mut m, p);
    assert_ne!(h, INVALID_HANDLE_VALUE, "a guest write invalidates it");
}

#[test]
fn skip_startup_movies_hides_only_the_logos_and_the_intros() {
    let d = common::dirs();
    std::fs::create_dir_all(d.game.join("Videos/int")).unwrap();
    for f in ["Logos.bik", "Oil_Refinery.bik", "int/RS_Intro.bik"] {
        std::fs::write(d.game.join("Videos").join(f), b"BIKi").unwrap();
    }
    let mut m = common::machine(&d);
    win_api::set_skip_startup_movies(&mut m, true);
    let mut open = |name: &str| {
        let p = guest_str(&mut m, name);
        stdcall(
            &mut m,
            "kernel32.dll",
            "CreateFileA",
            &[p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0],
        )
        .unwrap()
    };
    assert_eq!(open(r"..\Videos\Logos.bik"), INVALID_HANDLE_VALUE);
    assert_eq!(open(r"..\Videos\int\RS_Intro.bik"), INVALID_HANDLE_VALUE);
    assert_ne!(open(r"..\Videos\Oil_Refinery.bik"), INVALID_HANDLE_VALUE);
}

#[test]
fn skip_startup_movies_hides_the_startup_movies_in_any_folder() {
    let d = common::dirs();
    let layer = d.game.join("Mods/IronWrath/Videos");
    std::fs::create_dir_all(&layer).unwrap();
    std::fs::create_dir_all(d.game.join("Videos")).unwrap();
    let files = [
        "Mods/IronWrath/Videos/RS_Intro.bik",
        "Videos/RS_Intro.bik",
        "Videos/logos (1).bik",
        "Videos/Embassy.bik",
        "Videos/TrainingCamp_Intro.bik",
        "Videos/MP_Hotel.bik",
    ];
    for f in files {
        std::fs::write(d.game.join(f), b"BIKi").unwrap();
    }
    let mut m = common::machine(&d);
    win_api::set_skip_startup_movies(&mut m, true);
    let mut open = |name: &str| {
        let p = guest_str(&mut m, name);
        stdcall(
            &mut m,
            "kernel32.dll",
            "CreateFileA",
            &[p, GENERIC_READ, 1, 0, OPEN_EXISTING, 0x80, 0],
        )
        .unwrap()
    };
    assert_eq!(open(r"..\Mods\IronWrath\Videos\RS_Intro.bik"), INVALID_HANDLE_VALUE);
    assert_eq!(open(r"..\Videos\RS_Intro.bik"), INVALID_HANDLE_VALUE);
    assert_eq!(open(r"..\Videos\logos (1).bik"), INVALID_HANDLE_VALUE);
    assert_ne!(open(r"..\Videos\Embassy.bik"), INVALID_HANDLE_VALUE);
    assert_ne!(open(r"..\Videos\TrainingCamp_Intro.bik"), INVALID_HANDLE_VALUE);
    assert_ne!(open(r"..\Videos\MP_Hotel.bik"), INVALID_HANDLE_VALUE);
}
