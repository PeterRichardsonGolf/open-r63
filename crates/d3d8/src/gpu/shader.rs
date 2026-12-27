//! WGSL for the D3D8 fixed-function pipeline, generated per [`StateKey`].
//!
//! - Vertices: pretransformed (`XYZRHW`) positions map from screen space through the viewport;
//!   others use `WORLD * VIEW * PROJECTION`. Both keep D3D8's half-pixel convention (pixel
//!   centres on integers). Lighting is evaluated per vertex; fog is not.
//! - Pixels: the texture-stage cascade (colour and alpha ops with argument modifiers,
//!   `TFACTOR`, `TEMP`), specular add and alpha test. A stage with no texture bound reads its
//!   texture as white, except that `SELECTARGn` of it passes `CURRENT` through.

use std::fmt::Write;

use crate::state::StateKey;

/// Where an FVF's attributes sit in a vertex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FvfLayout {
    pub rhw: bool,
    pub stride: u32,
    pub diffuse: Option<u32>,
    pub specular: Option<u32>,
    pub normal: Option<u32>,
    /// Offset and float count per texture coordinate set.
    pub tex: Vec<(u32, u32)>,
}

pub(crate) fn fvf_layout(fvf: u32) -> FvfLayout {
    let (rhw, mut off) = match fvf & 0x00E {
        0x004 => (true, 16),
        0x002 => (false, 12),
        p => (false, 12 + 4 * ((p >> 1) - 2)), // XYZB1..B5: blend weights skipped
    };
    let normal = (fvf & 0x010 != 0).then(|| {
        off += 12;
        off - 12
    });
    if fvf & 0x020 != 0 {
        off += 4; // point size
    }
    let mut take = |bit: u32| {
        (fvf & bit != 0).then(|| {
            off += 4;
            off - 4
        })
    };
    let diffuse = take(0x040);
    let specular = take(0x080);
    let mut tex = Vec::new();
    for i in 0..((fvf >> 8) & 0xF).min(8) {
        let n = match (fvf >> (16 + 2 * i)) & 3 {
            0 => 2,
            1 => 3,
            2 => 4,
            _ => 1,
        };
        tex.push((off, n));
        off += 4 * n;
    }
    FvfLayout {
        rhw,
        stride: off,
        diffuse,
        specular,
        normal,
        tex,
    }
}

// Texture-stage operations (D3DTEXTUREOP) and arguments (D3DTA_*).
const DISABLE: u32 = 1;
const SELECTARG1: u32 = 2;
const SELECTARG2: u32 = 3;
const TA_CURRENT: u32 = 1;
const TA_TEXTURE: u32 = 2;

fn stage(key: &StateKey, s: usize, state: u32) -> u32 {
    key.stage(s, state).unwrap_or(0)
}

fn render(key: &StateKey, state: u32) -> u32 {
    key.render(state).unwrap_or(0)
}

/// The value of argument `a` (with modifiers) as a `vec4<f32>` expression.
fn arg(a: u32, bound: bool) -> String {
    let base = match a & 0xF {
        0 => "diffuse".to_owned(),
        1 => "cur".to_owned(),
        2 if bound => "tex".to_owned(),
        2 => "vec4<f32>(1.0)".to_owned(),
        3 => "u.tfactor".to_owned(),
        4 => "specular".to_owned(),
        5 => "temp".to_owned(),
        _ => "vec4<f32>(1.0)".to_owned(),
    };
    let v = if a & 0x10 != 0 {
        format!("(vec4<f32>(1.0) - {base})")
    } else {
        base
    };
    if a & 0x20 != 0 {
        format!("vec4<f32>(({v}).a)")
    } else {
        v
    }
}

