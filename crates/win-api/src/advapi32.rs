//! advapi32.dll: the user name, SHA-256 and random bytes, and an in-memory registry. The registry starts empty (every
//! open of an existing-looking key fails with `ERROR_FILE_NOT_FOUND`) and holds what the guest
//! writes for the life of the process.

use std::collections::BTreeMap;

use x86_jit::{ExecError, HostRet, Machine};

use crate::{
    Entry, Object, encode_cp1252, read_cstr, read_wstr, set_last_error, state, state_mut, utf16z,
};

const ERROR_SUCCESS: u32 = 0;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_MORE_DATA: u32 = 234;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_MULTI_SZ: u32 = 7;
pub(crate) const USER_NAME: &str = "Player";

/// Registry contents: uppercase key path -> uppercase value name -> (type, data). String
/// values are kept as UTF-16.
#[derive(Debug, Default)]
pub struct Registry {
    keys: BTreeMap<String, BTreeMap<String, (u32, Vec<u8>)>>,
}

const A: &str = "advapi32.dll";

pub(crate) const FUNCTIONS: &[Entry] = &[
    (A, "GetUserNameA", get_user_name_a),
    (A, "GetUserNameW", get_user_name_w),
    (A, "RegOpenKeyA", reg_open_key_a),
    (A, "RegOpenKeyW", reg_open_key_w),
    (A, "RegOpenKeyExA", reg_open_key_ex_a),
    (A, "RegOpenKeyExW", reg_open_key_ex_w),
    (A, "RegCreateKeyA", reg_create_key_a),
    (A, "RegCreateKeyW", reg_create_key_w),
    (A, "RegCloseKey", reg_close_key),
    (A, "RegQueryValueExA", reg_query_value_ex_a),
    (A, "RegQueryValueExW", reg_query_value_ex_w),
    (A, "RegSetValueExA", reg_set_value_ex_a),
    (A, "RegSetValueExW", reg_set_value_ex_w),
    (A, "CryptAcquireContextW", crypt_acquire_context_w),
    (A, "CryptReleaseContext", crypt_release_context),
    (A, "CryptGenRandom", crypt_gen_random),
    (A, "CryptCreateHash", crypt_create_hash),
    (A, "CryptHashData", crypt_hash_data),
    (A, "CryptGetHashParam", crypt_get_hash_param),
    (A, "CryptDestroyHash", crypt_destroy_hash),
];

fn ret(m: &mut Machine, v: u32, args: u32) -> Result<HostRet, ExecError> {
    m.set_eax(v);
    Ok(HostRet::RetN(4 * args))
}

fn get_user_name(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (buf, size_p) = (m.arg(0)?, m.arg(1)?);
    let cap = m.mem().read_u32(size_p)?;
    let need = USER_NAME.len() as u32 + 1;
    m.mem_mut().write_u32(size_p, need)?;
    if cap < need {
        set_last_error(m, ERROR_INSUFFICIENT_BUFFER)?;
        return ret(m, 0, 2);
    }
    let bytes = if wide {
        utf16z(USER_NAME)
    } else {
        let mut b = USER_NAME.as_bytes().to_vec();
        b.push(0);
        b
    };
    m.mem_mut().write_bytes(buf, &bytes)?;
    ret(m, 1, 2)
}

/// `BOOL GetUserNameA(LPSTR, LPDWORD size)`: "Player"; the size includes the terminator.
fn get_user_name_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_user_name(m, false)
}

fn get_user_name_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    get_user_name(m, true)
}

fn root_name(h: u32) -> Option<&'static str> {
    Some(match h {
        0x8000_0000 => "HKCR",
        0x8000_0001 => "HKCU",
        0x8000_0002 => "HKLM",
        0x8000_0003 => "HKU",
        0x8000_0005 => "HKCC",
        _ => return None,
    })
}

/// The path of an open key handle.
fn key_path(m: &Machine, h: u32) -> Option<String> {
    root_name(h)
        .map(str::to_owned)
        .or_else(|| match state(m).handles.get(h) {
            Some(Object::RegKey(p)) => Some(p.clone()),
            _ => None,
        })
}

