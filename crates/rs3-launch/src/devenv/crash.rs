//! Crash bundles: everything known about a run that ended in an error, in one text file.

use std::fmt::Write;

/// Hosted calls listed, most frequent first.
const TOP_CALLS: usize = 40;
/// Lines of the game's own log kept.
const LOG_LINES: usize = 80;

/// The text of `crash.txt`.
#[allow(clippy::too_many_arguments)]
pub fn report(
    error: &str,
    recent: &[u32],
    threads: &[String],
    calls: &[(String, u64)],
    audio: &dsound::Stats,
    log: &str,
    config: &str,
    build: &str,
) -> String {
    let mut r = String::new();
    let _ = writeln!(r, "== error ==\n{error}\n");
    let blocks: Vec<String> = recent.iter().map(|b| format!("{b:08x}")).collect();
    let _ = writeln!(
        r,
        "== recent blocks ==\n(oldest first) {}\n",
        blocks.join(" ")
    );
    let _ = writeln!(r, "== threads ==\n{}\n", threads.join("\n"));
    let _ = writeln!(r, "== hosted calls (top {TOP_CALLS}) ==");
    for (name, n) in calls.iter().take(TOP_CALLS) {
        let _ = writeln!(r, "{n:>10}  {name}");
    }
    let _ = writeln!(r, "\n== audio ==\n{audio:?}\n");
    let lines: Vec<&str> = log.lines().collect();
    let tail = &lines[lines.len().saturating_sub(LOG_LINES)..];
    let _ = writeln!(
        r,
        "== game log (last {LOG_LINES} lines) ==\n{}\n",
        tail.join("\n")
    );
    let _ = writeln!(r, "== config ==\n{config}\n");
    let _ = writeln!(r, "== build ==\n{build}");
    r
}

/// The `== fault ==` section: the access violation's instruction, the address it touched and
/// the registers. `read` gives the dword at an address, or `None` where memory is unmapped,
/// so each register says whether it points anywhere: a register that is not mapped is a bad
/// pointer, one that is mapped and holds a stale object is a dangling one.
pub fn fault_section(
    eip: u32,
    addr: u32,
    write: bool,
    gpr: &[u32; 8],
    read: impl Fn(u32) -> Option<u32>,
) -> String {
    const NAMES: [&str; 8] = ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"];
    let mut r = format!(
        "\n== fault ==\n{} of 0x{addr:08x} at eip 0x{eip:08x}\n",
        if write { "write" } else { "read" }
    );
    for (name, &v) in NAMES.iter().zip(gpr) {
        let at = read(v).map_or_else(|| "unmapped".to_owned(), |d| format!("{d:08x}"));
        let _ = writeln!(r, "{name} {v:08x}  [{name}] {at}");
    }
    r
}

/// The line under the `== fault ==` registers when fast registers were on: only ESP and EBP
/// are stored on every write then, so the others hold the value of the translation's last store
/// point (its entry or last helper call), not the one at the fault.
pub fn fault_regs_note(fast_regs: bool) -> Option<&'static str> {
    fast_regs.then_some(
        "(fast registers: esp and ebp are exact, the others may be stale; RS3_FAST_REGS=0 for exact ones)\n",
    )
}

/// Bytes of guest stack above the faulting ESP searched for script frames.
const SCRIPT_SCAN: u32 = 64 * 1024;
/// `UStruct::Script` (`TArray<BYTE>`: data, count): where a function's bytecode lives.
const STRUCT_SCRIPT: u32 = 0x4c;

