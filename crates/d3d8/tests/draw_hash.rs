//! The per-frame draw-command hash (`RS3_DRAW_HASH`): it hashes our own output, the ordered
//! draws of a frame.

use d3d8::drawhash::DrawHasher;
use d3d8::state::{default_render_states, default_stage_states};
use d3d8::{DrawCall, StateKey};

fn call(prim: u32, vertex: f32, texture: Option<u32>) -> DrawCall {
    let vertices: Vec<u8> = [0.0f32, 1.0, vertex].iter().flat_map(|f| f.to_le_bytes()).collect();
    DrawCall {
        state: StateKey::from_state(&default_render_states(), &default_stage_states(), 0x2, 0),
        prim,
        fvf: 0x2,
        stride: 12,
        vertices,
        indices: None,
        cached: None,
        textures: [texture, None, None, None, None, None, None, None],
        transforms: Default::default(),
        lighting: Default::default(),
        viewport: Default::default(),
        tfactor: 0,
        alpha_ref: 0,
    }
}

fn frame(draws: &[DrawCall]) -> u64 {
    let mut h = DrawHasher::new();
    for d in draws {
        h.draw(d);
    }
    h.frame_end(1)
}

#[test]
fn draw_hash_changes_with_vertex_data_and_order() {
    let (a, b) = (call(4, 1.0, Some(3)), call(5, 2.0, None));
    let base = frame(&[a.clone(), b.clone()]);
    assert_eq!(base, frame(&[a.clone(), b.clone()]), "identical frames hash the same");
    assert_ne!(base, frame(&[b.clone(), a.clone()]), "another order");
    let mut a2 = a.clone();
    a2.vertices[8] ^= 1;
    assert_ne!(base, frame(&[a2, b.clone()]), "one vertex byte changed");
    let mut a3 = a.clone();
    a3.textures[0] = Some(4);
    assert_ne!(base, frame(&[a3, b.clone()]), "another bound texture");
    assert_ne!(base, frame(std::slice::from_ref(&a)), "one draw fewer");
    // The hash starts afresh every frame.
    let mut h = DrawHasher::new();
    h.draw(&a);
    h.frame_end(1);
    h.draw(&a);
    h.draw(&b);
    assert_eq!(h.frame_end(2), base);
}
