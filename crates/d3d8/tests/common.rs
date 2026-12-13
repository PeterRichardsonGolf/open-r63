//! Shared setup: a machine with the OS layer, a headless window and d3d8 on a NullRenderer.

#![allow(dead_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use d3d8::{NullLog, NullRenderer};
use guest_mem::GuestMemory;
use win_api::testing::{scratch, stdcall};
use win_api::window::HeadlessBackend;
use x86_jit::Machine;

pub const DEV: &str = "com:IDirect3DDevice8";
pub const D3D: &str = "com:IDirect3D8";
pub const TEX: &str = "com:IDirect3DTexture8";

pub struct Env {
    pub m: Machine,
    pub log: Rc<RefCell<NullLog>>,
    pub root: PathBuf,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn env(trace: Option<PathBuf>) -> Env {
    let (renderer, log) = NullRenderer::new();
    env_with(Box::new(renderer), log, trace)
}

/// [`env`] with another renderer (`log` is what [`Env::log`] hands back).
pub fn env_with(renderer: Box<dyn d3d8::Renderer>, log: Rc<RefCell<NullLog>>, trace: Option<PathBuf>) -> Env {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!(
        "rs3-d3d8-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("game/System")).unwrap();
    std::fs::create_dir_all(root.join("overlay")).unwrap();
    let mut m = Machine::new(GuestMemory::new().unwrap()).unwrap();
    win_api::install(
        &mut m,
        win_api::ProcessConfig::new(root.join("game"), root.join("overlay")),
    );
    win_api::install_window(&mut m, Box::new(HeadlessBackend::new(640, 480)));
    d3d8::install(&mut m, renderer, trace);
    Env { m, log, root }
}

pub fn call(m: &mut Machine, dll: &str, name: &str, args: &[u32]) -> u32 {
    stdcall(m, dll, name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Direct3DCreate8 + CreateDevice (windowed, 640x480, back buffer X8R8G8B8).
pub fn device(m: &mut Machine) -> (u32, u32) {
    let d3d = call(m, "d3d8.dll", "Direct3DCreate8", &[220]);
    assert_ne!(d3d, 0);
    // D3DPRESENT_PARAMETERS: w, h, format, count, msaa, swap, hwnd, windowed, autodepth,
    // depthformat, flags, refresh, interval.
    let pp: Vec<u8> = [640u32, 480, 22, 1, 0, 1, 0, 1, 1, 75, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let pp = scratch(m, &pp);
    let out = scratch(m, &[0u8; 4]);
    assert_eq!(
        call(m, D3D, "CreateDevice", &[d3d, 0, 1, 0, 0x40, pp, out]),
        0
    );
    let dev = m.mem().read_u32(out).unwrap();
    assert_ne!(dev, 0);
    (d3d, dev)
}