/// The `== script stack ==` section: every UnrealScript `FFrame` found on the guest stack from
/// `esp` up, innermost first, as `function +offset on object`. An `FFrame` starts with Core's
/// `FFrame` or `FStateFrame` vtable (`frame_vtables`), then `Node` (the function or state), `Object` and `Code`
/// (the next bytecode); the offset is `Code` from the start of `Node`'s script. A crash inside
/// the script VM (a bad context object, an out-of-range array) then names the function and the
/// bytecode position it was at. `name` describes a live object, `None` for anything else.
pub fn script_stack_section(
    esp: u32,
    frame_vtables: &[u32],
    read: impl Fn(u32) -> Option<u32>,
    name: impl Fn(u32) -> Option<String>,
) -> String {
    let mut r = String::from("\n== script stack (innermost first) ==\n");
    let mut found = 0;
    for a in (esp..esp.saturating_add(SCRIPT_SCAN)).step_by(4) {
        if !read(a).is_some_and(|v| frame_vtables.contains(&v)) {
            continue;
        }
        let (Some(node), Some(obj), Some(code)) = (read(a + 4), read(a + 8), read(a + 12)) else {
            continue;
        };
        let Some(func) = name(node) else { continue };
        let at = match (read(node.wrapping_add(STRUCT_SCRIPT)), read(node.wrapping_add(STRUCT_SCRIPT + 4))) {
            (Some(data), Some(n)) if code >= data && code - data <= n => format!("+0x{:04x}", code - data),
            _ => format!("code 0x{code:08x}"),
        };
        let on = name(obj).unwrap_or_else(|| format!("0x{obj:08x} (not an object)"));
        let _ = writeln!(r, "{func} {at} on {on}  (frame at 0x{a:08x})");
        found += 1;
    }
    if found == 0 {
        r.push_str("(no script frames)\n");
    }
    r
}

static PANIC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Keeps each panic's message, location and backtrace for the crash bundle (they would only
/// reach stderr, which is lost when the game is started from a desktop entry). Chains to the
/// previous hook, so stderr still gets the usual report. Installed once.
pub fn install_panic_capture() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let loc = info
                .location()
                .map_or_else(|| "unknown location".into(), |l| l.to_string());
            let msg = info
                .payload()
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| info.payload().downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "(no message)".into());
            let bt = std::backtrace::Backtrace::force_capture();
            let text = format!("{msg}\nat {loc}\nbacktrace:\n{bt}");
            *PANIC.lock().unwrap_or_else(|p| p.into_inner()) = Some(text);
            prev(info);
        }));
    });
}

/// The last captured panic (message, location, backtrace), taken once.
pub fn take_panic_info() -> Option<String> {
    PANIC.lock().unwrap_or_else(|p| p.into_inner()).take()
}

/// Frames of the guest EBP chain a native crash bundle lists.
const EBP_FRAMES: usize = 16;

/// The `== native context ==` section (native execution only): the guest's 32-bit registers
/// from the signal frame at the last fault or watchdog stop, and the EBP chain (frame pointer
/// and return address per frame, innermost first; it ends at the first frame that is unmapped or
/// does not move up the stack).
pub fn native_context_section(
    signal: i32,
    eip: u32,
    eflags: u32,
    gpr: &[u32; 8],
    read: impl Fn(u32) -> Option<u32>,
) -> String {
    const NAMES: [&str; 8] = ["eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi"];
    let mut r = format!("\n== native context ==\nsignal {signal} at eip 0x{eip:08x}, eflags 0x{eflags:08x}\n");
    let regs: Vec<String> = NAMES.iter().zip(gpr).map(|(n, v)| format!("{n} {v:08x}")).collect();
    let _ = writeln!(r, "{}", regs.join("  "));
    let _ = writeln!(r, "ebp chain (innermost first):");
    let mut ebp = gpr[5];
    for i in 0..EBP_FRAMES {
        let (Some(prev), Some(ret)) = (read(ebp), read(ebp.wrapping_add(4))) else {
            break;
        };
        let _ = writeln!(r, "  #{i:<2} ebp {ebp:08x}  ret {ret:08x}");
        if prev <= ebp {
            break;
        }
        ebp = prev;
    }
    r
}

/// The `== native run ==` section (native execution on Windows): the system's build, how often the guest's
/// FS base had to be set again, and where each library lies (`base size name`). A library's name
/// goes without its folder: a folder can hold the player's name, and people send these files on.
pub fn native_run_section(system: &str, fs_repairs: u64, modules: &[(&str, u32, u32)]) -> String {
    let mut r = format!("\n== native run ==\nsystem {system}, FS repairs {fs_repairs}\nlibraries:\n");
    for (name, base, size) in modules {
        let file = name.rsplit(['\\', '/']).next().unwrap_or(name);
        let _ = writeln!(r, "{base:08x} {size:08x} {file}");
    }
    r
}

#[cfg(test)]
mod tests {
    use super::{fault_regs_note, fault_section, native_context_section, native_run_section, script_stack_section};

