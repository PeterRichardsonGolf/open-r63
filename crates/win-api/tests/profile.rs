//! Private profile (ini) files: reads from the game, writes to the overlay.

mod common;

use win_api::testing::{scratch, stdcall};
use x86_jit::Machine;

fn k32(m: &mut Machine, name: &str, args: &[u32]) -> u32 {
    stdcall(m, "kernel32.dll", name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn cstr(m: &mut Machine, s: &str) -> u32 {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    scratch(m, &b)
}

#[test]
fn profile_strings_ints_and_writes() {
    let d = common::dirs();
    std::fs::write(
        d.game.join("System/Svc.ini"),
        b"[Server]\r\nName = Alpha \r\nPort=7777\r\n\r\n[Other]\r\nX=1\r\n",
    )
    .unwrap();
    let before = common::snapshot(&d.game);
    let mut m = common::machine(&d);
    let file = cstr(&mut m, r"C:\RS3\System\Svc.ini");
    let (server, name, port, missing, dflt) = (
        cstr(&mut m, "server"),
        cstr(&mut m, "NAME"),
        cstr(&mut m, "Port"),
        cstr(&mut m, "Nope"),
        cstr(&mut m, "dflt"),
    );
    let buf = scratch(&mut m, &[0u8; 64]);
    let n = k32(
        &mut m,
        "GetPrivateProfileStringA",
        &[server, name, dflt, buf, 64, file],
    );
    assert_eq!(n, 5);
    assert_eq!(win_api::read_cstr(&m, buf).unwrap(), "Alpha");
    let n = k32(
        &mut m,
        "GetPrivateProfileStringA",
        &[server, missing, dflt, buf, 64, file],
    );
    assert_eq!(
        (n, win_api::read_cstr(&m, buf).unwrap().as_str()),
        (4, "dflt")
    );
    // Truncation: size - 1 characters.
    let n = k32(
        &mut m,
        "GetPrivateProfileStringA",
        &[server, name, dflt, buf, 3, file],
    );
    assert_eq!(
        (n, win_api::read_cstr(&m, buf).unwrap().as_str()),
        (2, "Al")
    );
    assert_eq!(
        k32(&mut m, "GetPrivateProfileIntA", &[server, port, 5, file]),
        7777
    );
    assert_eq!(
        k32(&mut m, "GetPrivateProfileIntA", &[server, missing, 5, file]),
        5
    );
    // Section names, double-NUL terminated.
    let n = k32(
        &mut m,
        "GetPrivateProfileStringA",
        &[0, 0, dflt, buf, 64, file],
    );
    let mut names = vec![0u8; n as usize + 1];
    m.mem().read_bytes(buf, &mut names).unwrap();
    assert_eq!(names, b"Server\0Other\0\0");

    let val = cstr(&mut m, "Bravo");
    assert_eq!(
        k32(
            &mut m,
            "WritePrivateProfileStringA",
            &[server, name, val, file]
        ),
        1
    );
    let n = k32(
        &mut m,
        "GetPrivateProfileStringA",
        &[server, name, dflt, buf, 64, file],
    );
    assert_eq!(
        (n, win_api::read_cstr(&m, buf).unwrap().as_str()),
        (5, "Bravo")
    );
    assert_eq!(common::snapshot(&d.game), before, "game dir untouched");
    let written = std::fs::read_to_string(d.overlay.join("System/Svc.ini")).unwrap();
    assert!(
        written.contains("Name=Bravo") && written.contains("Port=7777"),
        "{written}"
    );
}
