//! The last finished frame's draw list, for F12 marks: every draw with the render and
//! texture-stage state it ran under, the vertex and index ranges, the viewport and the clears
//! between them. One mark near a rendering artefact is then enough to name the draw.
//!
//! Recording runs on every draw of every frame, so it is a plain copy: each draw's numbers and
//! state key go into buffers reused from frame to frame (the clear rectangles, texture matrices
//! and vertex samples into side buffers the record points into), and nothing is allocated once
//! they have grown. The JSON is built only when a mark asks for the list. `RS3_DRAWLIST=0`
//! turns it off.

use std::ops::Range;

use crate::renderer::{Cached, DrawCall, Viewport};
use crate::state::{StateKey, RS_KEY, TSS_KEY, default_render_states, default_stage_states};

/// Where texture-stage state `state` sits in a [`StateKey`]'s stage row.
const fn tss_slot(state: u32) -> usize {
    let mut i = 0;
    while i < TSS_KEY.len() {
        if TSS_KEY[i] == state {
            return i;
        }
        i += 1;
    }
    panic!("not a keyed texture-stage state")
}

/// `D3DTSS_TEXCOORDINDEX` and `D3DTSS_TEXTURETRANSFORMFLAGS` in the key.
const TCI: usize = tss_slot(11);
const TTF: usize = tss_slot(24);

/// One entry of the list, in call order.
#[derive(Debug, Clone)]
pub(crate) enum Rec {
    /// The frame's draw `n` ([`Frame::draws`]).
    Draw(u32),
    /// `rects` index [`Frame::rects`].
    Clear { flags: u32, color: u32, z: f32, stencil: u32, rects: Range<u32>, viewport: Viewport },
    Viewport(Viewport),
    /// A draw to a render target the renderer does not draw to (not the back buffer, not a
    /// texture level): counted and listed, not rendered.
    Offscreen { method: &'static str, prim: u32, count: u32, target: u32 },
}

#[derive(Debug, Clone)]
pub(crate) struct DrawRec {
    pub method: &'static str,
    pub offscreen: bool,
    pub prim: u32,
    pub count: u32,
    pub fvf: u32,
    pub stride: u32,
    pub vertex_bytes: usize,
    pub index_count: Option<usize>,
    pub cached: Option<Cached>,
    pub state: StateKey,
    pub textures: [Option<u32>; 8],
    pub viewport: Viewport,
    pub tfactor: u32,
    pub alpha_ref: u32,
    pub projection: [f32; 16],
    /// The texture matrices of the stages that use one (`D3DTSS_TEXTURETRANSFORMFLAGS` count
    /// not 0), as a range of [`Frame::matrices`].
    pub texture_matrices: Range<u32>,
    /// The first three vertices' bytes of an uncached draw with a projected or generated
    /// texture coordinate, as a range of [`Frame::bytes`] (hex in the list).
    pub sample_vertices: Option<Range<u32>>,
}

/// One frame's entries. Cleared, not freed, when a new frame starts in it.
#[derive(Debug, Default)]
pub(crate) struct Frame {
    recs: Vec<Rec>,
    draws: Vec<DrawRec>,
    rects: Vec<[u32; 4]>,
    /// (stage, matrix).
    matrices: Vec<(usize, [f32; 16])>,
    bytes: Vec<u8>,
}

impl Frame {
    fn clear(&mut self) {
        self.recs.clear();
        self.draws.clear();
        self.rects.clear();
        self.matrices.clear();
        self.bytes.clear();
    }
}

/// `v.len()` as a `u32` range end (a frame holds far fewer than 2^32 entries).
fn end<T>(v: &[T]) -> u32 {
    u32::try_from(v.len()).unwrap_or(u32::MAX)
}

#[derive(Debug, Default)]
pub(crate) struct DrawLog {
    pub off: bool,
    cur: Frame,
    last: Frame,
    /// The `Present` count the list in `last` ended at.
    last_frame: u64,
}

impl DrawLog {
    pub(crate) fn new() -> Self {
        Self { off: std::env::var("RS3_DRAWLIST").as_deref() == Ok("0"), ..Self::default() }
    }

