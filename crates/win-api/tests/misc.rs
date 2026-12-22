//! Computer/user names, the in-memory registry, and the user32/shell32/ole32 stand-ins.

mod common;

use win_api::last_error;
use win_api::testing::{guest_str, guest_wstr, scratch, stdcall};
use x86_jit::Machine;

fn call(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    stdcall(m, dll, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn wstr_at(m: &Machine, at: u32) -> String {
    let mut u = Vec::new();
    for i in 0.. {
        match m.mem().read_u16(at + 2 * i).unwrap() {
            0 => break,
            x => u.push(x),
        }
    }
    String::from_utf16(&u).unwrap()
}

const HKLM: u32 = 0x8000_0002;
const HKCU: u32 = 0x8000_0001;

#[test]
fn computer_and_user_names() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let buf = scratch(&mut m, &[0u8; 64]);
    let size = scratch(&mut m, &32u32.to_le_bytes());
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetComputerNameW", &[buf, size]),
        1
    );
    assert_eq!(wstr_at(&m, buf), "RS3");
    assert_eq!(m.mem().read_u32(size).unwrap(), 3);
    m.mem_mut().write_u32(size, 2).unwrap();
    assert_eq!(
        call(&mut m, "kernel32.dll", "GetComputerNameW", &[buf, size]),
        0
    );
    assert_eq!(last_error(&m), 111, "ERROR_BUFFER_OVERFLOW");
    assert_eq!(m.mem().read_u32(size).unwrap(), 4);

    m.mem_mut().write_u32(size, 32).unwrap();
    assert_eq!(
        call(&mut m, "advapi32.dll", "GetUserNameW", &[buf, size]),
        1
    );
    assert_eq!(wstr_at(&m, buf), "Player");
    assert_eq!(
        m.mem().read_u32(size).unwrap(),
        7,
        "includes the terminator"
    );
    m.mem_mut().write_u32(size, 3).unwrap();
    assert_eq!(
        call(&mut m, "advapi32.dll", "GetUserNameA", &[buf, size]),
        0
    );
    assert_eq!(last_error(&m), 122);

    let ws = scratch(&mut m, &[0u8; 8]);
    assert_eq!(
        call(
            &mut m,
            "kernel32.dll",
            "GetProcessWorkingSetSize",
            &[0xFFFF_FFFF, ws, ws + 4]
        ),
        1
    );
    assert!(m.mem().read_u32(ws + 4).unwrap() >= m.mem().read_u32(ws).unwrap());
}

#[test]
fn registry_in_memory() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let hk = scratch(&mut m, &[0u8; 4]);
    let missing = guest_str(&mut m, r"Software\Red Storm Entertainment");
    assert_eq!(
        call(&mut m, "advapi32.dll", "RegOpenKeyA", &[HKLM, missing, hk]),
        2
    );

    let sub = guest_str(&mut m, r"Software\RS3");
    assert_eq!(
        call(&mut m, "advapi32.dll", "RegCreateKeyA", &[HKCU, sub, hk]),
        0
    );
    let key = m.mem().read_u32(hk).unwrap();
    assert_ne!(key, 0);
    let name = guest_str(&mut m, "Ver");
    let val = scratch(&mut m, b"412\0");
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegSetValueExA",
            &[key, name, 0, 1, val, 4]
        ),
        0
    );
    assert_eq!(call(&mut m, "advapi32.dll", "RegCloseKey", &[key]), 0);

    let upper = guest_str(&mut m, r"SOFTWARE\rs3");
    assert_eq!(
        call(&mut m, "advapi32.dll", "RegOpenKeyA", &[HKCU, upper, hk]),
        0
    );
    let key = m.mem().read_u32(hk).unwrap();
    let ty = scratch(&mut m, &[0u8; 4]);
    let cb = scratch(&mut m, &16u32.to_le_bytes());
    let out = scratch(&mut m, &[0u8; 16]);
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegQueryValueExA",
            &[key, name, 0, ty, out, cb]
        ),
        0
    );
    assert_eq!(m.mem().read_u32(ty).unwrap(), 1, "REG_SZ");
    assert_eq!(m.mem().read_u32(cb).unwrap(), 4);
    m.mem_mut().write_u32(cb, 2).unwrap();
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegQueryValueExA",
            &[key, name, 0, ty, out, cb]
        ),
        234,
        "ERROR_MORE_DATA"
    );
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegQueryValueExA",
            &[key, name, 0, 0, 0, cb]
        ),
        0,
        "size query"
    );
    let wname = guest_wstr(&mut m, "Nope");
    assert_eq!(
        call(
            &mut m,
            "advapi32.dll",
            "RegQueryValueExW",
            &[key, wname, 0, ty, out, cb]
        ),
        2
    );
    assert_eq!(call(&mut m, "advapi32.dll", "RegCloseKey", &[key]), 0);
    assert_eq!(
        call(&mut m, "advapi32.dll", "RegCloseKey", &[key]),
        6,
        "already closed"
    );
}

