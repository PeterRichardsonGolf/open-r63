//! The game's own allocator, called in the running game: `Malloc(0)` gives a block that can be freed, 1 and 16 bytes are
//! as before, and `Realloc` with a size of 0 frees. Through the translator, and directly on the processor where the
//! machine can. Without `malloczero` the first call ends the game. Game-gated.

mod common;

use std::sync::{Arc, Mutex};

use rs3_launch::{Backend, FrameProbe, PlayConfig, RendererKind, play};
use x86_jit::{ExecMode, Machine};

/// `FMallocAnsi` in `UCC.exe`, and its functions by their place in its table.
const ALLOCATOR: u32 = 0x0041_08d4;
const MALLOC: u32 = 0;
const REALLOC: u32 = 1;
const FREE: u32 = 2;

fn call(m: &mut Machine, method: u32, args: &[u32]) -> u32 {
    let table = m.mem().read_u32(ALLOCATOR).unwrap();
    let f = m.mem().read_u32(table + 4 * method).unwrap();
    m.call_this(f, ALLOCATOR, args).unwrap()
}

/// Two blocks of 0 bytes, one of 1 and one of 16, then what `Realloc` gives for 0 bytes.
fn try_it(m: &mut Machine) -> ([u32; 4], [u32; 2]) {
    let blocks = [0, 0, 1, 16].map(|size| call(m, MALLOC, &[size, 0]));
    m.mem_mut().write_u8(blocks[2], 1).unwrap();
    m.mem_mut().write_bytes(blocks[3], &[2; 16]).unwrap();
    for b in blocks {
        call(m, FREE, &[b]);
    }
    let held = call(m, MALLOC, &[16, 0]);
    (blocks, [call(m, REALLOC, &[held, 0, 0]), call(m, REALLOC, &[0, 0, 0])])
}

#[test]
fn the_games_allocator_gives_a_block_for_nothing() {
    if let Some(why) = common::skip_reason(false) {
        return common::skipped("the_games_allocator_gives_a_block_for_nothing", &why);
    }
    let game = std::env::var_os("RS3_GAME_DIR").map_or_else(|| common::root().join("game"), Into::into);
    let mut modes = vec!["jit"];
    match x86_jit::native::probe() {
        Ok(_) => modes.push("native"),
        Err(why) => eprintln!("native execution unavailable here ({why}): the translator only"),
    }
    for mode in modes {
        // SAFETY: the only test in this binary; set while no game runs.
        unsafe { std::env::set_var("RS3_EXEC", mode) };
        let base = common::root().join(format!(".run/tests/malloc-zero-{mode}"));
        let _ = std::fs::remove_dir_all(&base);
        let mut cfg = PlayConfig::new(game.clone(), base.join("overlay"));
        cfg.backend = Backend::Headless(640, 480);
        cfg.renderer = RendererKind::Null;
        cfg.audio = false;
        cfg.max_frames = Some(10);
        let want = if mode == "native" { ExecMode::Native } else { ExecMode::Jit };
        let got = Arc::new(Mutex::new(None));
        let g = got.clone();
        cfg.frame_probe = Some(FrameProbe::new(move |frame, m| {
            if frame == 5 {
                *g.lock().unwrap() = Some((m.exec_mode(), try_it(m)));
            }
        }));
        let out = play(cfg);
        assert!(out.exit.is_ok(), "{mode}: {:?}", out.exit);
        let (ran, (blocks, resized)) = got.lock().unwrap().take().expect("frame 5 was reached");
        assert_eq!(ran, want, "the mode that was asked for is the one that ran");
        eprintln!("{mode}: {blocks:x?} {resized:x?}");
        assert!(blocks.iter().all(|b| *b != 0), "{mode}: {blocks:x?}");
        assert_ne!(blocks[0], blocks[1], "{mode}: each its own block");
        assert_eq!(resized, [0, 0], "{mode}: Realloc with a size of 0 frees");
    }
}