    pub(crate) fn clear(
        &mut self,
        flags: u32,
        color: u32,
        z: f32,
        stencil: u32,
        rects: impl IntoIterator<Item = [u32; 4]>,
        viewport: Viewport,
    ) {
        if self.off {
            return;
        }
        let f = &mut self.cur;
        let start = end(&f.rects);
        f.rects.extend(rects);
        let rects = start..end(&f.rects);
        f.recs.push(Rec::Clear { flags, color, z, stencil, rects, viewport });
    }

    pub(crate) fn offscreen(&mut self, method: &'static str, prim: u32, count: u32, target: u32) {
        if !self.off {
            self.cur.recs.push(Rec::Offscreen { method, prim, count, target });
        }
    }

    pub(crate) fn viewport(&mut self, vp: Viewport) {
        if !self.off {
            self.cur.recs.push(Rec::Viewport(vp));
        }
    }

    pub(crate) fn draw(&mut self, method: &'static str, offscreen: bool, count: u32, call: &DrawCall) {
        if self.off {
            return;
        }
        let f = &mut self.cur;
        let tss = &call.state.tss;
        let projected_or_generated = tss.iter().any(|st| st[TCI] >> 16 != 0 || st[TTF] & 0x100 != 0);
        let sample_vertices = (projected_or_generated && call.cached.is_none() && call.stride != 0).then(|| {
            let n = (call.vertices.len()).min(3 * call.stride as usize);
            let start = end(&f.bytes);
            f.bytes.extend_from_slice(&call.vertices[..n]);
            start..end(&f.bytes)
        });
        let start = end(&f.matrices);
        f.matrices.extend(
            tss.iter()
                .enumerate()
                .filter(|(_, st)| st[TTF] & 0xFF != 0)
                .map(|(s, _)| (s, call.transforms.texture[s])),
        );
        let texture_matrices = start..end(&f.matrices);
        f.recs.push(Rec::Draw(end(&f.draws)));
        f.draws.push(DrawRec {
            method,
            offscreen,
            prim: call.prim,
            count,
            fvf: call.fvf,
            stride: call.stride,
            vertex_bytes: call.vertices.len(),
            index_count: call.indices.as_ref().map(Vec::len),
            cached: call.cached.clone(),
            state: call.state.clone(),
            textures: call.textures,
            viewport: call.viewport,
            tfactor: call.tfactor,
            alpha_ref: call.alpha_ref,
            projection: call.transforms.projection,
            texture_matrices,
            sample_vertices,
        });
    }

    /// The frame ended (`Present`): what was recorded becomes the last list.
    pub(crate) fn present(&mut self, frame: u64) {
        if self.off {
            return;
        }
        std::mem::swap(&mut self.cur, &mut self.last);
        self.cur.clear();
        self.last_frame = frame;
    }

    /// The last finished frame as JSON lines: a header, then one line per entry.
    pub(crate) fn to_jsonl(&self) -> String {
        let f = &self.last;
        let mut out = String::new();
        let header = serde_json::json!({
            "kind": "frame", "present": self.last_frame, "entries": f.recs.len(),
            "draws": f.draws.len(),
            "off": self.off,
        });
        out.push_str(&header.to_string());
        out.push('\n');
        for (i, r) in f.recs.iter().enumerate() {
            let v = match r {
                Rec::Draw(n) => draw_json(i, *n as usize, f),
                Rec::Clear { flags, color, z, stencil, rects, viewport } => serde_json::json!({
                    "kind": "clear", "i": i, "flags": flags, "color": format!("{color:#010x}"),
                    "z": z, "stencil": stencil, "rects": &f.rects[rects.start as usize..rects.end as usize],
                    "viewport": vp_json(viewport),
                }),
                Rec::Viewport(v) => serde_json::json!({"kind": "viewport", "i": i, "viewport": vp_json(v)}),
                Rec::Offscreen { method, prim, count, target } => serde_json::json!({
                    "kind": "offscreen_draw", "i": i, "method": method, "prim": prim, "count": count,
                    "target": target, "note": "drawn to a render target the renderer does not draw to",
                }),
            };
            out.push_str(&v.to_string());
            out.push('\n');
        }
        out
    }
}

/// `bytes` as lowercase hex, two digits a byte, in one allocation.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(2 * bytes.len());
    for &b in bytes {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 15)]));
    }
    s
}

fn vp_json(v: &Viewport) -> serde_json::Value {
    serde_json::json!({"x": v.x, "y": v.y, "w": v.w, "h": v.h, "min_z": v.min_z, "max_z": v.max_z})
}

