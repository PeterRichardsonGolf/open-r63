//! `RS3_EXEC`: which backend runs the guest, and why the launcher fell back.

use rs3_launch::backend::{self, Choice};
use rs3_launch::settings::ExecSetting;
use x86_jit::ExecMode;
use x86_jit::native::NativeUnavailable;

#[test]
fn pick_table() {
    let no = || Err(NativeUnavailable::NoCompat32);
    assert_eq!(backend::pick(Choice::Jit, Ok(())), (ExecMode::Jit, None));
    assert_eq!(backend::pick(Choice::Jit, no()), (ExecMode::Jit, None));
    assert_eq!(
        backend::pick(Choice::Native, Ok(())),
        (ExecMode::Native, None)
    );
    assert_eq!(
        backend::pick(Choice::Auto, Ok(())),
        (ExecMode::Native, None)
    );
    let why = Some(NativeUnavailable::NoCompat32.to_string());
    assert_eq!(
        backend::pick(Choice::Native, no()),
        (ExecMode::Jit, why.clone())
    );
    assert_eq!(backend::pick(Choice::Auto, no()), (ExecMode::Jit, why));
}

#[test]
fn rs3_exec_wins_over_the_setting() {
    for setting in [ExecSetting::Auto, ExecSetting::Safe] {
        assert_eq!(backend::choice(Some("jit"), setting), Choice::Jit);
        assert_eq!(backend::choice(Some("native"), setting), Choice::Native);
        assert_eq!(backend::choice(Some("AUTO"), setting), Choice::Auto);
    }
    // Unset, empty or unknown: what the player set, and `auto` is the platform's default.
    for nothing in [None, Some(""), Some("fast")] {
        assert_eq!(backend::choice(nothing, ExecSetting::Auto), backend::DEFAULT_CHOICE);
        assert_eq!(backend::choice(nothing, ExecSetting::Safe), Choice::Jit);
    }
}

#[test]
fn native_is_the_default_on_linux_and_windows_x86_64() {
    // They run the guest natively when the machine allows it (auto: the JIT, with the reason
    // logged, when it does not); other platforms translate.
    let native = cfg!(all(target_arch = "x86_64", any(target_os = "linux", windows)));
    let want = if native { Choice::Auto } else { Choice::Jit };
    assert_eq!(backend::DEFAULT_CHOICE, want);
}

#[test]
fn required_native_refused_is_an_error() {
    // RS3_EXEC_REQUIRE=1 (the both-mode test runner): a native start that fell back to the JIT
    // fails the run instead of passing silently on the JIT.
    assert_eq!(backend::check_required(Choice::Native, None, true), Ok(()));
    assert_eq!(backend::check_required(Choice::Jit, None, true), Ok(()));
    assert_eq!(backend::check_required(Choice::Native, Some("no LDT"), false), Ok(()));
    let err = backend::check_required(Choice::Native, Some("no LDT"), true).unwrap_err();
    assert!(err.contains("RS3_EXEC_REQUIRE") && err.contains("no LDT"), "{err}");
    assert!(backend::check_required(Choice::Auto, Some("no LDT"), true).is_err());
}

#[test]
fn native_options_from_rs3_native_cpuid() {
    use x86_jit::native::{CpuidMode, NativeOptions};
    let o = |c, v| backend::native_options(c, v);
    assert_eq!(o(None, false), NativeOptions { cpuid: None, virtual_tsc: false });
    assert_eq!(o(Some("auto"), true), NativeOptions { cpuid: None, virtual_tsc: true });
    assert_eq!(o(Some("patch"), false).cpuid, Some(CpuidMode::Patched));
    assert_eq!(o(Some("Faulting"), false).cpuid, Some(CpuidMode::Faulting));
    assert_eq!(o(Some("real"), false).cpuid, Some(CpuidMode::Real));
    assert_eq!(o(Some("bogus"), false).cpuid, None);
}

#[test]
fn panel_line_names_the_backend() {
    let top = [("kernel32.dll!Sleep".to_owned(), 900u64), ("msvcr71.dll!free".to_owned(), 40)];
    let native = backend::panel_text("native", None, 1789.6, Some("faulting"), Some("real"), &top);
    assert_eq!(
        native,
        "exec: native, 1790 crossings/frame, cpuid faulting, tsc real; top: kernel32.dll!Sleep 900, msvcr71.dll!free 40"
    );
    assert_eq!(backend::panel_text("jit", None, 0.0, None, None, &[]), "exec: jit");
    assert_eq!(
        backend::panel_text("jit", Some("no LDT"), 0.0, None, None, &[]),
        "exec: jit (native refused: no LDT)"
    );
}

