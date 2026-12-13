//! Flag-exact ALU, condition, multiply/divide and string helpers, called from translated code.
//! Correctness first: every flag-writing operation goes through here. (Lazy/inline flags are a
//! later optimization.)

use crate::cpu::{Cpu, EAX, ECX, EDI, EDX, ESI, flag};

pub mod op {
    pub const ADD: u32 = 0;
    pub const ADC: u32 = 1;
    pub const SUB: u32 = 2;
    pub const SBB: u32 = 3;
    pub const AND: u32 = 4;
    pub const OR: u32 = 5;
    pub const XOR: u32 = 6;
    pub const INC: u32 = 7;
    pub const DEC: u32 = 8;
    pub const NEG: u32 = 9;
    pub const SHL: u32 = 10;
    pub const SHR: u32 = 11;
    pub const SAR: u32 = 12;
    pub const ROL: u32 = 13;
    pub const ROR: u32 = 14;
    pub const IMUL2: u32 = 15;
    pub const BSR: u32 = 16;
    pub const BSF: u32 = 17;
}

fn mask(bits: u32) -> u32 {
    if bits >= 32 {
        u32::MAX
    } else {
        (1u32 << bits) - 1
    }
}

fn sext(v: u32, bits: u32) -> i64 {
    let shift = 64 - bits;
    ((u64::from(v) << shift) as i64) >> shift
}

fn szp(r: u32, bits: u32) -> u32 {
    let mut f = 0;
    if r & mask(bits) == 0 {
        f |= flag::ZF;
    }
    if r & (1 << (bits - 1)) != 0 {
        f |= flag::SF;
    }
    if (r as u8).count_ones().is_multiple_of(2) {
        f |= flag::PF;
    }
    f
}

/// `shld`/`shrd`: shifts `a` by `count` (mod 32), filling from `src`. Returns
/// `result | (new_flags << 32)`; a zero count changes nothing. OF is defined for 1-bit
/// shifts only (sign change) and cleared otherwise; AF is cleared.
pub extern "C" fn shxd(left: u32, a: u32, src: u32, count: u32, bits: u32, flags: u32) -> u64 {
    let count = count & 31;
    let m = mask(bits);
    let (a, src) = (a & m, src & m);
    if count == 0 {
        return u64::from(a) | (u64::from(flags) << 32);
    }
    let (r, cf) = if left != 0 {
        let wide = (u64::from(a) << bits) | u64::from(src);
        let r = ((wide << count) >> bits) as u32 & m;
        let cf = ((wide >> (2 * bits - count).min(63)) & 1) as u32;
        (r, cf)
    } else {
        let wide = (u64::from(src) << bits) | u64::from(a);
        let r = (wide >> count) as u32 & m;
        let cf = ((wide >> (count - 1)) & 1) as u32;
        (r, cf)
    };
    let sign = 1 << (bits - 1);
    let mut f = (flags & !flag::ARITH) | szp(r, bits);
    if cf != 0 {
        f |= flag::CF;
    }
    if count == 1 && (r ^ a) & sign != 0 {
        f |= flag::OF;
    }
    u64::from(r) | (u64::from(f) << 32)
}

/// Returns `result | (new_flags << 32)`. `a` is the destination value, `b` the source.
pub extern "C" fn alu(op: u32, a: u32, b: u32, bits: u32, flags: u32) -> u64 {
    let (r, f) = alu_impl(op, a & mask(bits), b, bits, flags);
    u64::from(r & mask(bits)) | (u64::from(f) << 32)
}

