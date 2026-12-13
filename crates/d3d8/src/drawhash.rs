//! A hash of each frame's draw commands (`RS3_DRAW_HASH=<file>`): one line per `Present`,
//! `<present count> <draws> <fnv64 hex>`. It covers our own output, the ordered draws and clears
//! the game issued: primitive type, counts, FVF and stride, bound texture ids, the render and
//! texture-stage state, the pixel shader tokens, transforms, viewport, lighting, and the
//! contents of the vertices and indices a draw reads. Two runs that did the same rendering hash
//! the same, frame by frame, so a speed-up can show it changed nothing the player sees.
//!
//! The render state covered is the `RS_KEY` subset (and `TSS_KEY` per stage) the renderer's pipeline
//! depends on, not every D3D state; vertex-shader constants are not covered.
//!
//! Nothing here is read from game files; FNV-64 is a plain checksum of our draw stream.

use std::io::Write;

use crate::renderer::{DrawCall, Lighting, Transforms, Viewport};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a 64 of `bytes`, continuing from `h`.
pub fn fnv64(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(FNV_PRIME);
    }
    h
}

/// FNV-1a 64 of `bytes`.
pub fn fnv64_of(bytes: &[u8]) -> u64 {
    fnv64(FNV_OFFSET, bytes)
}

fn u32s(h: u64, vs: &[u32]) -> u64 {
    vs.iter().fold(h, |h, v| fnv64(h, &v.to_le_bytes()))
}

fn f32s(h: u64, vs: &[f32]) -> u64 {
    vs.iter().fold(h, |h, v| fnv64(h, &v.to_bits().to_le_bytes()))
}

fn transforms(h: u64, t: &Transforms) -> u64 {
    let h = f32s(f32s(f32s(h, &t.world), &t.view), &t.projection);
    t.texture.iter().fold(h, |h, m| f32s(h, m))
}

fn viewport(h: u64, v: &Viewport) -> u64 {
    f32s(u32s(h, &[v.x, v.y, v.w, v.h]), &[v.min_z, v.max_z])
}

fn lighting(h: u64, l: &Lighting) -> u64 {
    let m = &l.material;
    let mut h = f32s(h, &l.ambient);
    h = f32s(f32s(f32s(f32s(h, &m.diffuse), &m.ambient), &m.specular), &m.emissive);
    h = f32s(h, &[m.power]);
    h = u32s(h, &[l.lights.len() as u32]);
    for x in &l.lights {
        h = u32s(h, &[x.kind]);
        for a in [&x.diffuse[..], &x.specular, &x.ambient, &x.position, &x.direction, &x.attenuation] {
            h = f32s(h, a);
        }
        h = f32s(h, &[x.range, x.falloff, x.theta, x.phi]);
    }
    h
}

/// The running hash of the frame in progress, and the file the finished frames go to.
pub struct DrawHasher {
    on: bool,
    cur: u64,
    draws: u32,
    out: Option<std::io::BufWriter<std::fs::File>>,
    /// The content hash of a cached draw's vertices and indices, set just before the draw.
    geometry: Option<u64>,
    /// `RS3_DRAW_HASH_FRAME=<n>`: write each draw's part hashes of Present `n` to `<file>.detail`.
    detail_frame: Option<u64>,
    detail: Vec<String>,
    detail_path: Option<String>,
}

impl Default for DrawHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl DrawHasher {
    /// A hasher that is on and writes no file (tests).
    pub fn new() -> Self {
        Self { on: true, cur: FNV_OFFSET, draws: 0, out: None, geometry: None, detail_frame: None, detail: Vec::new(), detail_path: None }
    }

    /// From `RS3_DRAW_HASH=<file>`: off when unset or the file cannot be made.
    pub fn from_env() -> Self {
        let mut h = Self::new();
        h.on = false;
        if let Ok(path) = std::env::var("RS3_DRAW_HASH") {
            match std::fs::File::create(&path) {
                Ok(f) => {
                    eprintln!("[draw-hash] per-frame draw hash to {path}");
                    h.on = true;
                    h.out = Some(std::io::BufWriter::new(f));
                    h.detail_frame = std::env::var("RS3_DRAW_HASH_FRAME").ok().and_then(|v| v.trim().parse().ok());
                    h.detail_path = h.detail_frame.map(|_| format!("{path}.detail"));
                }
                Err(e) => eprintln!("[draw-hash] {path}: {e}"),
            }
        }
        h
    }

    pub fn enabled(&self) -> bool {
        self.on
    }