#[test]
fn exec_json_has_top_thunks_cpuid_tsc() {
    let mut m = x86_jit::Machine::new(guest_mem::GuestMemory::new().unwrap()).unwrap();
    m.register_host("test.dll", "f", |_| Ok(x86_jit::HostRet::Ret));
    let v = backend::exec_json(&m, 1);
    assert_eq!(v["backend"], "jit");
    assert!(v["top_thunks"].is_array(), "{v}");
    assert!(v["cpuid"].is_null() && v["tsc"].is_null(), "{v}");
}

#[test]
fn native_keeps_its_own_hle_verification_store() {
    use std::path::{Path, PathBuf};
    let data = Some(Path::new("/d"));
    assert_eq!(rs3_launch::hle_verified_store(None, data, false), Some(PathBuf::from("/d/cache/hle-verified.json")));
    assert_eq!(
        rs3_launch::hle_verified_store(None, data, true),
        Some(PathBuf::from("/d/cache/hle-verified.json.native"))
    );
    let env = std::ffi::OsStr::new("/x/v.json");
    assert_eq!(rs3_launch::hle_verified_store(Some(env), data, true), Some(PathBuf::from("/x/v.json.native")));
    assert_eq!(rs3_launch::hle_verified_store(None, None, true), None);
}

#[test]
fn rs3_native_tsc_overrides_the_virtual_clock_default() {
    assert!(backend::virtual_tsc(None, true));
    assert!(!backend::virtual_tsc(None, false));
    assert!(!backend::virtual_tsc(Some("real"), true), "a bench at a fixed rate keeps the real TSC");
    assert!(backend::virtual_tsc(Some("virtual"), false));
    assert!(backend::virtual_tsc(Some("auto"), true));
}

#[test]
fn only_a_game_run_that_may_be_native_takes_the_low_memory_first() {
    use std::ffi::OsStr;
    let play = Some(OsStr::new("play"));
    assert!(backend::wants_memory_first(play, Some("native")));
    assert!(backend::wants_memory_first(play, Some("AUTO")));
    assert!(!backend::wants_memory_first(play, Some("jit")));
    let default_is_native = backend::DEFAULT_CHOICE != Choice::Jit;
    assert_eq!(backend::wants_memory_first(play, None), default_is_native);
    assert_eq!(backend::wants_memory_first(play, Some("nonsense")), default_is_native);
    assert!(!backend::wants_memory_first(Some(OsStr::new("inspect")), Some("native")));
    assert!(!backend::wants_memory_first(None, Some("native")));
}

#[test]
fn memory_that_could_not_be_held_is_the_reason_for_the_translator() {
    let why = || Some("in use".to_string());
    assert_eq!(backend::with_memory((ExecMode::Native, None), why()), (ExecMode::Jit, why()));
    assert_eq!(backend::with_memory((ExecMode::Native, None), None), (ExecMode::Native, None));
    let refused = (ExecMode::Jit, Some("no 32-bit code".to_string()));
    assert_eq!(backend::with_memory(refused.clone(), why()), refused, "the first reason stays");
    assert_eq!(backend::with_memory((ExecMode::Jit, None), why()), (ExecMode::Jit, None), "not asked for");
}

#[test]
fn a_taken_dll_base_is_named() {
    let taken = |at, len| backend::first_taken(backend::NEEDED, [(at, len, "overlay.dll")]);
    let why = taken(0x1030_0000, 0x1000).expect("the engine's place");
    for part in ["Engine.dll", "0x10300000", "overlay.dll"] {
        assert!(why.contains(part), "{why}");
    }
    // Only the end of the taken range reaches into it, or only its last page is hit.
    assert!(taken(0x102F_0000, 0x1_1000).unwrap().contains("0x10300000"));
    assert!(taken(0x107E_B000, 0x1000).unwrap().contains("0x107eb000"));
    // The last page below 4 GiB: the sums must not wrap.
    assert!(taken(0xFFFF_F000, 0x1000).unwrap().contains("native mode's own pages"));
}

#[test]
fn a_taken_page_nobody_needs_is_fine() {
    let free = |at, len| assert_eq!(backend::first_taken(backend::NEEDED, [(at, len, "private memory")]), None);
    free(0x7FFE_0000, 0x1_0000); // where Windows keeps its shared data
    free(0x102F_F000, 0x1000); // touches Engine.dll's first page from below
    free(0x107E_C000, 0x1000); // and its last from above
    assert_eq!(backend::first_taken(backend::NEEDED, []), None);
}