fn alu_impl(op: u32, a: u32, b: u32, bits: u32, flags: u32) -> (u32, u32) {
    let m = mask(bits);
    let sign = 1u32 << (bits - 1);
    let keep = flags & !flag::ARITH;
    let cin = flags & flag::CF;
    match op {
        op::ADD | op::ADC | op::INC => {
            let (b, c) = match op {
                op::INC => (1, 0),
                op::ADC => (b & m, cin),
                _ => (b & m, 0),
            };
            let wide = u64::from(a) + u64::from(b) + u64::from(c);
            let r = (wide as u32) & m;
            let mut f = keep | szp(r, bits);
            if (a ^ b ^ r) & 0x10 != 0 {
                f |= flag::AF;
            }
            if (a ^ r) & (b ^ r) & sign != 0 {
                f |= flag::OF;
            }
            if op == op::INC {
                f |= cin;
            } else if wide > u64::from(m) {
                f |= flag::CF;
            }
            (r, f)
        }
        op::SUB | op::SBB | op::DEC | op::NEG => {
            let (a, b, c) = match op {
                op::DEC => (a, 1, 0),
                op::SBB => (a, b & m, cin),
                op::NEG => (0, a, 0),
                _ => (a, b & m, 0),
            };
            let r = a.wrapping_sub(b).wrapping_sub(c) & m;
            let mut f = keep | szp(r, bits);
            if (a ^ b ^ r) & 0x10 != 0 {
                f |= flag::AF;
            }
            if (a ^ b) & (a ^ r) & sign != 0 {
                f |= flag::OF;
            }
            if op == op::DEC {
                f |= cin;
            } else if u64::from(b) + u64::from(c) > u64::from(a) {
                f |= flag::CF;
            }
            (r, f)
        }
        op::AND | op::OR | op::XOR => {
            let r = match op {
                op::AND => a & b,
                op::OR => a | b,
                _ => a ^ b,
            } & m;
            (r, keep | szp(r, bits))
        }
        op::SHL | op::SHR | op::SAR => {
            let count = b & 31;
            if count == 0 {
                return (a, flags);
            }
            let (r, cf) = match op {
                op::SHL => {
                    let r = ((u64::from(a) << count) as u32) & m;
                    let cf = if count <= bits {
                        (a >> (bits - count)) & 1
                    } else {
                        0
                    };
                    (r, cf)
                }
                op::SHR => {
                    let r = if count >= bits { 0 } else { a >> count };
                    let cf = if count <= bits {
                        (a >> (count - 1)) & 1
                    } else {
                        0
                    };
                    (r, cf)
                }
                _ => {
                    let sa = sext(a, bits);
                    let r = ((sa >> count.min(63)) as u32) & m;
                    let cf = ((sa >> (count - 1).min(63)) & 1) as u32;
                    (r, cf)
                }
            };
            let mut f = keep | szp(r, bits);
            if cf != 0 {
                f |= flag::CF;
            }
            let of = match op {
                op::SHL => ((r & sign != 0) as u32) ^ cf,
                op::SHR => (a & sign != 0) as u32,
                _ => 0,
            };
            if of != 0 {
                f |= flag::OF;
            }
            (r, f)
        }
        op::ROL | op::ROR => {
            let count = b & 31;
            if count == 0 {
                return (a, flags);
            }
            let n = count % bits;
            let r = if n == 0 {
                a
            } else if op == op::ROL {
                ((a << n) | (a >> (bits - n))) & m
            } else {
                ((a >> n) | (a << (bits - n))) & m
            };
            let msb = (r >> (bits - 1)) & 1;
            let (cf, of) = if op == op::ROL {
                (r & 1, msb ^ (r & 1))
            } else {
                (msb, msb ^ ((r >> (bits - 2)) & 1))
            };
            let mut f = flags & !(flag::CF | flag::OF);
            if cf != 0 {
                f |= flag::CF;
            }
            if of != 0 {
                f |= flag::OF;
            }
            (r, f)
        }
        op::IMUL2 => {
            let full = sext(a, bits) * sext(b & m, bits);
            let r = (full as u32) & m;
            let mut f = keep | szp(r, bits);
            if sext(r, bits) != full {
                f |= flag::CF | flag::OF;
            }
            (r, f)
        }
        op::BSR | op::BSF => {
            let src = b & m;
            if src == 0 {
                return (a, (flags & !flag::ZF) | flag::ZF);
            }
            let r = if op == op::BSR {
                31 - src.leading_zeros()
            } else {
                src.trailing_zeros()
            };
            (r, flags & !flag::ZF)
        }
        _ => (a, flags),
    }
}

