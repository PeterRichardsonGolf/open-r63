//! ws2_32.dll / wsock32.dll: startup, cleanup, errors and byte order. Sockets themselves
//! are R6 (OpenRVS-compatible networking); until then they stay named traps.

use x86_jit::{ExecError, HostRet, Machine};

use crate::{Entry, read_cstr, state, state_mut};

/// Functions at the same ordinal in both DLLs.
macro_rules! both {
    ($($ord:literal, $name:literal, $f:ident;)*) => {
        pub(crate) const FUNCTIONS: &[Entry] = &[
            $(("ws2_32.dll", $ord, $f), ("ws2_32.dll", $name, $f),
              ("wsock32.dll", $ord, $f), ("wsock32.dll", $name, $f),)*
            // Ordinals that differ between the two.
            ("ws2_32.dll", "#11", inet_addr),
            ("ws2_32.dll", "inet_addr", inet_addr),
            ("ws2_32.dll", "#12", inet_ntoa),
            ("ws2_32.dll", "inet_ntoa", inet_ntoa),
            ("wsock32.dll", "#10", inet_addr),
            ("wsock32.dll", "inet_addr", inet_addr),
            ("wsock32.dll", "#11", inet_ntoa),
            ("wsock32.dll", "inet_ntoa", inet_ntoa),
            ("ws2_32.dll", "#10", not_a_socket_3),
            ("ws2_32.dll", "ioctlsocket", not_a_socket_3),
            ("wsock32.dll", "#12", not_a_socket_3),
            ("wsock32.dll", "ioctlsocket", not_a_socket_3),
            ("ws2_32.dll", "WSASocketA", wsa_socket),
            ("ws2_32.dll", "WSASocketW", wsa_socket),
            ("ws2_32.dll", "WSAIoctl", not_a_socket_9),
        ];
    };
}

const WSAHOST_NOT_FOUND: u32 = 11001;

both! {
    "#52", "gethostbyname", gethostbyname;
    "#57", "gethostname", gethostname;
    "#115", "WSAStartup", wsa_startup;
    "#116", "WSACleanup", wsa_cleanup;
    "#111", "WSAGetLastError", wsa_get_last_error;
    "#8", "htonl", swap32;
    "#14", "ntohl", swap32;
    "#9", "htons", swap16;
    "#15", "ntohs", swap16;
    "#23", "socket", socket;
    "#1", "accept", not_a_socket_3;
    "#2", "bind", not_a_socket_3;
    "#3", "closesocket", not_a_socket_1;
    "#4", "connect", not_a_socket_3;
    "#5", "getpeername", not_a_socket_3;
    "#6", "getsockname", not_a_socket_3;
    "#7", "getsockopt", not_a_socket_5;
    "#13", "listen", not_a_socket_2;
    "#16", "recv", not_a_socket_4;
    "#17", "recvfrom", not_a_socket_6;
    "#18", "select", not_a_socket_5;
    "#19", "send", not_a_socket_4;
    "#20", "sendto", not_a_socket_6;
    "#21", "setsockopt", not_a_socket_5;
    "#22", "shutdown", not_a_socket_2;
    "#151", "__WSAFDIsSet", fd_is_set;
}

const WSAENETDOWN: u32 = 10050;
const WSAENOTSOCK: u32 = 10038;

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

/// `int WSAStartup(WORD version, LPWSADATA)`: supports up to 2.2.
fn wsa_startup(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (want, data) = (m.arg(0)? as u16, m.arg(1)?);
    let version = if want > 0x0202 || (want & 0xFF) > 2 {
        0x0202
    } else {
        want
    };
    let mem = m.mem_mut();
    mem.write_bytes(data, &[0u8; 400])?;
    mem.write_u16(data, version)?;
    mem.write_u16(data + 2, 0x0202)?;
    mem.write_bytes(data + 4, b"RS3 hosted Winsock\0")?;
    mem.write_bytes(data + 4 + 257, b"Running\0")?;
    ret(m, 0, 2)
}

/// `int WSACleanup(void)`
fn wsa_cleanup(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 0)
}