fn rs_name(s: u32) -> String {
    match s {
        7 => "ZENABLE", 8 => "FILLMODE", 9 => "SHADEMODE", 14 => "ZWRITEENABLE", 15 => "ALPHATESTENABLE",
        19 => "SRCBLEND", 20 => "DESTBLEND", 22 => "CULLMODE", 23 => "ZFUNC", 25 => "ALPHAFUNC",
        27 => "ALPHABLENDENABLE", 28 => "FOGENABLE", 29 => "SPECULARENABLE", 35 => "FOGTABLEMODE",
        137 => "LIGHTING", 141 => "COLORVERTEX", 142 => "LOCALVIEWER", 146 => "SPECULARMATERIALSOURCE",
        147 => "AMBIENTMATERIALSOURCE", 148 => "EMISSIVEMATERIALSOURCE", 140 => "FOGVERTEXMODE",
        145 => "DIFFUSEMATERIALSOURCE", 168 => "COLORWRITEENABLE", 171 => "BLENDOP", 47 => "ZBIAS",
        _ => return format!("RS{s}"),
    }
    .to_owned()
}

fn tss_name(s: u32) -> String {
    match s {
        1 => "COLOROP", 2 => "COLORARG1", 3 => "COLORARG2", 4 => "ALPHAOP", 5 => "ALPHAARG1",
        6 => "ALPHAARG2", 11 => "TEXCOORDINDEX", 13 => "ADDRESSU", 14 => "ADDRESSV", 16 => "MAGFILTER",
        17 => "MINFILTER", 18 => "MIPFILTER", 21 => "MAXANISOTROPY", 24 => "TEXTURETRANSFORMFLAGS",
        26 => "COLORARG0", 27 => "ALPHAARG0", 28 => "RESULTARG",
        _ => return format!("TSS{s}"),
    }
    .to_owned()
}

/// The render states that differ from D3D's defaults, and each active stage's states.
fn draw_json(i: usize, n: usize, f: &Frame) -> serde_json::Value {
    let d = &f.draws[n];
    let defaults = default_render_states();
    let mut rs = serde_json::Map::new();
    for (k, s) in RS_KEY.iter().enumerate() {
        if d.state.rs[k] != defaults[*s as usize] {
            rs.insert(rs_name(*s), d.state.rs[k].into());
        }
    }
    let dstage = default_stage_states();
    let mut stages = Vec::new();
    for s in 0..8usize {
        let active = d.textures[s].is_some() || d.state.stage(s, 1).unwrap_or(1) != 1;
        if !active {
            continue;
        }
        let mut o = serde_json::Map::new();
        o.insert("stage".into(), s.into());
        o.insert("texture".into(), d.textures[s].into());
        for (k, t) in TSS_KEY.iter().enumerate() {
            let v = d.state.tss[s][k];
            if v != dstage[s][*t as usize] || matches!(*t, 1 | 4 | 11 | 24) {
                o.insert(tss_name(*t), v.into());
            }
        }
        stages.push(serde_json::Value::Object(o));
    }
    let mut v = serde_json::json!({
        "kind": "draw", "i": i, "n": n, "method": d.method, "offscreen": d.offscreen,
        "prim": d.prim, "count": d.count, "fvf": format!("{:#x}", d.fvf), "stride": d.stride,
        "vertex_bytes": d.vertex_bytes, "index_count": d.index_count,
        "rs": rs, "stages": stages, "viewport": vp_json(&d.viewport),
        "tfactor": format!("{:#010x}", d.tfactor), "alpha_ref": d.alpha_ref,
        "bound_mask": d.state.bound, "lights": d.state.light_kinds(), "ps": d.state.ps.is_some(),
        "projection": d.projection,
    });
    if d.state.cube != 0 {
        v["cube_mask"] = d.state.cube.into();
    }
    if let Some(c) = &d.cached {
        v["cached"] = serde_json::json!({
            "vertex_buffer": c.vertices, "index_buffer": c.indices, "first_index": c.first_index,
            "index_count": c.index_count, "base_vertex": c.base_vertex, "index32": c.index32,
            "vertex_bytes": [c.vertex_bytes.start, c.vertex_bytes.end],
            "index_bytes": [c.index_bytes.start, c.index_bytes.end],
        });
    }
    let matrices = &f.matrices[d.texture_matrices.start as usize..d.texture_matrices.end as usize];
    if !matrices.is_empty() {
        v["texture_matrices"] = matrices.iter().map(|(s, m)| serde_json::json!({"stage": s, "m": m})).collect();
    }
    if let Some(r) = &d.sample_vertices {
        v["sample_vertices_hex"] = hex(&f.bytes[r.start as usize..r.end as usize]).into();
    }
    v
}