fn join(base: &str, sub: &str) -> String {
    let mut p = base.to_owned();
    for c in sub.split('\\').filter(|c| !c.is_empty()) {
        p.push('\\');
        p.push_str(&c.to_uppercase());
    }
    p
}

fn open_key(
    m: &mut Machine,
    h: u32,
    sub: Option<String>,
    create: bool,
    out: u32,
) -> Result<u32, ExecError> {
    let Some(base) = key_path(m, h) else {
        return Ok(ERROR_INVALID_HANDLE);
    };
    let path = join(&base, sub.as_deref().unwrap_or(""));
    let st = state_mut(m);
    let exists = root_name(h).is_some() && path == base || st.registry.keys.contains_key(&path);
    if !exists {
        if !create {
            return Ok(ERROR_FILE_NOT_FOUND);
        }
        // Create the key and its parents.
        let mut p = base.clone();
        for c in path[base.len()..].split('\\').filter(|c| !c.is_empty()) {
            p.push('\\');
            p.push_str(c);
            st.registry.keys.entry(p.clone()).or_default();
        }
    }
    let handle = st.handles.insert(Object::RegKey(path));
    m.mem_mut().write_u32(out, handle)?;
    Ok(ERROR_SUCCESS)
}

fn sub_arg(m: &Machine, n: u32, wide: bool) -> Result<Option<String>, ExecError> {
    let p = m.arg(n)?;
    if p == 0 {
        return Ok(None);
    }
    Ok(Some(if wide {
        read_wstr(m, p)?
    } else {
        read_cstr(m, p)?
    }))
}

/// `LONG RegOpenKeyA(HKEY, LPCSTR, PHKEY)`
fn reg_open_key_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, false)?, m.arg(2)?);
    let r = open_key(m, h, sub, false, out)?;
    ret(m, r, 3)
}

fn reg_open_key_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, true)?, m.arg(2)?);
    let r = open_key(m, h, sub, false, out)?;
    ret(m, r, 3)
}

/// `LONG RegOpenKeyExA(HKEY, LPCSTR, DWORD options, REGSAM, PHKEY)`
fn reg_open_key_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, false)?, m.arg(4)?);
    let r = open_key(m, h, sub, false, out)?;
    ret(m, r, 5)
}

fn reg_open_key_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, true)?, m.arg(4)?);
    let r = open_key(m, h, sub, false, out)?;
    ret(m, r, 5)
}

/// `LONG RegCreateKeyA(HKEY, LPCSTR, PHKEY)`
fn reg_create_key_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, false)?, m.arg(2)?);
    let r = open_key(m, h, sub, true, out)?;
    ret(m, r, 3)
}

fn reg_create_key_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, sub, out) = (m.arg(0)?, sub_arg(m, 1, true)?, m.arg(2)?);
    let r = open_key(m, h, sub, true, out)?;
    ret(m, r, 3)
}

/// `LONG RegCloseKey(HKEY)`
fn reg_close_key(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = if root_name(h).is_some() {
        ERROR_SUCCESS
    } else {
        match state(m).handles.get(h) {
            Some(Object::RegKey(_)) => {
                state_mut(m).handles.close(h);
                ERROR_SUCCESS
            }
            _ => ERROR_INVALID_HANDLE,
        }
    };
    ret(m, r, 1)
}

fn is_string(ty: u32) -> bool {
    matches!(ty, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ)
}