    /// The vertices and indices of the next draw are on the GPU already (a cached draw, whose
    /// call carries no bytes): `hash` stands for their contents.
    pub fn set_geometry(&mut self, hash: u64) {
        if self.on {
            self.geometry = Some(hash);
        }
    }

    pub fn draw(&mut self, c: &DrawCall) {
        if !self.on {
            return;
        }
        let geometry = self.geometry.take();
        let s = &c.state;
        // The parts of a draw, each hashed on its own so a difference can be traced to one
        // (`RS3_DRAW_HASH_FRAME`), then folded into the frame's running hash in order.
        let head = u32s(FNV_OFFSET, &[1, c.prim, c.fvf, c.stride, s.fvf, u32::from(s.bound), s.lights]);
        let mut st = u32s(FNV_OFFSET, &s.rs);
        for t in &s.tss {
            st = u32s(st, t);
        }
        st = match &s.ps {
            Some(ps) => u32s(u32s(st, &[1, ps.len() as u32]), ps),
            None => u32s(st, &[0]),
        };
        let mut tex = FNV_OFFSET;
        for t in &c.textures {
            tex = u32s(tex, &[t.unwrap_or(u32::MAX), u32::from(t.is_some())]);
        }
        let xf = transforms(FNV_OFFSET, &c.transforms);
        let light = lighting(FNV_OFFSET, &c.lighting);
        let vp = u32s(viewport(FNV_OFFSET, &c.viewport), &[c.tfactor, c.alpha_ref]);
        let verts = fnv64(u32s(FNV_OFFSET, &[c.vertices.len() as u32]), &c.vertices);
        let idx = match &c.indices {
            Some(i) => {
                let mut h = u32s(FNV_OFFSET, &[1, i.len() as u32]);
                for v in i {
                    h = fnv64(h, &v.to_le_bytes());
                }
                h
            }
            None => u32s(FNV_OFFSET, &[0]),
        };
        let geo = match &c.cached {
            Some(k) => {
                let h = u32s(FNV_OFFSET, &[1, k.first_index, k.index_count, k.base_vertex as u32, u32::from(k.index32)]);
                fnv64(h, &geometry.unwrap_or(0).to_le_bytes())
            }
            None => u32s(FNV_OFFSET, &[0]),
        };
        let parts = [head, st, tex, xf, light, vp, verts, idx, geo];
        let mut h = self.cur;
        for p in parts {
            h = fnv64(h, &p.to_le_bytes());
        }
        self.cur = h;
        if self.detail_frame.is_some() {
            self.detail.push(format!(
                "draw {} prim {} fvf {:#x} stride {} head {head:016x} state {st:016x} tex {tex:016x} xf {xf:016x} light {light:016x} vp {vp:016x} verts {verts:016x} idx {idx:016x} geo {geo:016x} textures {:?}",
                self.draws, c.prim, c.fvf, c.stride, c.textures
            ));
        }
        self.draws += 1;
    }

    /// A draw to a target the renderer does not draw to.
    pub fn offscreen(&mut self, prim: u32, count: u32, target: u32) {
        if self.on {
            self.cur = u32s(self.cur, &[2, prim, count, target]);
            if self.detail_frame.is_some() {
                self.detail.push(format!("offscreen {} prim {prim} count {count} target {target}", self.draws));
            }
            self.draws += 1;
        }
    }

    pub fn clear(&mut self, flags: u32, color: u32, z: f32, stencil: u32, rects: &[[u32; 4]], vp: &Viewport) {
        if !self.on {
            return;
        }
        let mut h = u32s(self.cur, &[3, flags, color, stencil, rects.len() as u32]);
        for r in rects {
            h = u32s(h, r);
        }
        self.cur = viewport(f32s(h, &[z]), vp);
        if self.detail_frame.is_some() {
            self.detail.push(format!("clear {} flags {flags:#x} color {color:#010x} z {z} stencil {stencil} rects {rects:?}", self.draws));
        }
        self.draws += 1;
    }

    /// The frame ended (`Present` number `frame`): its hash, logged to the file; the next
    /// frame starts afresh.
    pub fn frame_end(&mut self, frame: u64) -> u64 {
        let hash = self.cur;
        if let Some(out) = &mut self.out {
            let _ = writeln!(out, "{frame} {} {hash:016x}", self.draws);
            let _ = out.flush();
        }
        if self.detail_frame == Some(frame)
            && let Some(p) = &self.detail_path
        {
            let _ = std::fs::write(p, self.detail.join("\n") + "\n");
        }
        self.detail.clear();
        self.cur = FNV_OFFSET;
        self.draws = 0;
        self.geometry = None;
        hash
    }
}