/// One operation as a `vec4<f32>` expression of its arguments; `tex` is the stage's texture
/// sample (white when no texture is bound).
fn op(o: u32, a0: &str, a1: &str, a2: &str, tex: &str) -> String {
    match o {
        3 => a2.to_owned(),
        4 => format!("({a1} * {a2})"),
        5 => format!("({a1} * {a2} * 2.0)"),
        6 => format!("({a1} * {a2} * 4.0)"),
        7 => format!("({a1} + {a2})"),
        8 => format!("({a1} + {a2} - vec4<f32>(0.5))"),
        9 => format!("(({a1} + {a2} - vec4<f32>(0.5)) * 2.0)"),
        10 => format!("({a1} - {a2})"),
        11 => format!("({a1} + {a2} - {a1} * {a2})"),
        12 => format!("mix({a2}, {a1}, diffuse.a)"),
        13 => format!("mix({a2}, {a1}, ({tex}).a)"),
        14 => format!("mix({a2}, {a1}, u.tfactor.a)"),
        15 => format!("({a1} + {a2} * (1.0 - ({tex}).a))"),
        16 => format!("mix({a2}, {a1}, cur.a)"),
        18 => format!("({a1} + ({a1}).a * {a2})"),
        19 => format!("({a1} * {a2} + vec4<f32>(({a1}).a))"),
        20 => format!("((1.0 - ({a1}).a) * {a2} + {a1})"),
        21 => format!("((vec4<f32>(1.0) - {a1}) * {a2} + vec4<f32>(({a1}).a))"),
        24 => format!(
            "vec4<f32>(dot(({a1}).rgb * 2.0 - vec3<f32>(1.0), ({a2}).rgb * 2.0 - vec3<f32>(1.0)))"
        ),
        25 => format!("({a0} + {a1} * {a2})"),
        26 => format!("mix({a2}, {a1}, {a0})"),
        _ => a1.to_owned(), // SELECTARG1, PREMODULATE and the bump-map ops
    }
}

/// `op` with `SELECTARGn` of an unbound texture turned into a pass-through of `CURRENT`.
fn stage_expr(o: u32, a: [u32; 3], bound: bool) -> String {
    let mut a = a;
    if !bound {
        if o == SELECTARG1 && a[1] & 0xF == TA_TEXTURE {
            a[1] = TA_CURRENT;
        }
        if o == SELECTARG2 && a[2] & 0xF == TA_TEXTURE {
            a[2] = TA_CURRENT;
        }
    }
    let tex = if bound { "tex" } else { "vec4<f32>(1.0)" };
    op(
        o,
        &arg(a[0], bound),
        &arg(a[1], bound),
        &arg(a[2], bound),
        tex,
    )
}

/// The vertex shader's texture coordinate for stage `s`: the coordinate set the stage names,
/// or one generated in camera space (`D3DTSS_TCI_*`), then the stage's texture matrix when
/// `D3DTSS_TEXTURETRANSFORMFLAGS` asks for one. With a matrix, a 2D set enters as
/// (u, v, 1, 0) and a generated vector as (x, y, z, 1), as in D3D.
fn stage_coord(key: &StateKey, l: &FvfLayout, s: usize) -> String {
    let tci = stage(key, s, 11);
    let (mode, set) = (tci >> 16, (tci & 0xFFFF) as usize);
    let count = stage(key, s, 24) & 0xFF;
    let cam = if l.rhw {
        "v.pos.xyz"
    } else {
        "(u.wv * vec4<f32>(v.pos, 1.0)).xyz"
    };
    let normal = if l.normal.is_some() && !l.rhw {
        "normalize((u.wv * vec4<f32>(v.normal, 0.0)).xyz)"
    } else {
        "vec3<f32>(0.0, 0.0, -1.0)"
    };
    let input = match mode {
        1 => format!("vec4<f32>({normal}, 1.0)"),
        2 => format!("vec4<f32>({cam}, 1.0)"),
        3 => format!("vec4<f32>(reflect(normalize({cam}), {normal}), 1.0)"),
        _ => match l.tex.get(set).map(|t| t.1) {
            None => "vec4<f32>(0.0, 0.0, 0.0, 1.0)".to_owned(),
            Some(1) if count != 0 => format!("vec4<f32>(v.tc{set}, 1.0, 0.0, 0.0)"),
            Some(2) if count != 0 => format!("vec4<f32>(v.tc{set}, 1.0, 0.0)"),
            Some(1) => format!("vec4<f32>(v.tc{set}, 0.0, 0.0, 1.0)"),
            Some(2) => format!("vec4<f32>(v.tc{set}, 0.0, 1.0)"),
            Some(3) => format!("vec4<f32>(v.tc{set}, 1.0)"),
            Some(_) => format!("v.tc{set}"),
        },
    };
    if count == 0 {
        input
    } else {
        format!("(u.tm[{s}] * {input})")
    }
}