fn query_value(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (h, name, ty_p, data, cb_p) = (
        m.arg(0)?,
        sub_arg(m, 1, wide)?,
        m.arg(3)?,
        m.arg(4)?,
        m.arg(5)?,
    );
    let Some(path) = key_path(m, h) else {
        return ret(m, ERROR_INVALID_HANDLE, 6);
    };
    let name = name.unwrap_or_default().to_uppercase();
    let Some((ty, raw)) = state(m)
        .registry
        .keys
        .get(&path)
        .and_then(|vals| vals.get(&name))
        .cloned()
    else {
        return ret(m, ERROR_FILE_NOT_FOUND, 6);
    };
    let bytes = if is_string(ty) && !wide {
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        encode_cp1252(&String::from_utf16_lossy(&units)).0
    } else {
        raw
    };
    if ty_p != 0 {
        m.mem_mut().write_u32(ty_p, ty)?;
    }
    let mut r = ERROR_SUCCESS;
    if cb_p != 0 {
        let cap = m.mem().read_u32(cb_p)?;
        if data != 0 {
            if cap < bytes.len() as u32 {
                r = ERROR_MORE_DATA;
            } else {
                m.mem_mut().write_bytes(data, &bytes)?;
            }
        }
        m.mem_mut().write_u32(cb_p, bytes.len() as u32)?;
    }
    ret(m, r, 6)
}

/// `LONG RegQueryValueExA(HKEY, LPCSTR, LPDWORD, LPDWORD type, LPBYTE, LPDWORD size)`
fn reg_query_value_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    query_value(m, false)
}

fn reg_query_value_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    query_value(m, true)
}

fn set_value(m: &mut Machine, wide: bool) -> Result<HostRet, ExecError> {
    let (h, name, ty, data, cb) = (
        m.arg(0)?,
        sub_arg(m, 1, wide)?,
        m.arg(3)?,
        m.arg(4)?,
        m.arg(5)?,
    );
    let Some(path) = key_path(m, h) else {
        return ret(m, ERROR_INVALID_HANDLE, 6);
    };
    let mut raw = vec![0u8; cb as usize];
    m.mem().read_bytes(data, &mut raw)?;
    if is_string(ty) && !wide {
        let s: String = raw.iter().map(|&b| crate::cp1252_char(b)).collect();
        raw = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
    }
    let name = name.unwrap_or_default().to_uppercase();
    state_mut(m)
        .registry
        .keys
        .entry(path)
        .or_default()
        .insert(name, (ty, raw));
    ret(m, ERROR_SUCCESS, 6)
}

/// `LONG RegSetValueExA(HKEY, LPCSTR, DWORD, DWORD type, const BYTE*, DWORD)`
fn reg_set_value_ex_a(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_value(m, false)
}

fn reg_set_value_ex_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    set_value(m, true)
}

// The old CryptoAPI: SHA-256 and random bytes, what the guest has been seen to ask for.

const PROV_RSA_FULL: u32 = 1;
const PROV_RSA_AES: u32 = 24;
const CALG_SHA_256: u32 = 0x800C;
const HP_ALGID: u32 = 1;
const HP_HASHVAL: u32 = 2;
const HP_HASHSIZE: u32 = 4;
const NTE_BAD_HASH_STATE: u32 = 0x8009_000C;
const NTE_BAD_ALGID: u32 = 0x8009_0008;
const NTE_BAD_TYPE: u32 = 0x8009_000A;
const NTE_PROV_TYPE_NOT_DEF: u32 = 0x8009_0017;
const NTE_BAD_KEYSET: u32 = 0x8009_0016;

/// A `HCRYPTHASH`: the running hash, or its value once the guest has asked for it.
#[derive(Debug)]
pub enum Hash {
    Running(Box<Sha256>),
    Done([u8; 32]),
}

/// SHA-256 (FIPS 180-4).
#[derive(Debug, Clone)]
pub struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    /// Bytes hashed so far; the last `len % 64` wait in `block`.
    len: u64,
}

const SHA256_START: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

impl Default for Sha256 {
    fn default() -> Self {
        Self {
            state: SHA256_START,
            block: [0; 64],
            len: 0,
        }
    }
}