pub mod md {
    pub const MUL: u32 = 0;
    pub const IMUL1: u32 = 1;
    pub const DIV: u32 = 2;
    pub const IDIV: u32 = 3;
}

/// One-operand MUL/IMUL/DIV/IDIV on AL/AX/EAX (and AH/DX/EDX). Returns 0, or 1 on divide error.
///
/// # Safety
/// `cpu` must point to a live `Cpu`.
pub unsafe extern "C" fn muldiv(cpu: *mut Cpu, kind: u32, src: u32, bits: u32) -> u32 {
    // SAFETY: caller contract.
    let c = unsafe { &mut *cpu };
    let m = mask(bits);
    let src = src & m;
    let (lo, hi) = match bits {
        8 => (c.gpr[EAX] & 0xFF, (c.gpr[EAX] >> 8) & 0xFF),
        16 => (c.gpr[EAX] & 0xFFFF, c.gpr[EDX] & 0xFFFF),
        _ => (c.gpr[EAX], c.gpr[EDX]),
    };
    let dividend = (u64::from(hi) << bits) | u64::from(lo);
    let (q, r) = match kind {
        md::MUL | md::IMUL1 => {
            let (full, overflow) = if kind == md::MUL {
                let full = u64::from(lo) * u64::from(src);
                (full, (full >> bits) != 0)
            } else {
                let prod = sext(lo, bits) * sext(src, bits);
                let low = (prod as u64 as u32) & m;
                (prod as u64, sext(low, bits) != prod)
            };
            let low = (full as u32) & m;
            let high = ((full >> bits) as u32) & m;
            c.flags &= !(flag::CF | flag::OF);
            if overflow {
                c.flags |= flag::CF | flag::OF;
            }
            (low, high)
        }
        _ => {
            if src == 0 {
                return 1;
            }
            if kind == md::DIV {
                let q = dividend / u64::from(src);
                if q > u64::from(m) {
                    return 1;
                }
                (q as u32, (dividend % u64::from(src)) as u32)
            } else {
                let n = sext_wide(dividend, 2 * bits);
                let d = i128::from(sext(src, bits));
                let q = n / d;
                let r = n % d;
                let lim = 1i128 << (bits - 1);
                if q >= lim || q < -lim {
                    return 1;
                }
                ((q as u32) & m, (r as u32) & m)
            }
        }
    };
    match bits {
        8 => c.gpr[EAX] = (c.gpr[EAX] & 0xFFFF_0000) | (r << 8) | q,
        16 => {
            c.gpr[EAX] = (c.gpr[EAX] & 0xFFFF_0000) | q;
            c.gpr[EDX] = (c.gpr[EDX] & 0xFFFF_0000) | r;
        }
        _ => {
            c.gpr[EAX] = q;
            c.gpr[EDX] = r;
        }
    }
    0
}

fn sext_wide(v: u64, bits: u32) -> i128 {
    let shift = 128 - bits;
    ((u128::from(v) << shift) as i128) >> shift
}

