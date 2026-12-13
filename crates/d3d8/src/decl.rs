//! D3D8 vertex shader declarations for the fixed-function pipeline: parsing the token stream,
//! and repacking vertices from the bound streams into the equivalent interleaved FVF layout,
//! so renderers only ever see FVF draws.

/// One `D3DVSD_REG`: where a vertex register's data sits in which stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Element {
    pub stream: u32,
    pub offset: u32,
    pub ty: u32,
    pub reg: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct Decl {
    pub elements: Vec<Element>,
    /// The equivalent FVF and its stride.
    pub fvf: u32,
    pub stride: u32,
    /// A programmable (vs.1.x) shader rather than a bare declaration.
    pub has_function: bool,
}

const END: u32 = 0xFFFF_FFFF;
// Vertex registers (D3DVSDE_*).
const POSITION: u32 = 0;
const NORMAL: u32 = 3;
const PSIZE: u32 = 4;
const DIFFUSE: u32 = 5;
const SPECULAR: u32 = 6;
const TEXCOORD0: u32 = 7;
const TEXCOORD7: u32 = 14;
// Types (D3DVSDT_*).
const D3DCOLOR: u32 = 4;
const UBYTE4: u32 = 5;
const SHORT2: u32 = 6;
const SHORT4: u32 = 7;

/// Bytes an element of type `ty` occupies in its stream.
fn type_size(ty: u32) -> u32 {
    match ty {
        0..=3 => 4 * (ty + 1),
        D3DCOLOR | UBYTE4 | SHORT2 => 4,
        SHORT4 => 8,
        _ => 0,
    }
}

/// Values an element of type `ty` expands to.
fn components(ty: u32) -> u32 {
    match ty {
        0..=3 => ty + 1,
        SHORT2 => 2,
        _ => 4,
    }
}

/// Parses declaration tokens (as read from guest memory, ending at `D3DVSD_END`).
pub(crate) fn parse(tokens: &[u32], has_function: bool) -> Decl {
    let mut elements = Vec::new();
    let (mut stream, mut offset) = (0, 0);
    let mut i = 0;
    while let Some(&t) = tokens.get(i) {
        i += 1;
        if t == END {
            break;
        }
        match t >> 29 {
            1 if t & (1 << 28) == 0 => {
                stream = t & 0xF;
                offset = 0;
            }
            2 if t & (1 << 28) != 0 => offset += 4 * ((t >> 16) & 0xF), // SKIP
            2 => {
                let (ty, reg) = ((t >> 16) & 0xF, t & 0x1F);
                elements.push(Element {
                    stream,
                    offset,
                    ty,
                    reg,
                });
                offset += type_size(ty);
            }
            4 => i += 4 * ((t >> 25) & 0xF) as usize, // CONSTMEM: 4 dwords per constant
            5 => i += ((t >> 24) & 0x1F) as usize,    // EXT
            _ => {}                                   // NOP, tessellator
        }
    }
    let (fvf, stride) = fvf_of(&elements);
    Decl {
        elements,
        fvf,
        stride,
        has_function,
    }
}

fn find(elements: &[Element], reg: u32) -> Option<&Element> {
    elements.iter().find(|e| e.reg == reg)
}

/// Texture coordinate sets: up to 8.
const TEX_SETS: usize = (TEXCOORD7 - TEXCOORD0 + 1) as usize;

/// Floats per texture coordinate set, by index (gaps get 2), and how many sets there are.
fn tex_sizes(elements: &[Element]) -> ([u32; TEX_SETS], usize) {
    let top = elements
        .iter()
        .filter(|e| (TEXCOORD0..=TEXCOORD7).contains(&e.reg))
        .map(|e| e.reg - TEXCOORD0 + 1)
        .max()
        .unwrap_or(0);
    let mut sizes = [0; TEX_SETS];
    for i in 0..top {
        sizes[i as usize] = find(elements, TEXCOORD0 + i).map_or(2, |e| components(e.ty));
    }
    (sizes, top as usize)
}

