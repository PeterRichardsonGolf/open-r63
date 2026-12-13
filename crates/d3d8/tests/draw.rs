//! Indexed draws: only the vertices a draw uses are copied out of guest memory.

mod common;

use common::{DEV, call, device, env};
use win_api::testing::scratch;

fn buffer(e: &mut common::Env, dev: u32, create: &str, iface: &str, fmt: u32, bytes: &[u8]) -> u32 {
    let out = scratch(&mut e.m, &[0u8; 4]);
    let len = bytes.len() as u32;
    assert_eq!(call(&mut e.m, DEV, create, &[dev, len, 0, fmt, 0, out]), 0);
    let b = e.m.mem().read_u32(out).unwrap();
    let p = scratch(&mut e.m, &[0u8; 4]);
    assert_eq!(call(&mut e.m, iface, "Lock", &[b, 0, len, p, 0]), 0);
    let ptr = e.m.mem().read_u32(p).unwrap();
    e.m.mem_mut().write_bytes(ptr, bytes).unwrap();
    call(&mut e.m, iface, "Unlock", &[b]);
    b
}

#[test]
fn an_indexed_draw_copies_only_its_vertex_range() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    // 1000 vertices of 16 bytes (XYZ + DIFFUSE): vertex i holds x = i.
    let mut v = Vec::new();
    for i in 0..1000u32 {
        for f in [i as f32, 0.0, 0.0] {
            v.extend(f.to_le_bytes());
        }
        v.extend((0xFF00_0000 | i).to_le_bytes());
    }
    let fvf = 0x002 | 0x040;
    let vb = buffer(&mut e, dev, "CreateVertexBuffer", "com:IDirect3DVertexBuffer8", fvf, &v);
    // One triangle using vertices 900, 901, 902 (relative to base 10: 890..892).
    let idx: Vec<u8> = [890u16, 891, 892].iter().flat_map(|i| i.to_le_bytes()).collect();
    let ib = buffer(&mut e, dev, "CreateIndexBuffer", "com:IDirect3DIndexBuffer8", 101, &idx);
    call(&mut e.m, DEV, "SetVertexShader", &[dev, fvf]);
    call(&mut e.m, DEV, "SetStreamSource", &[dev, 0, vb, 16]);
    call(&mut e.m, DEV, "SetIndices", &[dev, ib, 10]);
    // TRIANGLELIST, MinIndex 890, NumVertices 3, StartIndex 0, 1 primitive.
    assert_eq!(
        call(&mut e.m, DEV, "DrawIndexedPrimitive", &[dev, 4, 890, 3, 0, 1]),
        0
    );
    let log = e.log.borrow();
    let d = log.draws.back().expect("a draw");
    assert_eq!(d.vertices.len(), 3 * 16, "only the 3 vertices used, not base..min+num");
    let x0 = f32::from_le_bytes(d.vertices[0..4].try_into().unwrap());
    assert_eq!(x0, 900.0, "the first copied vertex is base + MinIndex");
    assert_eq!(d.indices.as_deref(), Some(&[0u16, 1, 2][..]), "indices rebased to the copy");
}

/// A game that declares fewer vertices than its indices reach (`NumVertices` too small): a
/// driver reads the buffer at every index, so the copy has to cover them, or the triangle's third
/// vertex reads zeros (a streak from the mesh to the origin).
#[test]
fn an_index_past_the_declared_vertex_range_still_reads_its_vertex() {
    let mut e = env(None);
    let (_, dev) = device(&mut e.m);
    let mut v = Vec::new();
    for i in 0..100u32 {
        for f in [i as f32, 0.0, 0.0] {
            v.extend(f.to_le_bytes());
        }
        v.extend((0xFF00_0000 | i).to_le_bytes());
    }
    let fvf = 0x002 | 0x040;
    let vb = buffer(&mut e, dev, "CreateVertexBuffer", "com:IDirect3DVertexBuffer8", fvf, &v);
    // Vertices 20, 21 and 25 (the declared range holds only 20..22).
    let idx: Vec<u8> = [20u16, 21, 25].iter().flat_map(|i| i.to_le_bytes()).collect();
    let ib = buffer(&mut e, dev, "CreateIndexBuffer", "com:IDirect3DIndexBuffer8", 101, &idx);
    call(&mut e.m, DEV, "SetVertexShader", &[dev, fvf]);
    call(&mut e.m, DEV, "SetStreamSource", &[dev, 0, vb, 16]);
    call(&mut e.m, DEV, "SetIndices", &[dev, ib, 0]);
    assert_eq!(call(&mut e.m, DEV, "DrawIndexedPrimitive", &[dev, 4, 20, 2, 0, 1]), 0);
    let log = e.log.borrow();
    let d = log.draws.back().expect("a draw");
    let at = |i: u16| {
        let o = d.indices.as_ref().unwrap()[i as usize] as usize * 16;
        f32::from_le_bytes(d.vertices[o..o + 4].try_into().unwrap())
    };
    assert_eq!((at(0), at(1), at(2)), (20.0, 21.0, 25.0), "each index reads its own vertex");
    assert!(d3d8::index_range_fixes() >= 1);
}