#[test]
fn user32_shell32_ole32_stand_ins() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let text = guest_wstr(&mut m, "Hello");
    let caption = guest_wstr(&mut m, "Title");
    assert_eq!(
        call(&mut m, "user32.dll", "MessageBoxW", &[0, text, caption, 0]),
        1,
        "IDOK"
    );
    let s = guest_wstr(&mut m, "abc");
    assert_eq!(call(&mut m, "user32.dll", "CharUpperW", &[s]), s);
    assert_eq!(wstr_at(&m, s), "ABC");
    assert_eq!(
        call(&mut m, "user32.dll", "CharUpperW", &[u32::from(b'q')]),
        u32::from(b'Q')
    );
    assert_eq!(call(&mut m, "user32.dll", "GetActiveWindow", &[]), 0);
    assert_eq!(call(&mut m, "user32.dll", "OpenClipboard", &[0]), 1);
    assert_eq!(call(&mut m, "user32.dll", "EmptyClipboard", &[]), 1);
    assert_eq!(call(&mut m, "user32.dll", "GetClipboardData", &[13]), 0);
    assert_eq!(
        call(&mut m, "user32.dll", "SetClipboardData", &[13, 0x1234]),
        0x1234
    );
    assert_eq!(call(&mut m, "user32.dll", "CloseClipboard", &[]), 1);
    call(&mut m, "user32.dll", "PostQuitMessage", &[0]);

    let open = guest_str(&mut m, "open");
    let url = guest_str(&mut m, "http://example.invalid/");
    assert_eq!(
        call(
            &mut m,
            "shell32.dll",
            "ShellExecuteA",
            &[0, open, url, 0, 0, 1]
        ),
        33
    );

    let g1 = scratch(&mut m, &[0u8; 16]);
    let g2 = scratch(&mut m, &[0u8; 16]);
    assert_eq!(call(&mut m, "ole32.dll", "CoCreateGuid", &[g1]), 0);
    assert_eq!(call(&mut m, "ole32.dll", "CoCreateGuid", &[g2]), 0);
    let (mut a, mut b) = ([0u8; 16], [0u8; 16]);
    m.mem().read_bytes(g1, &mut a).unwrap();
    m.mem().read_bytes(g2, &mut b).unwrap();
    assert_ne!(a, b);
}

#[test]
fn starting_the_game_program_again_is_noted_as_a_restart() {
    let d = common::dirs();
    let ask = |file: &str, wide: bool| {
        let mut m = common::machine(&d);
        assert!(!win_api::restart_requested(&m));
        let (name, open, file) = if wide {
            ("ShellExecuteW", guest_wstr(&mut m, "open"), guest_wstr(&mut m, file))
        } else {
            ("ShellExecuteA", guest_str(&mut m, "open"), guest_str(&mut m, file))
        };
        assert_eq!(call(&mut m, "shell32.dll", name, &[0, open, file, 0, 0, 1]), 33);
        win_api::restart_requested(&m)
    };
    for wide in [false, true] {
        for file in ["unrealtournament.exe", "UnrealTournament.EXE", "RavenShield.exe", r"C:\RS3\system\RavenShield.exe", "../system/ravenshield.exe"] {
            assert!(ask(file, wide), "{file}");
        }
        for file in ["", "http://example.invalid/ravenshield.exe/", "notravenshield.exe", "ravenshield.exe.txt", "ucc.exe", r"ravenshield.exe\readme.txt"] {
            assert!(!ask(file, wide), "{file}");
        }
    }
}