#[cfg(test)]
mod tests {

    /// The vertex sample is hex, two lowercase digits a byte. Encoded into one string: a
    /// `format!` per byte was 1.7% of the game thread (our Safe House profile, 2026-11-30).
    #[test]
    fn vertex_bytes_are_two_lowercase_hex_digits_each() {
        assert_eq!(super::hex(&[0x0a, 0xff, 0x00, 0x7c]), "0aff007c");
        assert_eq!(super::hex(&[]), "");
    }

    use super::*;
    use crate::renderer::{Lighting, Transforms};

    fn call() -> DrawCall {
        let rs = default_render_states();
        let mut tss = default_stage_states();
        // Stage 1: a projected texture, generated in camera space, a 3-row matrix.
        tss[1][1] = 4;
        tss[1][11] = 0x0002_0001;
        tss[1][24] = 0x100 | 3;
        tss[1][13] = 3;
        let mut transforms = Transforms::default();
        transforms.texture[1][12] = 0.5;
        DrawCall {
            state: StateKey::from_state(&rs, &tss, 0x112, 0b11),
            prim: 4,
            fvf: 0x112,
            stride: 24,
            vertices: vec![0xAB; 24 * 4],
            indices: Some(vec![0, 1, 2]),
            cached: None,
            textures: [Some(7), Some(9), None, None, None, None, None, None],
            transforms,
            lighting: Lighting::default(),
            viewport: Viewport { x: 0, y: 0, w: 1920, h: 1080, min_z: 0.0, max_z: 1.0 },
            tfactor: 0xFF00_00FF,
            alpha_ref: 0x80,
        }
    }