/// Fixed-function vertex lighting (`D3DRS_LIGHTING`), in camera space: the vertex's diffuse and
/// specular colours from the enabled lights, the material (each of its four colours from the
/// material or a vertex colour, per `COLORVERTEX` and the `*MATERIALSOURCE` states) and the
/// global ambient. D3D8 formulas: attenuation `1 / (a0 + a1 d + a2 d^2)` inside `Range`, spot
/// cone with `Falloff`, Blinn specular.
fn lighting_wgsl(key: &StateKey, l: &FvfLayout) -> String {
    let cv = render(key, 141) != 0;
    // A material colour: `m` is its uniform; sources 1 and 2 are the vertex diffuse/specular.
    // A vertex without that colour keeps the material's (D3D's rule; the game draws
    // position+normal vertices with `COLORVERTEX` on and emissive from COLOR1, which must not
    // become white).
    let source = |src: u32, m: &str| -> String {
        if !cv {
            return m.to_owned();
        }
        match src {
            1 if l.diffuse.is_some() => "v.diffuse.zyxw".to_owned(),
            2 if l.specular.is_some() => "v.specular.zyxw".to_owned(),
            _ => m.to_owned(),
        }
    };
    let md = source(render(key, 145), "u.md");
    let ma = source(render(key, 147), "u.ma");
    let ms = source(render(key, 146), "u.ms");
    let me = source(render(key, 148), "u.me");
    let normal = if l.normal.is_some() {
        "normalize((u.wv * vec4<f32>(v.normal, 0.0)).xyz)"
    } else {
        "vec3<f32>(0.0)"
    };
    let mut w = String::new();
    let _ = writeln!(
        w,
        "  let lp = (u.wv * vec4<f32>(v.pos, 1.0)).xyz;\n  let ln = {normal};\n  let lv = select(vec3<f32>(0.0, 0.0, -1.0), normalize(-lp), {});\n  var lamb = vec3<f32>(0.0);\n  var ldif = vec3<f32>(0.0);\n  var lspec = vec3<f32>(0.0);",
        render(key, 142) != 0
    );
    for (i, kind) in key.light_kinds().into_iter().enumerate() {
        let _ = writeln!(
            w,
            "  {{\n    let g = u.lights[{i}];\n    var ld = vec3<f32>(0.0);\n    var att = 1.0;"
        );
        if kind == 3 {
            w.push_str("    ld = normalize(-g.pos.xyz);\n");
        } else {
            w.push_str(
                "    let dv = g.pos.xyz - lp;\n    let dist = length(dv);\n    ld = dv / max(dist, 1e-6);\n    att = select(0.0, 1.0 / max(g.atten.x + g.atten.y * dist + g.atten.z * dist * dist, 1e-6), dist <= g.atten.w);\n",
            );
            if kind == 2 {
                w.push_str(
                    "    let rho = dot(-ld, g.spot.xyz);\n    var sp = 0.0;\n    if (rho > g.cone.x) { sp = 1.0; } else if (rho > g.cone.y) { sp = pow((rho - g.cone.y) / max(g.cone.x - g.cone.y, 1e-6), g.spot.w); }\n    att = att * sp;\n",
                );
            }
        }
        w.push_str(
            "    lamb = lamb + g.ambient.rgb * att;\n    let nl = max(dot(ln, ld), 0.0);\n    ldif = ldif + g.diffuse.rgb * (nl * att);\n",
        );
        if render(key, 29) != 0 {
            w.push_str(
                "    if (nl > 0.0) { lspec = lspec + g.specular.rgb * (pow(max(dot(ln, normalize(ld + lv)), 0.0), u.ms.w) * att); }\n",
            );
        }
        w.push_str("  }\n");
    }
    let _ = writeln!(
        w,
        "  let mdv = {md};\n  let mav = {ma};\n  let msv = {ms};\n  let mev = {me};\n  o.diffuse = vec4<f32>(clamp(mev.rgb + mav.rgb * (u.amb.rgb + lamb) + mdv.rgb * ldif, vec3<f32>(0.0), vec3<f32>(1.0)), mdv.a);\n  o.specular = {};",
        if render(key, 29) != 0 {
            "vec4<f32>(clamp(msv.rgb * lspec, vec3<f32>(0.0), vec3<f32>(1.0)), 0.0)"
        } else {
            "vec4<f32>(0.0)"
        }
    );
    w
}