/// `int WSAGetLastError(void)`
fn wsa_get_last_error(m: &mut Machine) -> Result<HostRet, ExecError> {
    let e = state(m).wsa_error;
    ret(m, e, 0)
}

/// `unsigned long inet_addr(const char*)`: dotted-quad IPv4 in network byte order, or
/// `INADDR_NONE`.
fn inet_addr(m: &mut Machine) -> Result<HostRet, ExecError> {
    let s = read_cstr(m, m.arg(0)?)?;
    let v = s
        .trim()
        .parse::<std::net::Ipv4Addr>()
        .map_or(u32::MAX, |ip| u32::from_le_bytes(ip.octets()));
    ret(m, v, 1)
}

/// `char* inet_ntoa(struct in_addr)`: a per-process buffer, overwritten by the next call.
fn inet_ntoa(m: &mut Machine) -> Result<HostRet, ExecError> {
    let ip = std::net::Ipv4Addr::from(m.arg(0)?.to_le_bytes());
    let buf = match state(m).ntoa_buf {
        0 => {
            let b = crate::alloc_guest(m, &[0u8; 16])?;
            state_mut(m).ntoa_buf = b;
            b
        }
        b => b,
    };
    let mut text = ip.to_string().into_bytes();
    text.push(0);
    m.mem_mut().write_bytes(buf, &text)?;
    ret(m, buf, 1)
}

/// `struct hostent* gethostbyname(const char*)`: no name resolution in R2 (no network
/// access is made); fails with `WSAHOST_NOT_FOUND`.
fn gethostbyname(m: &mut Machine) -> Result<HostRet, ExecError> {
    let name = read_cstr(m, m.arg(0)?)?;
    eprintln!("[win-api] gethostbyname({name}): no name resolution in R2");
    state_mut(m).wsa_error = WSAHOST_NOT_FOUND;
    ret(m, 0, 1)
}

/// `SOCKET socket(int af, int type, int protocol)`: no networking yet (M6), so it fails with
/// `WSAENETDOWN` and the game carries on offline (the multiplayer menu opens with no servers).
fn socket(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (af, ty, proto) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    eprintln!("[win-api] socket({af}, {ty}, {proto}): no networking yet, WSAENETDOWN");
    state_mut(m).wsa_error = WSAENETDOWN;
    ret(m, u32::MAX, 3)
}

/// `SOCKET WSASocketA/W(int af, int type, int protocol, LPWSAPROTOCOL_INFO, GROUP, DWORD flags)`:
/// the same offline failure as [`socket`].
fn wsa_socket(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (af, ty, proto) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    eprintln!("[win-api] WSASocket({af}, {ty}, {proto}): no networking yet, WSAENETDOWN");
    state_mut(m).wsa_error = WSAENETDOWN;
    ret(m, u32::MAX, 6)
}

/// Every other socket call: no socket was ever created, so the handle is not a socket
/// (`SOCKET_ERROR`, or `INVALID_SOCKET` from `accept`, both all ones).
fn not_a_socket(m: &mut Machine, args: u32) -> Result<HostRet, ExecError> {
    state_mut(m).wsa_error = WSAENOTSOCK;
    ret(m, u32::MAX, args)
}

macro_rules! not_a_socket {
    ($($name:ident = $n:literal;)*) => {
        $(fn $name(m: &mut Machine) -> Result<HostRet, ExecError> {
            not_a_socket(m, $n)
        })*
    };
}

not_a_socket! {
    not_a_socket_1 = 1;
    not_a_socket_2 = 2;
    not_a_socket_3 = 3;
    not_a_socket_4 = 4;
    not_a_socket_5 = 5;
    not_a_socket_6 = 6;
    not_a_socket_9 = 9;
}

/// `int __WSAFDIsSet(SOCKET, fd_set*)`: no socket is in any set.
fn fd_is_set(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 2)
}