#[test]
fn oleaut32_bstr_and_variant() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let src = guest_wstr(&mut m, "hello");
    // By ordinal (how R6GameService imports them) and by name.
    let b = call(&mut m, "oleaut32.dll", "#4", &[src, 3]); // SysAllocStringLen
    assert_ne!(b, 0);
    assert_eq!(wstr_at(&m, b), "hel");
    assert_eq!(m.mem().read_u32(b - 4).unwrap(), 6, "byte length prefix");
    assert_eq!(call(&mut m, "oleaut32.dll", "SysStringLen", &[b]), 3);
    let whole = call(&mut m, "oleaut32.dll", "#2", &[src]); // SysAllocString
    assert_eq!(call(&mut m, "oleaut32.dll", "#7", &[whole]), 5);
    let pb = scratch(&mut m, &b.to_le_bytes());
    assert_eq!(call(&mut m, "oleaut32.dll", "#5", &[pb, src, 5]), 1); // SysReAllocStringLen
    let nb = m.mem().read_u32(pb).unwrap();
    assert_eq!(wstr_at(&m, nb), "hello");
    call(&mut m, "oleaut32.dll", "#6", &[nb]); // SysFreeString
    call(&mut m, "oleaut32.dll", "SysFreeString", &[0]);
    assert_eq!(call(&mut m, "oleaut32.dll", "#7", &[0]), 0);

    let v = scratch(&mut m, &[0xEEu8; 16]);
    call(&mut m, "oleaut32.dll", "#8", &[v]); // VariantInit
    assert_eq!(m.mem().read_u16(v).unwrap(), 0, "VT_EMPTY");
    m.mem_mut().write_u16(v, 8).unwrap(); // VT_BSTR
    m.mem_mut().write_u32(v + 8, whole).unwrap();
    assert_eq!(
        call(&mut m, "oleaut32.dll", "#9", &[v]),
        0,
        "VariantClear: S_OK"
    );
    assert_eq!(m.mem().read_u16(v).unwrap(), 0);
}

#[test]
fn winsock_startup_and_byte_order() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    for dll in ["ws2_32.dll", "wsock32.dll"] {
        let data = scratch(&mut m, &[0u8; 400]);
        assert_eq!(call(&mut m, dll, "#115", &[0x0202, data]), 0, "WSAStartup");
        assert_eq!(m.mem().read_u16(data).unwrap(), 0x0202, "wVersion");
        assert_eq!(m.mem().read_u16(data + 2).unwrap(), 0x0202, "wHighVersion");
        assert_eq!(call(&mut m, dll, "#9", &[0x1234]), 0x3412, "htons");
        assert_eq!(
            call(&mut m, dll, "#8", &[0x1234_5678]),
            0x7856_3412,
            "htonl"
        );
        assert_eq!(call(&mut m, dll, "#15", &[0x3412]), 0x1234, "ntohs");
        assert_eq!(
            call(&mut m, dll, "#14", &[0x7856_3412]),
            0x1234_5678,
            "ntohl"
        );
        assert_eq!(call(&mut m, dll, "#111", &[]), 0, "WSAGetLastError");
        assert_eq!(call(&mut m, dll, "#116", &[]), 0, "WSACleanup");
    }
    let data = scratch(&mut m, &[0u8; 400]);
    assert_eq!(call(&mut m, "ws2_32.dll", "WSAStartup", &[0x0101, data]), 0);
    assert_eq!(m.mem().read_u16(data).unwrap(), 0x0101);
}

#[test]
fn winsock_addresses_offline() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    for (dll, addr_ord, ntoa_ord) in [("ws2_32.dll", "#11", "#12"), ("wsock32.dll", "#10", "#11")] {
        let s = guest_str(&mut m, "203.0.113.7");
        let a = call(&mut m, dll, addr_ord, &[s]);
        assert_eq!(
            a.to_le_bytes(),
            [203, 0, 113, 7],
            "network byte order in memory"
        );
        let bad = guest_str(&mut m, "not.an.ip");
        assert_eq!(
            call(&mut m, dll, addr_ord, &[bad]),
            0xFFFF_FFFF,
            "INADDR_NONE"
        );
        let p = call(&mut m, dll, ntoa_ord, &[a]);
        let mut b = [0u8; 12];
        m.mem().read_bytes(p, &mut b).unwrap();
        assert_eq!(&b, b"203.0.113.7\0");
        let host = guest_str(&mut m, "example.invalid");
        assert_eq!(call(&mut m, dll, "#52", &[host]), 0, "no DNS in R2");
        assert_eq!(call(&mut m, dll, "#111", &[]), 11001, "WSAHOST_NOT_FOUND");
        let buf = scratch(&mut m, &[0u8; 32]);
        assert_eq!(call(&mut m, dll, "#57", &[buf, 32]), 0, "gethostname");
    }
}

#[test]
fn winsock_socket_fails_offline() {
    // No networking yet (M6): socket() fails cleanly so the multiplayer menu opens.
    let d = common::dirs();
    let mut m = common::machine(&d);
    for dll in ["ws2_32.dll", "wsock32.dll"] {
        for name in ["#23", "socket"] {
            assert_eq!(
                call(&mut m, dll, name, &[2, 2, 17]),
                0xFFFF_FFFF,
                "INVALID_SOCKET"
            );
            assert_eq!(call(&mut m, dll, "#111", &[]), 10050, "WSAENETDOWN");
        }
    }
}