impl Sha256 {
    pub fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let used = (self.len % 64) as usize;
            let n = data.len().min(64 - used);
            self.block[used..used + n].copy_from_slice(&data[..n]);
            self.len += n as u64;
            data = &data[n..];
            if used + n == 64 {
                self.compress();
            }
        }
    }

    pub fn finish(mut self) -> [u8; 32] {
        let bits = self.len * 8;
        self.update(&[0x80]);
        while self.len % 64 != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 32];
        for (o, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            o.copy_from_slice(&w.to_be_bytes());
        }
        out
    }

    fn compress(&mut self) {
        let mut w = [0u32; 64];
        for (w, b) in w.iter_mut().zip(self.block.as_chunks::<4>().0) {
            *w = u32::from_be_bytes(*b);
        }
        for i in 16..64 {
            let (x, y) = (w[i - 15], w[i - 2]);
            let s0 = x.rotate_right(7) ^ x.rotate_right(18) ^ (x >> 3);
            let s1 = y.rotate_right(17) ^ y.rotate_right(19) ^ (y >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ (!e & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choose)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (s, v) in self.state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }
}

/// TRUE, or FALSE with the last error.
fn crypt_ret(m: &mut Machine, r: Result<(), u32>, args: u32) -> Result<HostRet, ExecError> {
    if let Err(e) = r {
        set_last_error(m, e)?;
    }
    ret(m, u32::from(r.is_ok()), args)
}

fn provider_type(m: &Machine, h: u32) -> Result<u32, u32> {
    match state(m).handles.get(h) {
        Some(Object::CryptProvider(ty)) => Ok(*ty),
        _ => Err(ERROR_INVALID_HANDLE),
    }
}

/// `BOOL CryptAcquireContextW(HCRYPTPROV*, LPCWSTR container, LPCWSTR provider, DWORD type,
/// DWORD flags)`: the RSA providers, without key containers (none exists).
fn crypt_acquire_context_w(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (out, container, ty) = (m.arg(0)?, m.arg(1)?, m.arg(3)?);
    let r = if !matches!(ty, PROV_RSA_FULL | PROV_RSA_AES) {
        Err(NTE_PROV_TYPE_NOT_DEF)
    } else if container != 0 {
        Err(NTE_BAD_KEYSET)
    } else {
        let h = state_mut(m).handles.insert(Object::CryptProvider(ty));
        m.mem_mut().write_u32(out, h)?;
        Ok(())
    };
    crypt_ret(m, r, 5)
}

/// `BOOL CryptReleaseContext(HCRYPTPROV, DWORD)`
fn crypt_release_context(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let r = provider_type(m, h).map(|_| {
        state_mut(m).handles.close(h);
    });
    crypt_ret(m, r, 2)
}

/// The random generator: SHA-256 of a seed and a counter. The seed comes from the operating system,
/// through the keys the standard library's hash maps get from it; under the virtual clock it is
/// fixed, so that a replayed run reads the same bytes.
#[derive(Debug, Default)]
pub struct Random {
    seed: Option<[u8; 32]>,
    counter: u64,
}

impl Random {
    fn fill(&mut self, out: &mut [u8]) {
        use std::hash::{BuildHasher, RandomState};
        let seed = *self.seed.get_or_insert_with(|| {
            let mut h = Sha256::default();
            if !crate::clock::is_virtual() {
                for i in 0..8u64 {
                    h.update(&RandomState::new().hash_one(i).to_le_bytes());
                }
            }
            h.finish()
        });
        for part in out.chunks_mut(32) {
            let mut h = Sha256::default();
            h.update(&seed);
            h.update(&self.counter.to_le_bytes());
            self.counter += 1;
            part.copy_from_slice(&h.finish()[..part.len()]);
        }
    }
}

/// `BOOL CryptGenRandom(HCRYPTPROV, DWORD len, BYTE*)`
fn crypt_gen_random(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, n, out) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let r = provider_type(m, h).map(|_| ());
    if r.is_ok() {
        m.mem().check(out, n as usize)?;
        let mut b = vec![0u8; n as usize];
        state_mut(m).random.fill(&mut b);
        m.mem_mut().write_bytes(out, &b)?;
    }
    crypt_ret(m, r, 3)
}