    #[test]
    fn a_native_run_names_its_libraries_without_their_folders() {
        let r = native_run_section(
            "Windows 10.0.1",
            7,
            &[("core.dll", 0x1010_0000, 0x10_0000), (r"D:\someone\x\engine.dll", 0x1030_0000, 0x20_0000)],
        );
        assert!(r.contains("system Windows 10.0.1, FS repairs 7\n"), "{r}");
        assert!(r.contains("10100000 00100000 core.dll\n"), "{r}");
        assert!(r.contains("10300000 00200000 engine.dll\n"), "{r}");
        assert!(!r.contains("someone"), "{r}");
    }

    #[test]
    fn native_context_walks_the_ebp_chain() {
        let mem = std::collections::HashMap::from([
            (0x1000u32, 0x1100u32),
            (0x1004, 0x4010_0000),
            (0x1100, 0x1200),
            (0x1104, 0x4020_0000),
            (0x1200, 0x0F00), // goes down the stack: the walk stops after this frame
            (0x1204, 0x4030_0000),
        ]);
        let gpr = [1, 2, 3, 4, 0x0FF0, 0x1000, 7, 8];
        let text = native_context_section(11, 0x4000_1234, 0x246, &gpr, |a| mem.get(&a).copied());
        assert!(text.contains("signal 11 at eip 0x40001234, eflags 0x00000246"), "{text}");
        assert!(text.contains("ebp 00001000"), "{text}");
        assert!(text.contains("#0  ebp 00001000  ret 40100000"), "{text}");
        assert!(text.contains("#2  ebp 00001200  ret 40300000"), "{text}");
        assert!(!text.contains("#3"), "{text}");
    }

    #[test]
    fn with_fast_registers_the_report_says_which_registers_may_be_stale() {
        let note = fault_regs_note(true).unwrap();
        assert!(note.contains("esp and ebp are exact"), "{note}");
        assert!(note.contains("RS3_FAST_REGS=0"), "{note}");
        assert_eq!(fault_regs_note(false), None);
    }

    #[test]
    fn the_script_stack_lists_each_frame_innermost_first_with_its_bytecode_offset() {
        // Two FFrames on the stack above ESP 0x1000: an inner one at 0x1010 (Search.Progress, code
        // 0x2a bytes into its script) and an outer one at 0x1100 (Search.Timer).
        const VT: u32 = 0x1015_a3dc;
        let mem: std::collections::HashMap<u32, u32> = [
            (0x1010, VT), (0x1014, 0x500), (0x1018, 0x900), (0x101c, 0x702a),
            (0x1100, VT), (0x1104, 0x600), (0x1108, 0x900), (0x110c, 0x8004),
            (0x1080, VT), (0x1084, 0x12345), // not a frame: its node is not an object
            (0x500 + 0x4c, 0x7000), (0x500 + 0x50, 0x100),
            (0x600 + 0x4c, 0x8000), (0x600 + 0x50, 0x40),
        ]
        .into_iter()
        .collect();
        let names = |o: u32| match o {
            0x500 => Some("SmartTargetSearch.Progress (Function)".to_owned()),
            0x600 => Some("SmartTargetSearch.Timer (Function)".to_owned()),
            0x900 => Some("Embassy.SmartTargetSearch0 (SmartTargetSearch)".to_owned()),
            _ => None,
        };
        let text = script_stack_section(0x1000, &[VT], |a| mem.get(&a).copied(), names);
        let inner = text.find("SmartTargetSearch.Progress (Function) +0x002a").expect(&text);
        let outer = text.find("SmartTargetSearch.Timer (Function) +0x0004").expect(&text);
        assert!(inner < outer, "innermost first: {text}");
        assert!(text.contains("on Embassy.SmartTargetSearch0"), "{text}");
        assert_eq!(text.matches(" +0x").count(), 2, "the fake frame is skipped: {text}");
    }

    #[test]
    fn the_fault_section_says_which_registers_point_at_memory() {
        let gpr = [0, 0x1000, 0, 0, 0x2000, 0, 0x0DED_BEEF, 0];
        let text = fault_section(0x1011_c867, 0x0DED_BEEF, false, &gpr, |a| {
            (a == 0x1000).then_some(0xAABB_CCDD)
        });
        assert!(text.contains("read of 0x0dedbeef"), "{text}");
        assert!(text.contains("at eip 0x1011c867"), "{text}");
        assert!(text.contains("ecx 00001000  [ecx] aabbccdd"), "{text}");
        assert!(text.contains("esi 0dedbeef  [esi]"), "{text}");
        assert!(text.contains("[esi] unmapped"), "{text}");
    }
}
