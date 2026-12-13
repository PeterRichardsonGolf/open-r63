//! Vertex shader declarations (fixed function): streams repacked into an FVF layout.

mod common;

use common::{DEV, call, device, env};
use win_api::testing::scratch;

const VB: &str = "com:IDirect3DVertexBuffer8";

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// A vertex buffer holding `bytes`.
fn vb(e: &mut common::Env, dev: u32, bytes: &[u8]) -> u32 {
    let out = scratch(&mut e.m, &[0u8; 4]);
    let len = bytes.len() as u32;
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "CreateVertexBuffer",
            &[dev, len, 0, 0, 0, out]
        ),
        0
    );
    let vb = e.m.mem().read_u32(out).unwrap();
    let p = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, VB, "Lock", &[vb, 0, len, p, 0]), 0);
    let ptr = e.m.mem().read_u32(p).unwrap();
    e.m.mem_mut().write_bytes(ptr, bytes).unwrap();
    call(&mut e.m, VB, "Unlock", &[vb]);
    vb
}

#[test]
fn two_stream_declaration_draws_as_interleaved_fvf() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    // Stream 0: position FLOAT3 (reg 0) + diffuse D3DCOLOR (reg 5); stream 1: tex0 FLOAT2 (reg 7).
    let decl = words(&[
        0x2000_0000,             // STREAM(0)
        0x4000_0000 | (2 << 16), // REG(0, FLOAT3)
        0x4000_0005 | (4 << 16), // REG(5, D3DCOLOR)
        0x2000_0001,             // STREAM(1)
        0x4000_0007 | (1 << 16), // REG(7, FLOAT2)
        0xFFFF_FFFF,             // END
    ]);
    let decl = scratch(&mut e.m, &decl);
    let h = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(
        call(&mut e.m, DEV, "CreateVertexShader", &[dev, decl, 0, h, 0]),
        0
    );
    let shader = e.m.mem().read_u32(h).unwrap();
    assert!(shader > 0xF000_0000, "not mistaken for an FVF: {shader:#x}");

    let mut s0 = Vec::new();
    let mut s1 = Vec::new();
    for i in 0..3u32 {
        s0.extend(floats(&[i as f32, 1.0, 2.0]));
        s0.extend((0xFF00_0000 | i).to_le_bytes());
        s1.extend(floats(&[0.5 * i as f32, 0.25]));
    }
    let (b0, b1) = (vb(&mut e, dev, &s0), vb(&mut e, dev, &s1));
    call(&mut e.m, DEV, "SetStreamSource", &[dev, 0, b0, 16]);
    call(&mut e.m, DEV, "SetStreamSource", &[dev, 1, b1, 8]);
    assert_eq!(call(&mut e.m, DEV, "SetVertexShader", &[dev, shader]), 0);
    assert_eq!(call(&mut e.m, DEV, "DrawPrimitive", &[dev, 4, 0, 1]), 0);

    let log = e.log.borrow();
    let d = log.draws.back().expect("a draw");
    assert_eq!(d.fvf, 0x002 | 0x040 | 0x100, "XYZ | DIFFUSE | TEX1");
    assert_eq!(d.stride, 24);
    let mut want = Vec::new();
    for i in 0..3u32 {
        want.extend(floats(&[i as f32, 1.0, 2.0]));
        want.extend((0xFF00_0000 | i).to_le_bytes());
        want.extend(floats(&[0.5 * i as f32, 0.25]));
    }
    assert_eq!(d.vertices, want);
}

#[test]
fn skips_and_short_texcoords_convert() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    // Stream 0: position FLOAT3, 1 dword skipped, tex0 SHORT2.
    let decl = words(&[
        0x2000_0000,
        0x4000_0000 | (2 << 16),
        0x5000_0000 | (1 << 16), // SKIP(1)
        0x4000_0007 | (6 << 16), // REG(7, SHORT2)
        0xFFFF_FFFF,
    ]);
    let decl = scratch(&mut e.m, &decl);
    let h = scratch(&mut e.m, &[0u8; 4]);
    call(&mut e.m, DEV, "CreateVertexShader", &[dev, decl, 0, h, 0]);
    let shader = e.m.mem().read_u32(h).unwrap();
    call(&mut e.m, DEV, "SetVertexShader", &[dev, shader]);
    let mut v = Vec::new();
    for _ in 0..3 {
        v.extend(floats(&[1.0, 2.0, 3.0]));
        v.extend(0xDEAD_BEEFu32.to_le_bytes());
        v.extend(7i16.to_le_bytes());
        v.extend((-3i16).to_le_bytes());
    }
    let v = scratch(&mut e.m, &v);
    assert_eq!(
        call(&mut e.m, DEV, "DrawPrimitiveUP", &[dev, 4, 1, v, 20]),
        0
    );
    let log = e.log.borrow();
    let d = log.draws.back().unwrap();
    assert_eq!((d.fvf, d.stride), (0x002 | 0x100, 20));
    assert_eq!(&d.vertices[..20], &floats(&[1.0, 2.0, 3.0, 7.0, -3.0])[..]);
}

#[test]
fn programmable_vertex_shaders_are_a_named_error() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let decl = scratch(
        &mut e.m,
        &words(&[0x2000_0000, 0x4000_0000 | (2 << 16), 0xFFFF_FFFF]),
    );
    let func = scratch(&mut e.m, &words(&[0xFFFE_0101, 0x0000_FFFF])); // vs.1.1, end
    let h = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(
        call(
            &mut e.m,
            DEV,
            "CreateVertexShader",
            &[dev, decl, func, h, 0]
        ),
        0
    );
    let shader = e.m.mem().read_u32(h).unwrap();
    let err = win_api::testing::stdcall(&mut e.m, DEV, "SetVertexShader", &[dev, shader])
        .unwrap_err()
        .to_string();
    assert!(err.contains("vertex shader"), "{err}");
    assert_eq!(call(&mut e.m, DEV, "DeleteVertexShader", &[dev, shader]), 0);
}