/// Whether stage `s` holds a cube texture.
fn is_cube(key: &StateKey, s: usize) -> bool {
    key.bound & key.cube & (1 << s) != 0
}

/// The coordinate stage `s` samples at: a cube texture's direction, or the interpolated 2D
/// coordinate, divided by the last component when `D3DTTFF_PROJECTED` asks for it.
fn sample_coord(key: &StateKey, s: usize) -> String {
    if is_cube(key, s) {
        return format!("i.st{s}.xyz");
    }
    let ttf = stage(key, s, 24);
    let count = (ttf & 0xFF) as usize;
    if ttf & 0x100 != 0 && (2..=4).contains(&count) {
        // D3DTTFF_PROJECTED: divided by the last coordinate, per pixel.
        let last = ["x", "y", "z", "w"][count - 1];
        format!("i.st{s}.xy / i.st{s}.{last}")
    } else {
        format!("i.st{s}.xy")
    }
}

/// A pixel shader turned into WGSL fragment statements.
struct PsCode {
    code: String,
    /// Texture coordinate registers and texture stages the shader touches (`0..stages`).
    stages: usize,
}

/// The type bits of a ps register token (`D3DSPR_*`): TEMP 0, INPUT 1, CONST 2, TEXTURE 3.
fn reg_type(tok: u32) -> u32 {
    ((tok >> 28) & 7) | ((tok >> 8) & 0x18)
}

/// A ps.1.4 source operand as a `vec4<f32>` expression: register, swizzle and modifier.
/// Constants the shader does not `def` come from `SetPixelShaderConstant`, which draws do
/// not carry, so they are not translated (`None`).
fn ps_src(tok: u32, consts: &[Option<[f32; 4]>; 8], stages: &mut usize) -> Option<String> {
    let n = (tok & 0x7FF) as usize;
    let base = match reg_type(tok) {
        0 if n < 6 => format!("r{n}"),
        1 if n < 2 => (if n == 0 { "i.diffuse" } else { "i.specular" }).to_owned(),
        2 if n < 8 => {
            let c = consts[n]?;
            format!("vec4<f32>({:?}, {:?}, {:?}, {:?})", c[0], c[1], c[2], c[3])
        }
        3 if n < 6 => {
            *stages = (*stages).max(n + 1);
            format!("tc{n}")
        }
        _ => return None,
    };
    let swz = (tok >> 16) & 0xFF;
    let v = if swz == 0xE4 {
        base
    } else {
        let c: String = (0..4)
            .map(|k| ["x", "y", "z", "w"][((swz >> (2 * k)) & 3) as usize])
            .collect();
        format!("({base}).{c}")
    };
    let half = "vec4<f32>(0.5)";
    Some(match (tok >> 24) & 0xF {
        0 | 9 | 10 => v, // none; _dz and _dw belong to texld
        1 => format!("(-{v})"),
        2 => format!("({v} - {half})"),
        3 => format!("(-({v} - {half}))"),
        4 => format!("(({v} - {half}) * 2.0)"),
        5 => format!("(-(({v} - {half}) * 2.0))"),
        6 => format!("(vec4<f32>(1.0) - {v})"),
        7 => format!("({v} * 2.0)"),
        8 => format!("(-({v} * 2.0))"),
        _ => return None,
    })
}