fn fvf_of(elements: &[Element]) -> (u32, u32) {
    let mut fvf = 0;
    let mut stride = 0;
    for (reg, bit, size) in [
        (POSITION, 0x002, 12),
        (NORMAL, 0x010, 12),
        (PSIZE, 0x020, 4),
        (DIFFUSE, 0x040, 4),
        (SPECULAR, 0x080, 4),
    ] {
        if find(elements, reg).is_some() {
            fvf |= bit;
            stride += size;
        }
    }
    let (sizes, sets) = tex_sizes(elements);
    let tex = &sizes[..sets];
    fvf |= (tex.len() as u32) << 8;
    for (i, &n) in tex.iter().enumerate() {
        let code = match n {
            3 => 1,
            4 => 2,
            1 => 3,
            _ => 0,
        };
        fvf |= code << (16 + 2 * i);
        stride += 4 * n;
    }
    (fvf, stride)
}

/// The element's values as floats (D3DCOLOR as R, G, B, A in 0..1).
/// An element's components as floats (up to 4) and how many there are.
fn read_floats(b: &[u8], ty: u32) -> ([f32; 4], usize) {
    let u = |i: usize| b.get(i).copied().unwrap_or(0);
    let f = |i: usize| f32::from_le_bytes([u(i), u(i + 1), u(i + 2), u(i + 3)]);
    let s = |i: usize| f32::from(i16::from_le_bytes([u(i), u(i + 1)]));
    match ty {
        0..=3 => {
            let n = ty as usize + 1;
            let mut v = [0.0; 4];
            for (k, x) in v.iter_mut().enumerate().take(n) {
                *x = f(4 * k);
            }
            (v, n)
        }
        D3DCOLOR => ([u(2), u(1), u(0), u(3)].map(|c| f32::from(c) / 255.0), 4),
        UBYTE4 => ([u(0), u(1), u(2), u(3)].map(f32::from), 4),
        SHORT2 => ([s(0), s(2), 0.0, 0.0], 2),
        SHORT4 => ([s(0), s(2), s(4), s(6)], 4),
        _ => ([0.0; 4], 0),
    }
}

fn to_color(v: &[f32]) -> u32 {
    let c = |i: usize, d: f32| (v.get(i).copied().unwrap_or(d).clamp(0.0, 1.0) * 255.0) as u32;
    (c(3, 1.0) << 24) | (c(0, 0.0) << 16) | (c(1, 0.0) << 8) | c(2, 0.0)
}

/// One output field of the repacked (FVF-ordered) vertex.
#[derive(Clone, Copy)]
enum Field<'a> {
    /// `count` floats from this element (or zeros).
    Floats(Option<Src<'a>>, usize),
    /// A D3DCOLOR dword.
    Color(Src<'a>),
}

/// An element and its stream's bytes and stride (empty when the stream is missing).
#[derive(Clone, Copy)]
struct Src<'a> {
    e: &'a Element,
    bytes: &'a [u8],
    stride: u32,
}

impl<'a> Src<'a> {
    fn new(e: &'a Element, streams: &'a [(Vec<u8>, u32)]) -> Self {
        let (bytes, stride) = streams.get(e.stream as usize).map_or((&[][..], 0), |(b, s)| (&b[..], *s));
        Self { e, bytes, stride }
    }

    /// Vertex `v`'s bytes of the element; empty where the stream does not hold them all.
    #[inline]
    fn raw(&self, v: u32) -> &'a [u8] {
        let at = (v * self.stride + self.e.offset) as usize;
        self.bytes.get(at..at + type_size(self.e.ty) as usize).unwrap_or(&[])
    }
}