/// `int gethostname(char*, int)`: the computer name.
fn gethostname(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (buf, len) = (m.arg(0)?, m.arg(1)?);
    if len < 4 {
        state_mut(m).wsa_error = 10014; // WSAEFAULT
        return ret(m, u32::MAX, 2);
    }
    m.mem_mut().write_bytes(buf, b"RS3\0")?;
    ret(m, 0, 2)
}

/// `u_long htonl(u_long)` / `ntohl`
fn swap32(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = m.arg(0)?.swap_bytes();
    ret(m, v, 1)
}

/// `u_short htons(u_short)` / `ntohs`
fn swap16(m: &mut Machine) -> Result<HostRet, ExecError> {
    let v = u32::from((m.arg(0)? as u16).swap_bytes());
    ret(m, v, 1)
}

/// Address text and name lookup (`ws2_32.dll` only). No socket is involved.
pub(crate) const ADDRESS_FUNCTIONS: &[Entry] = &[
    ("ws2_32.dll", "inet_pton", inet_pton),
    ("ws2_32.dll", "inet_ntop", inet_ntop),
    ("ws2_32.dll", "getaddrinfo", getaddrinfo),
    ("ws2_32.dll", "freeaddrinfo", freeaddrinfo),
];

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const WSAEAFNOSUPPORT: u32 = 10047;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// `INT inet_pton(INT family, PCSTR text, PVOID address)`: 1, 0 for text that is no address of the
/// family, or -1 for an unknown family.
fn inet_pton(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (family, out) = (m.arg(0)?, m.arg(2)?);
    let text = read_cstr(m, m.arg(1)?)?;
    let bytes = match family {
        AF_INET => text
            .parse::<std::net::Ipv4Addr>()
            .ok()
            .map(|a| a.octets().to_vec()),
        AF_INET6 => text
            .parse::<std::net::Ipv6Addr>()
            .ok()
            .map(|a| a.octets().to_vec()),
        _ => {
            state_mut(m).wsa_error = WSAEAFNOSUPPORT;
            return ret(m, u32::MAX, 3);
        }
    };
    if let Some(b) = &bytes {
        m.mem_mut().write_bytes(out, b)?;
    }
    ret(m, u32::from(bytes.is_some()), 3)
}

/// `PCSTR inet_ntop(INT family, const VOID* address, PSTR buffer, size_t size)`: the buffer, or null.
fn inet_ntop(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (family, at, buf, size) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let text = match family {
        AF_INET => {
            let mut b = [0u8; 4];
            m.mem().read_bytes(at, &mut b)?;
            std::net::Ipv4Addr::from(b).to_string()
        }
        AF_INET6 => {
            let mut b = [0u8; 16];
            m.mem().read_bytes(at, &mut b)?;
            std::net::Ipv6Addr::from(b).to_string()
        }
        _ => {
            state_mut(m).wsa_error = WSAEAFNOSUPPORT;
            return ret(m, 0, 4);
        }
    };
    if text.len() >= size as usize {
        state_mut(m).wsa_error = ERROR_INVALID_PARAMETER;
        return ret(m, 0, 4);
    }
    m.mem_mut()
        .write_bytes(buf, format!("{text}\0").as_bytes())?;
    ret(m, buf, 4)
}

/// `INT getaddrinfo(PCSTR node, PCSTR service, const ADDRINFOA*, PADDRINFOA*)`: networking is off, so
/// no name is known; returns `WSAHOST_NOT_FOUND` and leaves no result.
fn getaddrinfo(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (node, out) = (m.arg(0)?, m.arg(3)?);
    let name = if node == 0 {
        String::new()
    } else {
        read_cstr(m, node)?
    };
    eprintln!("[win-api] getaddrinfo({name}): no networking yet, WSAHOST_NOT_FOUND");
    if out != 0 {
        m.mem_mut().write_u32(out, 0)?;
    }
    state_mut(m).wsa_error = WSAHOST_NOT_FOUND;
    ret(m, WSAHOST_NOT_FOUND, 4)
}

/// `void freeaddrinfo(PADDRINFOA)`: [`getaddrinfo`] never hands anything out.
fn freeaddrinfo(m: &mut Machine) -> Result<HostRet, ExecError> {
    ret(m, 0, 1)
}
