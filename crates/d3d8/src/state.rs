//! Render and texture-stage state, the FVF, and the hashable state key a draw carries.

/// Render states the shader and pipeline depend on (`D3DRENDERSTATETYPE`).
pub const RS_KEY: [u32; 25] = [
    7,   // ZENABLE
    8,   // FILLMODE
    9,   // SHADEMODE
    14,  // ZWRITEENABLE
    15,  // ALPHATESTENABLE
    19,  // SRCBLEND
    20,  // DESTBLEND
    22,  // CULLMODE
    23,  // ZFUNC
    25,  // ALPHAFUNC
    27,  // ALPHABLENDENABLE
    28,  // FOGENABLE
    29,  // SPECULARENABLE
    35,  // FOGTABLEMODE
    137, // LIGHTING
    141, // COLORVERTEX
    142, // LOCALVIEWER
    146, // SPECULARMATERIALSOURCE
    147, // AMBIENTMATERIALSOURCE
    148, // EMISSIVEMATERIALSOURCE
    140, // FOGVERTEXMODE
    145, // DIFFUSEMATERIALSOURCE
    168, // COLORWRITEENABLE
    171, // BLENDOP
    47,  // ZBIAS
];

/// Texture-stage states the shader depends on (`D3DTEXTURESTAGESTATETYPE`).
pub const TSS_KEY: [u32; 17] = [
    1,  // COLOROP
    2,  // COLORARG1
    3,  // COLORARG2
    4,  // ALPHAOP
    5,  // ALPHAARG1
    6,  // ALPHAARG2
    11, // TEXCOORDINDEX
    13, // ADDRESSU
    14, // ADDRESSV
    16, // MAGFILTER
    17, // MINFILTER
    18, // MIPFILTER
    21, // MAXANISOTROPY
    24, // TEXTURETRANSFORMFLAGS
    26, // COLORARG0
    27, // ALPHAARG0
    28, // RESULTARG
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StateKey {
    pub rs: [u32; RS_KEY.len()],
    pub tss: [[u32; TSS_KEY.len()]; 8],
    pub fvf: u32,
    /// Which stages have a texture bound.
    pub bound: u8,
    /// Which of those stages hold a cube texture (sampled by direction, not by (u, v)).
    pub cube: u8,
    /// The enabled lights' types (1 point, 2 spot, 3 directional), two bits each, first light in
    /// the low bits, in the order the shader's light array holds them.
    pub lights: u32,
    /// The bound pixel shader's token stream (`SetPixelShader`), if any. It replaces the
    /// texture-stage cascade when it can be translated.
    pub ps: Option<std::sync::Arc<[u32]>>,
}

impl StateKey {
    pub fn from_state(rs: &[u32; 256], tss: &[[u32; 32]; 8], fvf: u32, bound: u8) -> Self {
        Self {
            rs: RS_KEY.map(|s| rs[s as usize]),
            tss: std::array::from_fn(|i| TSS_KEY.map(|t| tss[i][t as usize])),
            fvf,
            bound,
            cube: 0,
            lights: 0,
            ps: None,
        }
    }

    /// The key with cube textures on these stages (see [`StateKey::cube`]).
    pub fn with_cube(mut self, stages: u8) -> Self {
        self.cube = stages & self.bound;
        self
    }

    /// The key with these light types (see [`StateKey::lights`]).
    pub fn with_lights(mut self, kinds: impl IntoIterator<Item = u32>) -> Self {
        self.lights = Self::light_bits(kinds);
        self
    }

    /// [`StateKey::lights`] for these light types.
    pub fn light_bits(kinds: impl IntoIterator<Item = u32>) -> u32 {
        kinds
            .into_iter()
            .take(8)
            .enumerate()
            .fold(0, |k, (i, t)| k | ((t & 3) << (2 * i)))
    }

    /// The light types, in order.
    pub fn light_kinds(&self) -> Vec<u32> {
        (0..8)
            .map(|i| (self.lights >> (2 * i)) & 3)
            .take_while(|&k| k != 0)
            .collect()
    }

    /// The same state with a pixel shader bound.
    pub fn with_ps(mut self, ps: Option<std::sync::Arc<[u32]>>) -> Self {
        self.ps = ps;
        self
    }

    /// A render state in the key.
    pub fn render(&self, state: u32) -> Option<u32> {
        RS_KEY.iter().position(|&s| s == state).map(|i| self.rs[i])
    }

    /// A texture-stage state in the key.
    pub fn stage(&self, stage: usize, state: u32) -> Option<u32> {
        let i = TSS_KEY.iter().position(|&s| s == state)?;
        Some(self.tss.get(stage)?[i])
    }
}

/// Render-state defaults (D3D8 documentation).
pub fn default_render_states() -> [u32; 256] {
    let mut rs = [0u32; 256];
    for (s, v) in [
        (7, 1),            // ZENABLE = D3DZB_TRUE (with auto depth)
        (8, 3),            // FILLMODE = SOLID
        (9, 2),            // SHADEMODE = GOURAUD
        (14, 1),           // ZWRITEENABLE
        (19, 2),           // SRCBLEND = ONE
        (20, 1),           // DESTBLEND = ZERO
        (22, 3),           // CULLMODE = CCW
        (23, 4),           // ZFUNC = LESSEQUAL
        (25, 8),           // ALPHAFUNC = ALWAYS
        (29, 0),           // SPECULARENABLE
        (60, 0xFFFF_FFFF), // TEXTUREFACTOR
        (137, 1),          // LIGHTING
        (139, 0),          // AMBIENT (black)
        (141, 1),          // COLORVERTEX
        (142, 1),          // LOCALVIEWER
        (145, 1),          // DIFFUSEMATERIALSOURCE = COLOR1
        (146, 2),          // SPECULARMATERIALSOURCE = COLOR2
        (147, 0),          // AMBIENTMATERIALSOURCE = MATERIAL
        (148, 0),          // EMISSIVEMATERIALSOURCE = MATERIAL
        (168, 0xF),        // COLORWRITEENABLE
        (171, 1),          // BLENDOP = ADD
    ] {
        rs[s] = v;
    }
    rs
}

/// Texture-stage defaults: stage 0 modulates texture by diffuse, the others are disabled.
pub fn default_stage_states() -> [[u32; 32]; 8] {
    std::array::from_fn(|i| {
        let mut t = [0u32; 32];
        t[1] = if i == 0 { 4 } else { 1 }; // COLOROP: MODULATE / DISABLE
        t[2] = 2; // COLORARG1 = TEXTURE
        t[3] = 1; // COLORARG2 = CURRENT
        t[4] = if i == 0 { 2 } else { 1 }; // ALPHAOP: SELECTARG1 / DISABLE
        t[5] = 2;
        t[6] = 1;
        t[11] = i as u32; // TEXCOORDINDEX
        t[26] = 1; // COLORARG0 = CURRENT
        t[27] = 1; // ALPHAARG0 = CURRENT
        t[28] = 1; // RESULTARG = CURRENT
        t[13] = 1; // ADDRESSU = WRAP
        t[14] = 1;
        t[16] = 1; // MAGFILTER = POINT
        t[17] = 1;
        t[18] = 0; // MIPFILTER = NONE
        t[21] = 1; // MAXANISOTROPY
        t
    })
}

/// Vertex count for `count` primitives of `prim` (`D3DPRIMITIVETYPE`).
pub fn vertex_count(prim: u32, count: u32) -> u32 {
    match prim {
        1 => count,         // POINTLIST
        2 => 2 * count,     // LINELIST
        3 => count + 1,     // LINESTRIP
        4 => 3 * count,     // TRIANGLELIST
        5 | 6 => count + 2, // TRIANGLESTRIP, TRIANGLEFAN
        _ => 0,
    }
}

/// Vertex size of an FVF.
pub fn fvf_stride(fvf: u32) -> u32 {
    let mut s = match fvf & 0xE {
        0x2 => 12, // XYZ
        0x4 => 16, // XYZRHW
        0x6 => 16, // XYZB1
        0x8 => 20, // XYZB2
        0xA => 24, // XYZB3
        0xC => 28, // XYZB4
        0xE => 32, // XYZB5
        _ => 0,
    };
    if fvf & 0x10 != 0 {
        s += 12; // NORMAL
    }
    if fvf & 0x20 != 0 {
        s += 4; // PSIZE
    }
    if fvf & 0x40 != 0 {
        s += 4; // DIFFUSE
    }
    if fvf & 0x80 != 0 {
        s += 4; // SPECULAR
    }
    let ntex = (fvf >> 8) & 0xF;
    for i in 0..ntex {
        // D3DFVF_TEXCOORDSIZEn: 0 = 2 floats, 1 = 3, 2 = 4, 3 = 1.
        s += match (fvf >> (16 + 2 * i)) & 3 {
            0 => 8,
            1 => 12,
            2 => 16,
            _ => 4,
        };
    }
    s
}
