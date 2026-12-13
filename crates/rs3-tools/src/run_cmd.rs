//! `rs3 run`: runs a game executable (UCC.exe in R2) translated, with the hosted OS layer.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use win_api::ProcessConfig;

pub struct Options {
    pub game: PathBuf,
    /// `--overlay`, else `RS3_OVERLAY_DIR`, else `.run/overlay`.
    pub overlay: Option<PathBuf>,
    pub stats: bool,
    pub exe: String,
    pub args: Vec<String>,
}

pub fn run(o: Options) -> Result<ExitCode, String> {
    if !o.game.is_dir() {
        return Err(format!("game directory {} not found", o.game.display()));
    }
    let name = Path::new(&o.exe)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| o.exe.clone());
    let overlay = o
        .overlay
        .or_else(|| std::env::var_os("RS3_OVERLAY_DIR").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(".run/overlay"));
    let mut cfg = ProcessConfig::new(&o.game, &overlay);
    cfg.exe_path = format!(r"{}\System\{name}", win_api::GUEST_ROOT);
    cfg.args = o.args;
    cfg.echo_output = true;
    let (m, r) = win_api::run::run_program(cfg);
    if o.stats {
        print_stats(&m);
    }
    match r {
        Ok(code) => Ok(ExitCode::from((code & 0xFF) as u8)),
        Err(e) => {
            let recent: Vec<String> = m
                .recent_blocks()
                .iter()
                .map(|e| format!("{e:08x}"))
                .collect();
            Err(format!(
                "{e}\nrecent guest blocks (oldest first): {}",
                recent.join(" ")
            ))
        }
    }
}

fn print_stats(m: &x86_jit::Machine) {
    let st = m.ext::<win_api::WinState>().expect("win-api installed");
    eprintln!("--- rs3 run stats ---");
    eprintln!(
        "blocks: {} translated, {} run",
        m.blocks_translated(),
        m.blocks_run
    );
    eprintln!(
        "heap: {} bytes live, {} high-water",
        st.heaps.bytes_in_use, st.heaps.high_water
    );
    eprintln!(
        "threads: {} created, {} switches",
        st.threads_created, st.threads.switches
    );
    let (d, h) = m.seh_stats();
    eprintln!("seh: {d} dispatches, {h} handler calls");
    eprintln!("os calls:");
    for (name, n) in win_api::calls(m) {
        eprintln!("  {name} x{n}");
    }
    eprintln!("vfs opens:");
    for (path, origin) in &st.vfs_opens {
        eprintln!("  {origin:?} {path}");
    }
}