/// Forward `REP MOVS`/`REP STOS`: as many whole elements as fit before the next page
/// boundary of each pointer, in one block copy or fill, with one map check per page. False
/// (nothing done) when fewer than two elements fit, a page is unmapped, or a copy's
/// destination lies just above its source inside the range, where element-by-element order
/// matters. The element loop then does the next element (or reports the fault).
fn rep_chunk(c: &mut Cpu, kind: u32, n: u32) -> bool {
    let (si, di, count) = (c.gpr[ESI], c.gpr[EDI], c.gpr[ECX]);
    let room = |a: u32| 0x1000 - (a & 0xFFF);
    let bytes = if kind == st::MOVS {
        room(di).min(room(si))
    } else {
        room(di)
    };
    let k = (bytes / n).min(count);
    if k < 2 || !mapped(c, di, 1) || (kind == st::MOVS && !mapped(c, si, 1)) {
        return false;
    }
    let len = k * n;
    if kind == st::MOVS && di > si && u64::from(di) < u64::from(si) + u64::from(len) {
        return false;
    }
    // SAFETY: [di, di+len) and [si, si+len) each lie in one mapped page of the reservation.
    unsafe {
        let d = c.mem_base.add(di as usize);
        if kind == st::MOVS {
            // A forward element copy onto a lower address reads each source element before
            // any write reaches it, so a memmove gives the same bytes.
            std::ptr::copy(c.mem_base.add(si as usize), d, len as usize);
            c.gpr[ESI] = si.wrapping_add(len);
        } else {
            let v = c.gpr[EAX];
            match n {
                1 => std::ptr::write_bytes(d, v as u8, len as usize),
                2 => (0..k as usize).for_each(|i| d.cast::<u16>().add(i).write_unaligned(v as u16)),
                _ => (0..k as usize).for_each(|i| d.cast::<u32>().add(i).write_unaligned(v)),
            }
        }
    }
    c.gpr[EDI] = di.wrapping_add(len);
    c.gpr[ECX] = count - k;
    true
}

pub mod st {
    pub const MOVS: u32 = 0;
    pub const STOS: u32 = 1;
    pub const LODS: u32 = 2;
    pub const SCAS: u32 = 3;
    pub const CMPS: u32 = 4;
    /// `rep` field values.
    pub const REP_NONE: u32 = 0;
    pub const REP_E: u32 = 1;
    pub const REP_NE: u32 = 2;
}

/// True if `[addr, addr + len)` is mapped. An access that wraps past 4 GiB is never mapped.
fn mapped(c: &Cpu, addr: u32, len: u32) -> bool {
    let Some(end) = addr.checked_add(len - 1) else {
        return false;
    };
    ((addr >> 12)..=(end >> 12)).all(|page| {
        let page = page as usize;
        // SAFETY: page_map has 1 << 20 bits and page < 1 << 20.
        unsafe { *c.page_map.add(page / 8) & (1 << (page % 8)) != 0 }
    })
}

unsafe fn rd(c: &Cpu, addr: u32, bytes: u32) -> u32 {
    // SAFETY: caller checked `mapped`.
    unsafe {
        let p = c.mem_base.add(addr as usize);
        match bytes {
            1 => u32::from(*p),
            2 => u32::from(p.cast::<u16>().read_unaligned()),
            _ => p.cast::<u32>().read_unaligned(),
        }
    }
}

unsafe fn wr(c: &Cpu, addr: u32, bytes: u32, v: u32) {
    // SAFETY: caller checked `mapped`.
    unsafe {
        let p = c.mem_base.add(addr as usize);
        match bytes {
            1 => *p = v as u8,
            2 => p.cast::<u16>().write_unaligned(v as u16),
            _ => p.cast::<u32>().write_unaligned(v),
        }
    }
}

