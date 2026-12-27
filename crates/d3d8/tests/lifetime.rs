//! Resources are freed on their last Release; borrowed surfaces never free what they view.

mod common;

use common::{DEV, TEX, call, device, env};
use win_api::testing::scratch;

const SURF: &str = "com:IDirect3DSurface8";
const VB: &str = "com:IDirect3DVertexBuffer8";

fn out(m: &mut x86_jit::Machine) -> u32 {
    scratch(m, &[0u8; 4])
}

#[test]
fn released_textures_and_buffers_are_destroyed() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let base = d3d8::resource_count(&e.m);
    let p = out(&mut e.m);
    for _ in 0..50 {
        assert_eq!(
            call(
                &mut e.m,
                DEV,
                "CreateTexture",
                &[dev, 64, 64, 1, 0, 21, 1, p]
            ),
            0
        );
        let tex = e.m.mem().read_u32(p).unwrap();
        assert_eq!(
            call(
                &mut e.m,
                DEV,
                "CreateVertexBuffer",
                &[dev, 4096, 0, 0x142, 0, p]
            ),
            0
        );
        let vb = e.m.mem().read_u32(p).unwrap();
        assert_eq!(call(&mut e.m, TEX, "Release", &[tex]), 0);
        assert_eq!(call(&mut e.m, VB, "Release", &[vb]), 0);
    }
    assert_eq!(d3d8::resource_count(&e.m), base, "nothing left behind");
    assert_eq!(e.log.borrow().destroyed.len(), 50);
}

#[test]
fn borrowed_surfaces_do_not_free_what_they_view() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    call(&mut e.m, DEV, "CreateTexture", &[dev, 4, 4, 1, 0, 21, 1, p]);
    let tex = e.m.mem().read_u32(p).unwrap();
    let base = d3d8::resource_count(&e.m);
    for _ in 0..10 {
        call(&mut e.m, TEX, "GetSurfaceLevel", &[tex, 0, p]);
        let s = e.m.mem().read_u32(p).unwrap();
        assert_eq!(call(&mut e.m, SURF, "Release", &[s]), 0);
        call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]);
        let b = e.m.mem().read_u32(p).unwrap();
        assert_eq!(call(&mut e.m, SURF, "Release", &[b]), 0);
    }
    assert!(
        d3d8::resource_count(&e.m) <= base + 1,
        "level surface cached, back buffer shared"
    );
    assert!(
        e.log.borrow().destroyed.is_empty(),
        "the texture is still alive"
    );
    // The back buffer still describes itself.
    call(&mut e.m, DEV, "GetBackBuffer", &[dev, 0, 0, p]);
    let b = e.m.mem().read_u32(p).unwrap();
    let d = scratch(&mut e.m, &[0u8; 32]);
    assert_eq!(call(&mut e.m, SURF, "GetDesc", &[b, d]), 0);
    assert_eq!(e.m.mem().read_u32(d + 24).unwrap(), 640);
}

#[test]
fn bound_resources_outlive_their_last_release() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    // A 3-vertex XYZRHW|DIFFUSE buffer, bound to stream 0, then released by the game.
    call(
        &mut e.m,
        DEV,
        "CreateVertexBuffer",
        &[dev, 60, 0, 0x44, 0, p],
    );
    let vb = e.m.mem().read_u32(p).unwrap();
    call(&mut e.m, DEV, "SetStreamSource", &[dev, 0, vb, 20]);
    call(&mut e.m, DEV, "SetVertexShader", &[dev, 0x44]);
    call(&mut e.m, DEV, "CreateTexture", &[dev, 4, 4, 1, 0, 21, 1, p]);
    let tex = e.m.mem().read_u32(p).unwrap();
    call(&mut e.m, DEV, "SetTexture", &[dev, 0, tex]);
    assert_eq!(call(&mut e.m, VB, "Release", &[vb]), 0);
    assert_eq!(call(&mut e.m, TEX, "Release", &[tex]), 0);
    assert_eq!(
        call(&mut e.m, DEV, "DrawPrimitive", &[dev, 4, 0, 1]),
        0,
        "the device still holds them"
    );
    assert!(
        e.log.borrow().destroyed.is_empty(),
        "texture alive while bound"
    );
    // Unbinding lets them go.
    call(&mut e.m, DEV, "SetStreamSource", &[dev, 0, 0, 0]);
    call(&mut e.m, DEV, "SetTexture", &[dev, 0, 0]);
    assert_eq!(
        e.log.borrow().destroyed.len(),
        1,
        "texture destroyed once unbound"
    );
}