/// `BOOL CryptCreateHash(HCRYPTPROV, ALG_ID, HCRYPTKEY, DWORD, HCRYPTHASH*)`: SHA-256, which only the
/// AES provider has. Other algorithms fail with `NTE_BAD_ALGID`.
fn crypt_create_hash(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (prov, alg, out) = (m.arg(0)?, m.arg(1)?, m.arg(4)?);
    let r = provider_type(m, prov).and_then(|ty| {
        if (ty, alg) == (PROV_RSA_AES, CALG_SHA_256) {
            Ok(())
        } else {
            eprintln!("[win-api] CryptCreateHash: algorithm {alg:#x} of provider type {ty} is not implemented");
            Err(NTE_BAD_ALGID)
        }
    });
    if r.is_ok() {
        let h = state_mut(m)
            .handles
            .insert(Object::CryptHash(Hash::Running(Box::default())));
        m.mem_mut().write_u32(out, h)?;
    }
    crypt_ret(m, r, 5)
}

/// `BOOL CryptHashData(HCRYPTHASH, const BYTE*, DWORD len, DWORD)`: fails once the value was read.
fn crypt_hash_data(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, data, n) = (m.arg(0)?, m.arg(1)?, m.arg(2)?);
    let b = m.mem().read_vec(data, n as usize)?;
    let r = match state_mut(m).handles.get_mut(h) {
        Some(Object::CryptHash(Hash::Running(s))) => {
            s.update(&b);
            Ok(())
        }
        Some(Object::CryptHash(Hash::Done(_))) => Err(NTE_BAD_HASH_STATE),
        _ => Err(ERROR_INVALID_HANDLE),
    };
    crypt_ret(m, r, 4)
}

/// `BOOL CryptGetHashParam(HCRYPTHASH, DWORD param, BYTE*, DWORD* len, DWORD)`: the algorithm, the
/// size or the value, which ends the hash. No buffer: only the length.
fn crypt_get_hash_param(m: &mut Machine) -> Result<HostRet, ExecError> {
    let (h, param, data, len_p) = (m.arg(0)?, m.arg(1)?, m.arg(2)?, m.arg(3)?);
    let r = match state_mut(m).handles.get_mut(h) {
        Some(Object::CryptHash(hash)) => match param {
            HP_ALGID => Ok(CALG_SHA_256.to_le_bytes().to_vec()),
            HP_HASHSIZE => Ok(32u32.to_le_bytes().to_vec()),
            HP_HASHVAL if data == 0 => Ok(vec![0; 32]),
            HP_HASHVAL => {
                if let Hash::Running(s) = hash {
                    *hash = Hash::Done(s.as_ref().clone().finish());
                }
                match hash {
                    Hash::Done(v) => Ok(v.to_vec()),
                    Hash::Running(_) => unreachable!("ended above"),
                }
            }
            _ => Err(NTE_BAD_TYPE),
        },
        _ => Err(ERROR_INVALID_HANDLE),
    };
    let r = match r {
        Ok(v) => {
            let room = m.mem().read_u32(len_p)?;
            m.mem_mut().write_u32(len_p, v.len() as u32)?;
            if data == 0 {
                Ok(())
            } else if room < v.len() as u32 {
                Err(ERROR_MORE_DATA)
            } else {
                m.mem_mut().write_bytes(data, &v)?;
                Ok(())
            }
        }
        Err(e) => Err(e),
    };
    crypt_ret(m, r, 5)
}

/// `BOOL CryptDestroyHash(HCRYPTHASH)`
fn crypt_destroy_hash(m: &mut Machine) -> Result<HostRet, ExecError> {
    let h = m.arg(0)?;
    let known = matches!(state(m).handles.get(h), Some(Object::CryptHash(_)));
    if known {
        state_mut(m).handles.close(h);
    }
    crypt_ret(
        m,
        if known {
            Ok(())
        } else {
            Err(ERROR_INVALID_HANDLE)
        },
        1,
    )
}