/// Repacks `n` vertices: `streams[s]` holds stream `s`'s bytes for those vertices and its
/// stride. Missing stream data reads as zeros. The layout is worked out once; each vertex
/// then only copies (float elements byte for byte) and converts.
pub(crate) fn repack(decl: &Decl, n: u32, streams: &[(Vec<u8>, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity((decl.stride * n) as usize);
    let (sizes, sets) = tex_sizes(&decl.elements);
    // Position, normal, point size, two colours, then the texture sets: at most 5 + 8 fields,
    // kept on the stack (no allocation besides the output).
    let mut plan = [Field::Floats(None, 0); 5 + TEX_SETS];
    let mut fields = 0;
    let src = |e| Src::new(e, streams);
    for (reg, count) in [(POSITION, 3), (NORMAL, 3), (PSIZE, 1)] {
        if let Some(e) = find(&decl.elements, reg) {
            plan[fields] = Field::Floats(Some(src(e)), count);
            fields += 1;
        }
    }
    for reg in [DIFFUSE, SPECULAR] {
        if let Some(e) = find(&decl.elements, reg) {
            plan[fields] = Field::Color(src(e));
            fields += 1;
        }
    }
    for (i, &size) in sizes[..sets].iter().enumerate() {
        plan[fields] = Field::Floats(find(&decl.elements, TEXCOORD0 + i as u32).map(src), size as usize);
        fields += 1;
    }
    let plan = &plan[..fields];
    for v in 0..n {
        for field in plan {
            match *field {
                Field::Floats(Some(s), count) if s.e.ty <= 3 => {
                    // FLOAT1..4: the bytes are the floats. Fixed-size copies for the
                    // whole-element cases (no memcpy call each).
                    let b = s.raw(v);
                    let have = ((s.e.ty as usize + 1).min(count) * 4).min(b.len());
                    match have {
                        4 => out.extend_from_slice(&<[u8; 4]>::try_from(&b[..4]).unwrap()),
                        8 => out.extend_from_slice(&<[u8; 8]>::try_from(&b[..8]).unwrap()),
                        12 => out.extend_from_slice(&<[u8; 12]>::try_from(&b[..12]).unwrap()),
                        16 => out.extend_from_slice(&<[u8; 16]>::try_from(&b[..16]).unwrap()),
                        _ => out.extend_from_slice(&b[..have]),
                    }
                    if have < count * 4 {
                        out.resize(out.len() + count * 4 - have, 0);
                    }
                }
                Field::Floats(s, count) => {
                    let (f, k) = s.map_or(([0.0; 4], 0), |s| read_floats(s.raw(v), s.e.ty));
                    for x in f[..k].iter().chain(std::iter::repeat(&0.0)).take(count) {
                        out.extend(x.to_le_bytes());
                    }
                }
                Field::Color(s) => {
                    let b = s.raw(v);
                    let c = if s.e.ty == D3DCOLOR && b.len() == 4 {
                        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
                    } else {
                        let (f, k) = read_floats(b, s.e.ty);
                        to_color(&f[..k])
                    };
                    out.extend(c.to_le_bytes());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The old plan entry (an element, not its stream).
    enum Field<'a> {
        Floats(Option<&'a Element>, usize),
        Color(&'a Element),
    }

    /// The repack as it was before the repack change (one memcpy call per float element and the plan in
    /// a fresh vector per call): the reference the current one must match byte for byte.
    fn repack_reference(decl: &Decl, n: u32, streams: &[(Vec<u8>, u32)]) -> Vec<u8> {
        let mut out = Vec::with_capacity((decl.stride * n) as usize);
        let tex = tex_sizes_reference(&decl.elements);
        let mut plan: Vec<Field> = Vec::new();
        for (reg, count) in [(POSITION, 3), (NORMAL, 3), (PSIZE, 1)] {
            if let Some(e) = find(&decl.elements, reg) {
                plan.push(Field::Floats(Some(e), count));
            }
        }
        for reg in [DIFFUSE, SPECULAR] {
            if let Some(e) = find(&decl.elements, reg) {
                plan.push(Field::Color(e));
            }
        }
        for (i, &size) in tex.iter().enumerate() {
            plan.push(Field::Floats(
                find(&decl.elements, TEXCOORD0 + i as u32),
                size as usize,
            ));
        }
        for v in 0..n {
            let raw = |e: &Element| -> &[u8] {
                streams
                    .get(e.stream as usize)
                    .and_then(|(bytes, stride)| {
                        let at = (v * stride + e.offset) as usize;
                        bytes.get(at..at + type_size(e.ty) as usize)
                    })
                    .unwrap_or(&[])
            };
            for field in &plan {
                match field {
                    Field::Floats(Some(e), count) if e.ty <= 3 => {
                        // FLOAT1..4: the bytes are the floats.
                        let b = raw(e);
                        let have = ((e.ty as usize + 1).min(*count) * 4).min(b.len());
                        out.extend_from_slice(&b[..have]);
                        out.resize(out.len() + count * 4 - have, 0);
                    }
                    Field::Floats(e, count) => {
                        let (f, k) = e.map_or(([0.0; 4], 0), |e| read_floats(raw(e), e.ty));
                        for x in f[..k].iter().chain(std::iter::repeat(&0.0)).take(*count) {
                            out.extend(x.to_le_bytes());
                        }
                    }
                    Field::Color(e) => {
                        let b = raw(e);
                        let c = if e.ty == D3DCOLOR && b.len() == 4 {
                            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
                        } else {
                            let (f, k) = read_floats(b, e.ty);
                            to_color(&f[..k])
                        };
                        out.extend(c.to_le_bytes());
                    }
                }
            }
        }
        out
    }

    fn tex_sizes_reference(elements: &[Element]) -> Vec<u32> {
        let top = elements
            .iter()
            .filter(|e| (TEXCOORD0..=TEXCOORD7).contains(&e.reg))
            .map(|e| e.reg - TEXCOORD0 + 1)
            .max()
            .unwrap_or(0);
        (0..top)
            .map(|i| find(elements, TEXCOORD0 + i).map_or(2, |e| components(e.ty)))
            .collect()
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 16) as u32
        }
        fn below(&mut self, n: u32) -> u32 {
            self.next() % n
        }
    }

    /// A random declaration over up to three streams: any registers (texture coordinates with
    /// gaps), every type including unknown ones, and streams that may be short or missing.
    fn random_case(r: &mut Rng) -> (Decl, u32, Vec<(Vec<u8>, u32)>) {
        let mut elements = Vec::new();
        let mut used = std::collections::HashSet::new();
        for _ in 0..r.below(9) {
            let reg = r.below(TEXCOORD7 + 2);
            if !used.insert(reg) {
                continue;
            }
            let ty = r.below(10);
            let stream = r.below(3);
            let offset = 4 * r.below(12);
            elements.push(Element { stream, offset, ty, reg });
        }
        let (fvf, stride) = fvf_of(&elements);
        let n = r.below(40);
        let streams = (0..3)
            .map(|_| {
                let s = 4 * (1 + r.below(16));
                let full = (s * n) as usize;
                let len = match r.below(4) {
                    0 => full / 2,
                    1 => 0,
                    _ => full,
                };
                ((0..len).map(|_| r.next() as u8).collect(), s)
            })
            .collect();
        (Decl { elements, fvf, stride, has_function: false }, n, streams)
    }

    #[test]
    fn repack_matches_the_reference_byte_for_byte() {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        for case in 0..20_000 {
            let (decl, n, streams) = random_case(&mut r);
            assert_eq!(
                repack(&decl, n, &streams),
                repack_reference(&decl, n, &streams),
                "case {case}: {decl:?} n {n}"
            );
        }
    }

    #[test]
    fn repack_allocates_only_its_output() {
        let mut r = Rng(7);
        let mut checked = 0;
        while checked < 200 {
            let (decl, n, streams) = random_case(&mut r);
            if n == 0 || decl.stride == 0 {
                continue;
            }
            let before = crate::alloc_count::allocations();
            let out = repack(&decl, n, &streams);
            assert_eq!(crate::alloc_count::allocations() - before, 1, "{decl:?}");
            assert_eq!(out.len(), (decl.stride * n) as usize);
            checked += 1;
        }
    }

    /// Cost of repacking a typical skinned-mesh layout (position, normal, colour, two texture
    /// sets from two streams), 300 vertices, 2,000 times. Indicative only:
    ///
    ///     cargo test --release -p d3d8 --lib repack_cost_bench -- --ignored --nocapture
    #[test]
    #[ignore]
    fn repack_cost_bench() {
        let el = |stream, offset, ty, reg| Element { stream, offset, ty, reg };
        let elements = vec![
            el(0, 0, 2, POSITION),
            el(0, 12, 2, NORMAL),
            el(1, 0, D3DCOLOR, DIFFUSE),
            el(1, 4, 1, TEXCOORD0),
            el(1, 12, 1, TEXCOORD0 + 1),
        ];
        let (fvf, stride) = fvf_of(&elements);
        let decl = Decl { elements, fvf, stride, has_function: false };
        let n = 300;
        let streams = vec![(vec![0x3Fu8; 24 * 300], 24), (vec![0x41u8; 20 * 300], 20)];
        for (name, f) in [("now", repack as fn(&Decl, u32, &[(Vec<u8>, u32)]) -> Vec<u8>), ("reference", repack_reference)] {
            let t = std::time::Instant::now();
            let mut sum = 0usize;
            for _ in 0..2000 {
                sum += f(&decl, n, &streams).len();
            }
            eprintln!("repack {name}: {:.0} ns a call [{sum}]", t.elapsed().as_secs_f64() * 1e9 / 2000.0);
        }
    }
}