/// Translates a ps.1.4 token stream to fragment statements that leave the result in `cur`:
/// `texld`/`texcrd`, the arithmetic ops, `def`, and temporaries r0..r5 (a `phase` marker is
/// ignored, so the second phase runs straight after the first). `None` for anything else, in
/// which case the draw uses the fixed-function stages.
fn translate_ps(key: &StateKey, tokens: &[u32]) -> Option<PsCode> {
    if tokens.first()? >> 8 != 0x00FF_FF01 || tokens[0] & 0xFF != 4 {
        return None;
    }
    let mut consts: [Option<[f32; 4]>; 8] = [None; 8];
    let mut stages = 0usize;
    let mut code = String::new();
    let mut i = 1;
    while i < tokens.len() {
        let t = tokens[i];
        let op = t & 0xFFFF;
        match op {
            _ if t == 0x0000_FFFF => break,
            0xFFFE => {
                i += 1 + ((t >> 16) & 0x7FFF) as usize;
                continue;
            }
            0 | 0xFFFD => {
                i += 1;
                continue;
            }
            0x51 => {
                // def cN, x, y, z, w
                let n = (*tokens.get(i + 1)? & 0x7FF) as usize;
                let f = |k: usize| tokens.get(i + 2 + k).map(|&b| f32::from_bits(b));
                *consts.get_mut(n)? = Some([f(0)?, f(1)?, f(2)?, f(3)?]);
                i += 6;
                continue;
            }
            _ => {}
        }
        let nargs = match op {
            1 | 0x40 | 0x42 => 2,
            2 | 3 | 5 | 8 | 9 | 0xA | 0xB => 3,
            4 | 0x12 | 0x50 | 0x58 => 4,
            _ => return None,
        };
        let args = tokens.get(i + 1..i + 1 + nargs)?;
        i += 1 + nargs;
        let dst = args[0];
        if reg_type(dst) != 0 || (dst & 0x7FF) >= 6 {
            return None; // only temporaries are written
        }
        let d = (dst & 0x7FF) as usize;
        macro_rules! src {
            ($k:expr) => {
                ps_src(args[$k], &consts, &mut stages)?
            };
        }
        let expr = match op {
            0x40 => format!("vec4<f32>(({}).xyz, 1.0)", src!(1)), // texcrd rD, tS
            0x42 => {
                // texld rD, tS (or rS): sample stage D at S's coordinates.
                let s = args[1];
                let c = ps_src(s & !0x0F00_0000, &consts, &mut stages)?;
                let divide = match (s >> 24) & 0xF {
                    9 => Some("z"),
                    10 => Some("w"),
                    _ => None,
                };
                let tc = match divide {
                    _ if is_cube(key, d) => format!("({c}).xyz"),
                    Some(k) => format!("({c}).xy / ({c}).{k}"),
                    None if reg_type(s) == 3 && !is_cube(key, (s & 0x7FF) as usize) => {
                        sample_coord(key, (s & 0x7FF) as usize)
                    }
                    None => format!("({c}).xy"),
                };
                stages = stages.max(d + 1);
                if key.bound & (1 << d) == 0 {
                    "vec4<f32>(0.0, 0.0, 0.0, 1.0)".to_owned()
                } else {
                    format!("textureSample(t{d}, s{d}, {tc})")
                }
            }
            1 => src!(1),
            2 => format!("({} + {})", src!(1), src!(2)),
            3 => format!("({} - {})", src!(1), src!(2)),
            5 => format!("({} * {})", src!(1), src!(2)),
            4 => format!("({} * {} + {})", src!(1), src!(2), src!(3)),
            8 => format!("vec4<f32>(dot(({}).xyz, ({}).xyz))", src!(1), src!(2)),
            9 => format!("vec4<f32>(dot({}, {}))", src!(1), src!(2)),
            0xA => format!("min({}, {})", src!(1), src!(2)),
            0xB => format!("max({}, {})", src!(1), src!(2)),
            0x12 => format!("mix({}, {}, {})", src!(3), src!(2), src!(1)), // lrp
            0x50 => format!(
                "select({}, {}, {} > vec4<f32>(0.5))",
                src!(3),
                src!(2),
                src!(1)
            ), // cnd
            _ => format!(
                "select({}, {}, {} >= vec4<f32>(0.0))",
                src!(3),
                src!(2),
                src!(1)
            ), // cmp
        };
        let scale = match (dst >> 24) & 0xF {
            0 => "",
            1 => " * 2.0",
            2 => " * 4.0",
            3 => " * 8.0",
            0xF => " * 0.5",
            0xE => " * 0.25",
            0xD => " * 0.125",
            _ => return None,
        };
        let mut v = format!("({expr}){scale}");
        if dst & 0x0010_0000 != 0 {
            v = format!("clamp({v}, vec4<f32>(0.0), vec4<f32>(1.0))");
        }
        let mask = (dst >> 16) & 0xF;
        if mask == 0xF {
            let _ = writeln!(code, "  r{d} = {v};");
        } else {
            let _ = writeln!(code, "  {{\n    let e = {v};");
            for (k, c) in ["x", "y", "z", "w"].iter().enumerate() {
                if mask & (1 << k) != 0 {
                    let _ = writeln!(code, "    r{d}.{c} = e.{c};");
                }
            }
            code.push_str("  }\n");
        }
    }
    code.push_str("  cur = clamp(r0, vec4<f32>(0.0), vec4<f32>(1.0));\n");
    Some(PsCode { code, stages })
}