/// `repe cmps` / `repne scas`, forward: skips at once the elements, within the current page(s),
/// that don't end the loop (equal for `cmps`, different from the accumulator for `scas`),
/// leaving ECX, ESI, EDI and the flags as running them one by one would. The element that
/// ends the loop, one that crosses a page, and unmapped memory are left to the caller's
/// per-element path. False when nothing was skipped.
fn rep_skip(c: &mut Cpu, kind: u32, n: u32) -> bool {
    let (si, di) = (c.gpr[ESI], c.gpr[EDI]);
    let room = |a: u32| (0x1000 - (a & 0xFFF)) / n;
    let cmps = kind == st::CMPS;
    let mut cnt = c.gpr[ECX].min(room(di));
    if cmps {
        cnt = cnt.min(room(si));
    }
    if cnt == 0 || !mapped(c, di, 1) || (cmps && !mapped(c, si, 1)) {
        return false;
    }
    let len = (cnt * n) as usize;
    // SAFETY: both ranges lie inside one mapped page each (checked above).
    let d = unsafe { std::slice::from_raw_parts(c.mem_base.add(di as usize), len) };
    let k = if cmps {
        // SAFETY: as above.
        let src = unsafe { std::slice::from_raw_parts(c.mem_base.add(si as usize), len) };
        src.iter().zip(d).position(|(a, b)| a != b).map_or(cnt, |i| i as u32 / n)
    } else {
        let acc = c.gpr[EAX] & mask(n * 8);
        let mut k = cnt;
        for (i, e) in d.chunks_exact(n as usize).enumerate() {
            let mut v = 0u32;
            for (j, b) in e.iter().enumerate() {
                v |= u32::from(*b) << (8 * j);
            }
            if v == acc {
                k = i as u32;
                break;
            }
        }
        k
    };
    if k == 0 {
        return false;
    }
    let last = (k - 1) * n;
    // SAFETY: inside the checked ranges.
    let (a, b) = unsafe {
        let b = rd(c, di + last, n);
        let a = if cmps { rd(c, si + last, n) } else { c.gpr[EAX] & mask(n * 8) };
        (a, b)
    };
    c.flags = (alu(op::SUB, a, b, n * 8, c.flags) >> 32) as u32;
    if cmps {
        c.gpr[ESI] = si.wrapping_add(k * n);
    }
    c.gpr[EDI] = di.wrapping_add(k * n);
    c.gpr[ECX] -= k;
    true
}

/// String-op telemetry (`RS3_EXIT_STATS=1`): off unless translation turned it on.
static STATS_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const SIZES: usize = 3;
const BUCKETS: usize = 8;
/// Helper calls by `[kind][size][rep][df][ECX bucket]`; `ECX` buckets: 0, 1, 2-3, 4-15, 16-63,
/// 64-255, 256-4095, 4096 and up (always 0 for the non-REP forms: they run once).
static CALLS: [std::sync::atomic::AtomicU64; 5 * SIZES * 3 * 2 * BUCKETS] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 5 * SIZES * 3 * 2 * BUCKETS];
/// Elements those calls were asked for, same index.
static ELEMS: [std::sync::atomic::AtomicU64; 5 * SIZES * 3 * 2 * BUCKETS] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 5 * SIZES * 3 * 2 * BUCKETS];
/// `[0]` block copy/fill runs, `[1]` elements they did, `[2]` per-element loop iterations,
/// `[3]` compare-skip runs, `[4]` elements they skipped.
static PATHS: [std::sync::atomic::AtomicU64; 5] = [const { std::sync::atomic::AtomicU64::new(0) }; 5];