#[test]
fn winsock_wsasocket_fails_offline_like_socket() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    for name in ["WSASocketA", "WSASocketW"] {
        assert_eq!(
            call(&mut m, "ws2_32.dll", name, &[2, 2, 17, 0, 0, 0]),
            0xFFFF_FFFF,
            "{name}: INVALID_SOCKET"
        );
        assert_eq!(
            call(&mut m, "ws2_32.dll", "#111", &[]),
            10050,
            "WSAENETDOWN"
        );
    }
    // WSAIoctl on the (never created) socket: not a socket.
    assert_eq!(
        call(
            &mut m,
            "ws2_32.dll",
            "WSAIoctl",
            &[1, 0, 0, 0, 0, 0, 0, 0, 0]
        ),
        0xFFFF_FFFF
    );
}

#[test]
fn winsock_operations_on_no_socket_fail() {
    // With socket() failing, every other socket call sees a handle that is not a socket.
    let d = common::dirs();
    let mut m = common::machine(&d);
    let s = 0xFFFF_FFFF;
    let ops: &[(&str, &[u32])] = &[
        ("#1", &[s, 0, 0]),             // accept
        ("#2", &[s, 0, 16]),            // bind
        ("#3", &[s]),                   // closesocket
        ("#4", &[s, 0, 16]),            // connect
        ("#5", &[s, 0, 0]),             // getpeername
        ("#6", &[s, 0, 0]),             // getsockname
        ("#7", &[s, 0xFFFF, 4, 0, 0]),  // getsockopt
        ("#13", &[s, 5]),               // listen
        ("#16", &[s, 0, 0, 0]),         // recv
        ("#17", &[s, 0, 0, 0, 0, 0]),   // recvfrom
        ("#18", &[0, 0, 0, 0, 0]),      // select
        ("#19", &[s, 0, 0, 0]),         // send
        ("#20", &[s, 0, 0, 0, 0, 16]),  // sendto
        ("#21", &[s, 0xFFFF, 4, 0, 4]), // setsockopt
        ("#22", &[s, 2]),               // shutdown
    ];
    for dll in ["ws2_32.dll", "wsock32.dll"] {
        for (ord, args) in ops {
            assert_eq!(call(&mut m, dll, ord, args), 0xFFFF_FFFF, "{dll} {ord}");
            assert_eq!(
                call(&mut m, dll, "#111", &[]),
                10038,
                "{dll} {ord}: WSAENOTSOCK"
            );
        }
        assert_eq!(call(&mut m, dll, "#151", &[s, 0]), 0, "{dll} __WSAFDIsSet");
    }
    for (dll, ord) in [("ws2_32.dll", "#10"), ("wsock32.dll", "#12")] {
        assert_eq!(
            call(&mut m, dll, ord, &[s, 0x8004_667E, 0]),
            0xFFFF_FFFF,
            "ioctlsocket"
        );
        assert_eq!(
            call(&mut m, dll, "ioctlsocket", &[s, 0x8004_667E, 0]),
            0xFFFF_FFFF
        );
    }
    assert_eq!(call(&mut m, "ws2_32.dll", "closesocket", &[s]), 0xFFFF_FFFF);
}

#[test]
fn comctl32_init_is_accepted() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    call(&mut m, "comctl32.dll", "#17", &[]); // InitCommonControls (void)
    let icc = scratch(&mut m, &[8, 0, 0, 0, 0xFF, 0, 0, 0]);
    assert_eq!(
        call(&mut m, "comctl32.dll", "InitCommonControlsEx", &[icc]),
        1
    );
}

#[test]
fn imm32_reports_no_input_method() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    assert_eq!(call(&mut m, "imm32.dll", "ImmGetContext", &[0x10]), 0);
    assert_eq!(
        call(&mut m, "imm32.dll", "ImmAssociateContext", &[0x10, 0]),
        0
    );
    assert_eq!(
        call(&mut m, "imm32.dll", "ImmReleaseContext", &[0x10, 0]),
        1
    );
    assert_eq!(call(&mut m, "imm32.dll", "ImmGetOpenStatus", &[0]), 0);
}

#[test]
fn no_network_adapters_are_reported() {
    let d = common::dirs();
    let mut m = common::machine(&d);
    let len = scratch(&mut m, &[0u8; 4]);
    // ERROR_NO_DATA: the host's adapters (and MAC addresses) are never exposed.
    assert_eq!(
        call(&mut m, "iphlpapi.dll", "GetAdaptersInfo", &[0, len]),
        232
    );
}
