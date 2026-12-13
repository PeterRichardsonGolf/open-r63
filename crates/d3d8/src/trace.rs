//! A text trace of every D3D8 call the game makes (`--d3d-trace FILE`).

use std::io::Write;

/// Names of the render states that matter most when reading a trace.
fn render_state_name(s: u32) -> Option<&'static str> {
    Some(match s {
        7 => "ZENABLE",
        8 => "FILLMODE",
        9 => "SHADEMODE",
        14 => "ZWRITEENABLE",
        15 => "ALPHATESTENABLE",
        19 => "SRCBLEND",
        20 => "DESTBLEND",
        22 => "CULLMODE",
        23 => "ZFUNC",
        24 => "ALPHAREF",
        25 => "ALPHAFUNC",
        26 => "DITHERENABLE",
        27 => "ALPHABLENDENABLE",
        28 => "FOGENABLE",
        29 => "SPECULARENABLE",
        34 => "FOGCOLOR",
        35 => "FOGTABLEMODE",
        60 => "TEXTUREFACTOR",
        137 => "LIGHTING",
        139 => "AMBIENT",
        141 => "COLORVERTEX",
        145 => "DIFFUSEMATERIALSOURCE",
        168 => "COLORWRITEENABLE",
        171 => "BLENDOP",
        47 => "ZBIAS",
        _ => return None,
    })
}

fn prim_name(p: u32) -> &'static str {
    match p {
        1 => "POINTLIST",
        2 => "LINELIST",
        3 => "LINESTRIP",
        4 => "TRIANGLELIST",
        5 => "TRIANGLESTRIP",
        6 => "TRIANGLEFAN",
        _ => "?",
    }
}

pub struct Trace {
    out: std::io::BufWriter<std::fs::File>,
}

impl Trace {
    pub fn create(path: &std::path::Path) -> std::io::Result<Self> {
        Ok(Self {
            out: std::io::BufWriter::new(std::fs::File::create(path)?),
        })
    }

    pub fn line(&mut self, s: &str) {
        let _ = writeln!(self.out, "{s}");
    }

    pub fn render_state(&mut self, s: u32, v: u32) {
        match render_state_name(s) {
            Some(n) => self.line(&format!("SetRenderState({n}, {v})")),
            None => self.line(&format!("SetRenderState({s}, {v})")),
        }
    }

    pub fn draw(&mut self, method: &str, prim: u32, count: u32) {
        self.line(&format!("{method}({}, {count})", prim_name(prim)));
    }

    pub fn flush(&mut self) {
        let _ = self.out.flush();
    }
}