#[test]
fn cube_textures_lock_describe_and_release() {
    const CUBE: &str = "com:IDirect3DCubeTexture8";
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let base = d3d8::resource_count(&e.m);
    let p = out(&mut e.m);
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "CreateCubeTexture",
            &[dev, 16, 0, 0, 21, 1, p]
        ),
        0
    );
    let cube = e.m.mem().read_u32(p).unwrap();
    assert_eq!(
        call(&mut e.m, CUBE, "GetLevelCount", &[cube]),
        5,
        "16, 8, 4, 2, 1"
    );
    let d = scratch(&mut e.m, &[0u8; 32]);
    assert_eq!(call(&mut e.m, CUBE, "GetLevelDesc", &[cube, 1, d]), 0);
    assert_eq!(
        (
            e.m.mem().read_u32(d + 24).unwrap(),
            e.m.mem().read_u32(d + 28).unwrap()
        ),
        (8, 8)
    );
    // Face 2 (+Y), level 0: a 16x16 A8R8G8B8 lock.
    let lr = scratch(&mut e.m, &[0u8; 8]);
    assert_eq!(call(&mut e.m, CUBE, "LockRect", &[cube, 2, 0, lr, 0, 0]), 0);
    assert_eq!(e.m.mem().read_u32(lr).unwrap(), 64, "pitch");
    let bits = e.m.mem().read_u32(lr + 4).unwrap();
    e.m.mem_mut().write_bytes(bits, &[0xAB; 64 * 16]).unwrap();
    assert_eq!(call(&mut e.m, CUBE, "UnlockRect", &[cube, 2, 0]), 0);
    {
        let log = e.log.borrow();
        let id = log.cubes[0].0;
        let up = log.uploads.back().expect("unlocking uploads the face");
        assert_eq!((up.id, up.level), (id, d3d8::renderer::face_level(2, 0)));
        assert_eq!(up.bytes, [0xAB; 64 * 16]);
    }
    // Bound on stage 1, it is a cube stage of the draw.
    assert_eq!(call(&mut e.m, DEV, "SetTexture", &[dev, 1, cube]), 0);
    let tri = scratch(&mut e.m, &[0u8; 3 * 16]);
    call(&mut e.m, DEV, "SetVertexShader", &[dev, 0x004]);
    assert_eq!(call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, tri, 16]), 0);
    let state = e.log.borrow().draws.back().unwrap().state.clone();
    assert_eq!((state.bound, state.cube), (0b10, 0b10));
    assert_eq!(call(&mut e.m, DEV, "SetTexture", &[dev, 1, 0]), 0);
    assert_eq!(
        call(&mut e.m, CUBE, "GetCubeMapSurface", &[cube, 2, 0, p]),
        0
    );
    let s = e.m.mem().read_u32(p).unwrap();
    assert_eq!(call(&mut e.m, "com:IDirect3DSurface8", "Release", &[s]), 0);
    assert_eq!(call(&mut e.m, CUBE, "Release", &[cube]), 0);
    assert_eq!(
        d3d8::resource_count(&e.m),
        base,
        "the cube and its face views are gone"
    );
    let log = e.log.borrow();
    assert!(log.destroyed.contains(&log.cubes[0].0), "and the renderer's copy");
}

#[test]
fn get_stream_source_and_indices_hand_back_the_bound_buffers() {
    const IB: &str = "com:IDirect3DIndexBuffer8";
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let p = out(&mut e.m);
    let stride = out(&mut e.m);
    assert_eq!(
        call(&mut e.m, DEV, "GetStreamSource", &[dev, 0, p, stride]),
        0
    );
    assert_eq!(e.m.mem().read_u32(p).unwrap(), 0, "nothing bound");
    call(
        &mut e.m,
        DEV,
        "CreateVertexBuffer",
        &[dev, 4096, 0, 0x142, 0, p],
    );
    let vb = e.m.mem().read_u32(p).unwrap();
    call(
        &mut e.m,
        DEV,
        "CreateIndexBuffer",
        &[dev, 600, 0, 101, 0, p],
    );
    let ib = e.m.mem().read_u32(p).unwrap();
    call(&mut e.m, DEV, "SetStreamSource", &[dev, 0, vb, 24]);
    call(&mut e.m, DEV, "SetIndices", &[dev, ib, 7]);
    assert_eq!(
        call(&mut e.m, DEV, "GetStreamSource", &[dev, 0, p, stride]),
        0
    );
    assert_eq!(e.m.mem().read_u32(p).unwrap(), vb);
    assert_eq!(e.m.mem().read_u32(stride).unwrap(), 24);
    assert_eq!(
        call(&mut e.m, VB, "Release", &[vb]),
        1,
        "GetStreamSource added a reference"
    );
    assert_eq!(call(&mut e.m, DEV, "GetIndices", &[dev, p, stride]), 0);
    assert_eq!(e.m.mem().read_u32(p).unwrap(), ib);
    assert_eq!(e.m.mem().read_u32(stride).unwrap(), 7, "base vertex index");
    assert_eq!(
        call(&mut e.m, IB, "Release", &[ib]),
        1,
        "GetIndices added a reference"
    );
    assert_eq!(
        call(&mut e.m, DEV, "GetStreamSource", &[dev, 16, p, stride]),
        0x8876_086C
    );
    // The game drops its last reference while the buffer is still bound: its object is gone,
    // so it is not handed out again (the device keeps drawing from the orphan).
    assert_eq!(call(&mut e.m, VB, "Release", &[vb]), 0);
    call(&mut e.m, DEV, "GetStreamSource", &[dev, 0, p, stride]);
    assert_eq!(e.m.mem().read_u32(p).unwrap(), 0, "no dangling pointer");
}