    #[test]
    fn the_last_finished_frame_lists_its_draws_with_the_projected_stage_state() {
        let mut log = DrawLog::default();
        let vp = call().viewport;
        log.viewport(vp);
        log.clear(7, 0, 1.0, 0, [[0, 0, 10, 10]], vp);
        log.draw("DrawIndexedPrimitive", false, 1, &call());
        assert!(!log.to_jsonl().contains("\"draw\""), "nothing is listed before the frame ends");
        log.present(42);
        log.draw("DrawPrimitive", false, 1, &call());
        let text = log.to_jsonl();
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0]["present"], 42);
        assert_eq!(lines[0]["draws"], 1, "the next frame's draw is not in it");
        assert_eq!(lines[1]["kind"], "viewport");
        assert_eq!(lines[2]["kind"], "clear");
        assert_eq!(lines[2]["rects"][0][2], 10);
        let d = &lines[3];
        assert_eq!(d["kind"], "draw");
        assert_eq!(d["method"], "DrawIndexedPrimitive");
        let s1 = d["stages"].as_array().unwrap().iter().find(|s| s["stage"] == 1).expect("stage 1");
        assert_eq!(s1["TEXTURETRANSFORMFLAGS"], 0x103);
        assert_eq!(s1["TEXCOORDINDEX"], 0x0002_0001);
        assert_eq!(s1["ADDRESSU"], 3);
        assert_eq!(d["texture_matrices"][0]["stage"], 1);
        assert_eq!(d["texture_matrices"][0]["m"][12], 0.5);
        assert!(d["sample_vertices_hex"].as_str().unwrap().starts_with("abab"));
        assert_eq!(d["rs"], serde_json::json!({}), "defaults are left out");
    }

    /// One frame with every kind of entry: a viewport, a clear with two rectangles, a projected
    /// uncached draw (vertex sample, texture matrix), a cached draw with lights, a pixel shader
    /// and changed render states, a draw to an offscreen target and a `FillRect`.
    fn record_frame(log: &mut DrawLog, calls: &[DrawCall]) {
        let vp = calls[0].viewport;
        log.viewport(vp);
        log.clear(7, 0x0012_3456, 1.0, 0, [[0, 0, 10, 10], [5, 6, 7, 8]], vp);
        log.draw("DrawIndexedPrimitive", false, 1, &calls[0]);
        log.draw("DrawIndexedPrimitive", false, 40, &calls[1]);
        log.offscreen("DrawPrimitive", 5, 2, 77);
        log.viewport(Viewport { x: 8, y: 9, w: 100, h: 50, min_z: 0.25, max_z: 0.75 });
        log.draw("FillRect", false, 2, &calls[2]);
    }

    /// The draws [`record_frame`] records.
    fn frame_calls() -> Vec<DrawCall> {
        let mut cached = call();
        let mut rs = default_render_states();
        rs[27] = 1;
        rs[19] = 5;
        rs[22] = 1;
        let tss = default_stage_states();
        cached.state = StateKey::from_state(&rs, &tss, 0x152, 0b1)
            .with_lights([3, 1])
            .with_ps(Some(std::sync::Arc::from(&[0xFFFF_0101u32, 0x0000_FFFF][..])));
        cached.vertices = Vec::new();
        cached.indices = None;
        cached.cached = Some(Cached {
            vertices: 3,
            indices: 4,
            first_index: 30,
            index_count: 120,
            base_vertex: -2,
            index32: false,
            vertex_bytes: 640..1280,
            index_bytes: 60..300,
        });
        cached.transforms.projection[0] = 1.5;
        let mut plain = call();
        plain.state = StateKey::from_state(&default_render_states(), &default_stage_states(), 0x44, 0);
        plain.textures = [None; 8];
        plain.indices = None;
        vec![call(), cached, plain]
    }

    /// The JSON lines of a frame are exactly what they were when the list was first written
    /// (`crates/d3d8/tests/data/drawlist_frame.jsonl`): a cheaper recording keeps the format.
    #[test]
    fn the_draw_list_format_is_unchanged() {
        let calls = frame_calls();
        let mut log = DrawLog::default();
        record_frame(&mut log, &calls);
        log.present(9);
        let want = include_str!("../tests/data/drawlist_frame.jsonl");
        assert_eq!(log.to_jsonl(), want);
    }

    /// Recording a frame allocates nothing once the buffers have grown: a draw is a copy into
    /// memory reused from frame to frame, and the JSON is built only when a mark asks for it.
    #[test]
    fn drawlog_records_without_per_draw_allocation() {
        let calls = frame_calls();
        let mut log = DrawLog::default();
        for f in 0..3 {
            record_frame(&mut log, &calls);
            log.present(f);
        }
        let before = crate::alloc_count::allocations();
        for f in 3..6 {
            record_frame(&mut log, &calls);
            log.present(f);
        }
        let n = crate::alloc_count::allocations() - before;
        assert_eq!(n, 0, "allocations over three recorded frames");
        assert!(log.to_jsonl().lines().count() == 8, "the frame is still listed");
    }

    /// Cost of recording a synthetic 2,000-draw frame (the three draws of [`frame_calls`] in
    /// turn, a clear and a viewport every 100 draws) and ending it. Indicative only:
    ///
    ///     cargo test --release -p d3d8 --lib drawlog_cost_bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn drawlog_cost_bench() {
        let calls = frame_calls();
        let mut log = DrawLog::default();
        let frame = |log: &mut DrawLog| {
            for i in 0..2000usize {
                if i % 100 == 0 {
                    log.viewport(calls[0].viewport);
                    log.clear(7, 0, 1.0, 0, [[0, 0, 10, 10]], calls[0].viewport);
                }
                log.draw("DrawIndexedPrimitive", false, 1, &calls[i % 3]);
            }
        };
        for f in 0..20 {
            frame(&mut log);
            log.present(f);
        }
        let frames = 500u64;
        let t = std::time::Instant::now();
        for f in 0..frames {
            frame(&mut log);
            log.present(f);
        }
        let per_frame = t.elapsed().as_secs_f64() / frames as f64;
        eprintln!(
            "drawlog: {:.1} us a 2000-draw frame, {:.0} ns a draw",
            per_frame * 1e6,
            per_frame * 1e9 / 2000.0
        );
    }

    #[test]
    fn off_records_nothing() {
        let mut log = DrawLog { off: true, ..DrawLog::default() };
        log.draw("DrawPrimitive", false, 1, &call());
        log.present(1);
        assert_eq!(log.to_jsonl().lines().count(), 1);
    }
}