/// Stages up to the first disabled one.
fn active_stages(key: &StateKey) -> usize {
    (0..8).take_while(|&s| stage(key, s, 1) != DISABLE).count()
}

pub fn generate_wgsl(key: &StateKey) -> String {
    let l = fvf_layout(key.fvf);
    let ps = key.ps.as_deref().and_then(|t| translate_ps(key, t));
    let stages = ps.as_ref().map_or_else(|| active_stages(key), |p| p.stages);
    let mut w = String::new();
    let _ = writeln!(
        w,
        "struct L {{ pos: vec4<f32>, diffuse: vec4<f32>, ambient: vec4<f32>, specular: vec4<f32>, atten: vec4<f32>, spot: vec4<f32>, cone: vec4<f32> }}\n\
         struct U {{ wvp: mat4x4<f32>, vp: vec4<f32>, depth: vec4<f32>, tfactor: vec4<f32>, aref: vec4<f32>, wv: mat4x4<f32>, tm: array<mat4x4<f32>, 8>, amb: vec4<f32>, md: vec4<f32>, ma: vec4<f32>, ms: vec4<f32>, me: vec4<f32>, lights: array<L, 8> }}\n\
         @group(0) @binding(0) var<uniform> u: U;"
    );
    for s in 0..stages {
        if key.bound & (1 << s) != 0 {
            let _ = writeln!(
                w,
                "@group(1) @binding({s}) var t{s}: {};\n@group(1) @binding({}) var s{s}: sampler;",
                if is_cube(key, s) { "texture_cube<f32>" } else { "texture_2d<f32>" },
                8 + s
            );
        }
    }
    let _ = write!(
        w,
        "struct VIn {{ @location(0) pos: vec{}<f32>,",
        if l.rhw { 4 } else { 3 }
    );
    if l.diffuse.is_some() {
        w.push_str(" @location(1) diffuse: vec4<f32>,");
    }
    if l.specular.is_some() {
        w.push_str(" @location(2) specular: vec4<f32>,");
    }
    for (i, &(_, n)) in l.tex.iter().enumerate() {
        let ty = if n == 1 {
            "f32".to_owned()
        } else {
            format!("vec{n}<f32>")
        };
        let _ = write!(w, " @location({}) tc{i}: {ty},", 3 + i);
    }
    if l.normal.is_some() && !l.rhw {
        w.push_str(" @location(11) normal: vec3<f32>,");
    }
    w.push_str(" }\nstruct VOut { @builtin(position) pos: vec4<f32>, @location(0) diffuse: vec4<f32>, @location(1) specular: vec4<f32>,");
    for s in 0..stages {
        let _ = write!(w, " @location({}) st{s}: vec4<f32>,", 2 + s);
    }
    w.push_str(" }\n@vertex fn vs(v: VIn) -> VOut {\n  var o: VOut;\n");
    if l.rhw {
        w.push_str(
            "  let rhw = select(1.0, v.pos.w, v.pos.w != 0.0);\n  let cw = 1.0 / rhw;\n\
             \x20 let nx = (v.pos.x + 0.5 - u.vp.x) / u.vp.z * 2.0 - 1.0;\n\
             \x20 let ny = 1.0 - (v.pos.y + 0.5 - u.vp.y) / u.vp.w * 2.0;\n\
             \x20 let range = u.depth.y - u.depth.x;\n\
             \x20 let nz = select(v.pos.z, (v.pos.z - u.depth.x) / range, range != 0.0);\n\
             \x20 o.pos = vec4<f32>(nx * cw, ny * cw, nz * cw, cw);\n",
        );
    } else {
        w.push_str(
            "  var p = u.wvp * vec4<f32>(v.pos, 1.0);\n\
             \x20 p.x = p.x + p.w / u.vp.z;\n  p.y = p.y - p.w / u.vp.w;\n  o.pos = p;\n",
        );
    }
    if render(key, 137) != 0 && !l.rhw {
        w.push_str(&lighting_wgsl(key, &l));
    } else {
        w.push_str(if l.diffuse.is_some() {
            "  o.diffuse = v.diffuse.zyxw;\n"
        } else {
            "  o.diffuse = vec4<f32>(1.0);\n"
        });
        w.push_str(if l.specular.is_some() {
            "  o.specular = v.specular.zyxw;\n"
        } else {
            "  o.specular = vec4<f32>(0.0);\n"
        });
    }
    for s in 0..stages {
        let _ = writeln!(w, "  o.st{s} = {};", stage_coord(key, &l, s));
    }
    w.push_str("  return o;\n}\n@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {\n  let diffuse = i.diffuse;\n  let specular = i.specular;\n  var cur = diffuse;\n  var temp = vec4<f32>(0.0);\n");
    if let Some(p) = &ps {
        for s in 0..stages {
            let _ = writeln!(w, "  let tc{s} = i.st{s};");
        }
        for r in 0..6 {
            let _ = writeln!(w, "  var r{r} = vec4<f32>(0.0);");
        }
        w.push_str(&p.code);
    }
    for s in 0..if ps.is_some() { 0 } else { stages } {
        let bound = key.bound & (1 << s) != 0;
        w.push_str("  {\n");
        if bound {
            let tc = sample_coord(key, s);
            let _ = writeln!(w, "    let tex = textureSample(t{s}, s{s}, {tc});");
        }
        let color = stage_expr(
            stage(key, s, 1),
            [stage(key, s, 26), stage(key, s, 2), stage(key, s, 3)],
            bound,
        );
        let aop = stage(key, s, 4);
        let alpha = if aop == DISABLE {
            "cur".to_owned()
        } else {
            stage_expr(
                aop,
                [stage(key, s, 27), stage(key, s, 5), stage(key, s, 6)],
                bound,
            )
        };
        let dst = if stage(key, s, 28) == 5 {
            "temp"
        } else {
            "cur"
        };
        let _ = writeln!(
            w,
            "    let c = clamp({color}, vec4<f32>(0.0), vec4<f32>(1.0));\n    let a = clamp({alpha}, vec4<f32>(0.0), vec4<f32>(1.0));\n    {dst} = vec4<f32>(c.rgb, a.a);\n  }}"
        );
    }
    if ps.is_none() && render(key, 29) != 0 {
        w.push_str("  cur = vec4<f32>(min(cur.rgb + specular.rgb, vec3<f32>(1.0)), cur.a);\n");
    }
    if render(key, 15) != 0 {
        let cmp = match render(key, 25) {
            1 => "false",
            2 => "a8 < u.aref.x",
            3 => "a8 == u.aref.x",
            4 => "a8 <= u.aref.x",
            5 => "a8 > u.aref.x",
            6 => "a8 != u.aref.x",
            7 => "a8 >= u.aref.x",
            _ => "true",
        };
        let _ = writeln!(
            w,
            "  let a8 = round(cur.a * 255.0);\n  if (!({cmp})) {{ discard; }}"
        );
    }
    w.push_str("  return cur;\n}\n");
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fvf_layouts() {
        let l = fvf_layout(0x004 | 0x040 | 0x100);
        assert_eq!(
            (l.rhw, l.stride, l.diffuse, l.tex.clone()),
            (true, 28, Some(16), vec![(20, 2)])
        );
        let l = fvf_layout(0x002 | 0x010 | 0x200 | (1 << 18));
        assert_eq!(
            (l.stride, l.tex.clone()),
            (12 + 12 + 8 + 12, vec![(24, 2), (32, 3)])
        );
    }

    #[test]
    fn texture_alpha_ops_without_a_texture_still_validate() {
        use crate::state::{default_render_states, default_stage_states};
        for op in [13, 15] {
            let mut tss = default_stage_states();
            tss[0][1] = op; // COLOROP
            tss[0][4] = op; // ALPHAOP
            let key = StateKey::from_state(&default_render_states(), &tss, 0x044, 0);
            let src = generate_wgsl(&key);
            let module = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("op {op}: {}\n{src}", e.emit_to_string(&src)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("op {op}: {e:?}"));
        }
    }

    #[test]
    fn generated_shaders_parse_and_validate() {
        use crate::state::{default_render_states, default_stage_states};
        for (fvf, bound, alpha_test) in [
            (0x144, 1u8, true),
            (0x044, 0, false),
            (0x212, 3, false),
            (0x142, 1, false),
        ] {
            let mut rs = default_render_states();
            if alpha_test {
                rs[15] = 1;
                rs[25] = 5;
            }
            let mut tss = default_stage_states();
            tss[1][1] = 4; // stage 1 MODULATE
            let key = StateKey::from_state(&rs, &tss, fvf, bound);
            let src = generate_wgsl(&key);
            let module = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{}\n{src}", e.emit_to_string(&src)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{e:?}\n{src}"));
        }
    }

    // `BLEND_PS`: our own synthetic ps.1.4 shader, shared with `tests/wgpu_render.rs`.
    include!("../../tests/data/blend_ps.rs");

    #[test]
    fn a_blending_pixel_shader_translates_and_validates() {
        use crate::state::{default_render_states, default_stage_states};
        let mut tss = default_stage_states();
        for st in &mut tss {
            st[1] = DISABLE; // a pixel shader needs every stage's COLOROP disabled
            st[4] = DISABLE;
        }
        let key = StateKey::from_state(&default_render_states(), &tss, 0x142, 0b111)
            .with_ps(Some(BLEND_PS.to_vec().into()));
        let src = generate_wgsl(&key);
        let module = naga::front::wgsl::parse_str(&src)
            .unwrap_or_else(|e| panic!("{}\n{src}", e.emit_to_string(&src)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{e:?}\n{src}"));
        for s in 0..3 {
            assert!(
                src.contains(&format!("textureSample(t{s}, s{s}, ")),
                "stage {s}"
            );
        }
    }

    #[test]
    fn a_pixel_shader_using_unset_constants_falls_back_to_the_stages() {
        use crate::state::{default_render_states, default_stage_states};
        // ps.1.4: mov r0, c0
        let ps = [0xffff0104, 1, 0x800f_0000, 0xa0e4_0000, 0xffff];
        let key = StateKey::from_state(&default_render_states(), &default_stage_states(), 0x142, 0);
        assert!(translate_ps(&key, &ps).is_none());
    }
}