/// Turns string-op counting on (translation does this under `RS3_EXIT_STATS=1`).
pub(crate) fn enable_string_stats() {
    STATS_ON.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn stat_bucket(n: u32) -> usize {
    match n {
        0 => 0,
        1 => 1,
        2..=3 => 2,
        4..=15 => 3,
        16..=63 => 4,
        64..=255 => 5,
        256..=4095 => 6,
        _ => 7,
    }
}

fn stat_bump(c: &Cpu, kind: u32, n: u32, rep: u32) {
    use std::sync::atomic::Ordering::Relaxed;
    let ecx = if rep == st::REP_NONE { 1 } else { c.gpr[ECX] };
    let i = ((((kind as usize * SIZES + (n as usize).trailing_zeros() as usize) * 3 + rep as usize)
        * 2
        + usize::from(c.flags & flag::DF != 0))
        * BUCKETS)
        + stat_bucket(ecx);
    CALLS[i].fetch_add(1, Relaxed);
    ELEMS[i].fetch_add(u64::from(ecx), Relaxed);
}

fn path_bump(k: usize, by: u32) {
    if STATS_ON.load(std::sync::atomic::Ordering::Relaxed) {
        PATHS[k].fetch_add(u64::from(by), std::sync::atomic::Ordering::Relaxed);
    }
}

/// With `RS3_EXIT_STATS=1`: guest string-op helper calls and elements by op, size, REP form,
/// direction and ECX bucket (`<name>:calls`, `<name>:elems`), then `path:*` totals of how the
/// helper did them; zeros left out.
pub fn string_counts() -> Vec<(String, u64)> {
    use std::sync::atomic::Ordering::Relaxed;
    let mut v = Vec::new();
    let kinds = ["movs", "stos", "lods", "scas", "cmps"];
    let reps = ["", "_rep", "_repne"];
    let buckets = ["0", "1", "2-3", "4-15", "16-63", "64-255", "256-4095", "4096+"];
    for (i, (c, e)) in CALLS.iter().zip(&ELEMS).enumerate() {
        let (c, e) = (c.load(Relaxed), e.load(Relaxed));
        if c == 0 {
            continue;
        }
        let b = i % BUCKETS;
        let df = (i / BUCKETS) % 2;
        let rep = (i / BUCKETS / 2) % 3;
        let size = (i / BUCKETS / 6) % SIZES;
        let kind = i / BUCKETS / 6 / SIZES;
        let name = format!(
            "{}{}{}{}_ecx{}",
            kinds[kind],
            8 << size,
            reps[rep],
            ["", "_bwd"][df],
            buckets[b]
        );
        v.push((format!("{name}:calls"), c));
        v.push((format!("{name}:elems"), e));
    }
    let names = ["chunk_runs", "chunk_elems", "loop_iters", "skip_runs", "skip_elems"];
    v.extend(names.iter().zip(&PATHS).map(|(n, p)| (format!("path:{n}"), p.load(Relaxed))));
    v
}

/// MOVS/STOS/LODS/SCAS/CMPS with optional REP/REPE/REPNE. Returns 0, or 1 on a page fault
/// (`fault_addr`/`fault_write` set; registers reflect completed iterations).
///
/// # Safety
/// `cpu` must point to a live `Cpu` with valid `mem_base`/`page_map`.
pub unsafe extern "C" fn string_op(cpu: *mut Cpu, kind: u32, bits: u32, rep: u32) -> u32 {
    // SAFETY: caller contract.
    let c = unsafe { &mut *cpu };
    let n = bits / 8;
    if STATS_ON.load(std::sync::atomic::Ordering::Relaxed) {
        stat_bump(c, kind, n, rep);
    }
    let step = if c.flags & flag::DF != 0 {
        n.wrapping_neg()
    } else {
        n
    };
    let bulk = rep != st::REP_NONE && step == n && (kind == st::MOVS || kind == st::STOS);
    let scan = step == n
        && ((kind == st::CMPS && rep == st::REP_E) || (kind == st::SCAS && rep == st::REP_NE));
    loop {
        if rep != st::REP_NONE && c.gpr[ECX] == 0 {
            return 0;
        }
        if bulk {
            let before = c.gpr[ECX];
            if rep_chunk(c, kind, n) {
                path_bump(0, 1);
                path_bump(1, before - c.gpr[ECX]);
                continue;
            }
        }
        if scan {
            let before = c.gpr[ECX];
            if rep_skip(c, kind, n) {
                path_bump(3, 1);
                path_bump(4, before - c.gpr[ECX]);
                continue;
            }
        }
        path_bump(2, 1);
        let (si, di) = (c.gpr[ESI], c.gpr[EDI]);
        let fault = |c: &mut Cpu, a: u32, w: bool| {
            c.fault_addr = a;
            c.fault_write = w as u32;
            1
        };
        match kind {
            st::MOVS => {
                if !mapped(c, si, n) {
                    return fault(c, si, false);
                }
                if !mapped(c, di, n) {
                    return fault(c, di, true);
                }
                // SAFETY: both checked.
                unsafe { wr(c, di, n, rd(c, si, n)) };
                c.gpr[ESI] = si.wrapping_add(step);
                c.gpr[EDI] = di.wrapping_add(step);
            }
            st::STOS => {
                if !mapped(c, di, n) {
                    return fault(c, di, true);
                }
                // SAFETY: checked.
                unsafe { wr(c, di, n, c.gpr[EAX]) };
                c.gpr[EDI] = di.wrapping_add(step);
            }
            st::LODS => {
                if !mapped(c, si, n) {
                    return fault(c, si, false);
                }
                // SAFETY: checked.
                let v = unsafe { rd(c, si, n) };
                let m = mask(bits);
                c.gpr[EAX] = (c.gpr[EAX] & !m) | v;
                c.gpr[ESI] = si.wrapping_add(step);
            }
            _ => {
                let (a, b) = if kind == st::SCAS {
                    if !mapped(c, di, n) {
                        return fault(c, di, false);
                    }
                    c.gpr[EDI] = di.wrapping_add(step);
                    // SAFETY: checked.
                    (c.gpr[EAX] & mask(bits), unsafe { rd(c, di, n) })
                } else {
                    if !mapped(c, si, n) {
                        return fault(c, si, false);
                    }
                    if !mapped(c, di, n) {
                        return fault(c, di, false);
                    }
                    c.gpr[ESI] = si.wrapping_add(step);
                    c.gpr[EDI] = di.wrapping_add(step);
                    // SAFETY: checked.
                    unsafe { (rd(c, si, n), rd(c, di, n)) }
                };
                c.flags = (alu(op::SUB, a, b, bits, c.flags) >> 32) as u32;
            }
        }
        if rep == st::REP_NONE {
            return 0;
        }
        c.gpr[ECX] = c.gpr[ECX].wrapping_sub(1);
        let zf = c.flags & flag::ZF != 0;
        if (kind == st::SCAS || kind == st::CMPS)
            && ((rep == st::REP_E && !zf) || (rep == st::REP_NE && zf))
        {
            return 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(o: u32, a: u32, b: u32, bits: u32, flags: u32) -> (u32, u32) {
        let v = alu(o, a, b, bits, flags);
        (v as u32, (v >> 32) as u32)
    }

    #[test]
    fn add8_carry_and_overflow() {
        let (r, f) = run(op::ADD, 0x7F, 1, 8, 0);
        assert_eq!(r, 0x80);
        assert_ne!(f & flag::OF, 0);
        assert_eq!(f & flag::CF, 0);
        let (r, f) = run(op::ADD, 0xFF, 1, 8, 0);
        assert_eq!(r, 0);
        assert_ne!(f & flag::CF, 0);
        assert_ne!(f & flag::ZF, 0);
    }

    #[test]
    fn sbb_uses_carry() {
        let (r, f) = run(op::SBB, 5, 5, 32, flag::CF);
        assert_eq!(r, 0xFFFF_FFFF);
        assert_ne!(f & flag::CF, 0);
    }

    #[test]
    fn inc_preserves_cf() {
        let (_, f) = run(op::INC, 1, 0, 32, flag::CF);
        assert_ne!(f & flag::CF, 0);
    }

    #[test]
    fn neg_sets_cf_unless_zero() {
        assert_ne!(run(op::NEG, 1, 0, 32, 0).1 & flag::CF, 0);
        assert_eq!(run(op::NEG, 0, 0, 32, 0).1 & flag::CF, 0);
    }

    #[test]
    fn imul_overflow() {
        let (r, f) = run(op::IMUL2, 0x10000, 0x10000, 32, 0);
        assert_eq!(r, 0);
        assert_ne!(f & flag::OF, 0);
        let (r, f) = run(op::IMUL2, (-7i32) as u32, 6, 32, 0);
        assert_eq!(r as i32, -42);
        assert_eq!(f & flag::OF, 0);
    }

    #[test]
    fn parity_even() {
        assert_ne!(run(op::AND, 0x3, 0xFF, 32, 0).1 & flag::PF, 0);
        assert_eq!(run(op::AND, 0x1, 0xFF, 32, 0).1 & flag::PF, 0);
    }
}
