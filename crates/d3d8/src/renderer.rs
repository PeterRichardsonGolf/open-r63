//! What the D3D8 layer asks of a renderer, and a renderer that only records.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::mpsc::Sender;

use crate::state::StateKey;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// A texture as created by the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexDesc {
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    /// `D3DFORMAT`.
    pub format: u32,
}

/// The level number of `level` of a cube texture's `face`: the face in the high 16 bits.
pub const fn face_level(face: u32, level: u32) -> u32 {
    (face << 16) | level
}

/// Column-major 4x4 matrix as D3D stores it (row vectors, `v * M`).
pub type Matrix = [f32; 16];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transforms {
    pub world: Matrix,
    pub view: Matrix,
    pub projection: Matrix,
    /// `D3DTS_TEXTURE0..7`, applied per `D3DTSS_TEXTURETRANSFORMFLAGS`.
    pub texture: [Matrix; 8],
}

pub const IDENTITY: Matrix = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

impl Default for Transforms {
    fn default() -> Self {
        Self {
            world: IDENTITY,
            view: IDENTITY,
            projection: IDENTITY,
            texture: [IDENTITY; 8],
        }
    }
}

/// `D3DVIEWPORT8`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Viewport {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub min_z: f32,
    pub max_z: f32,
}

/// `D3DMATERIAL8` (colours as RGBA floats).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Material {
    pub diffuse: [f32; 4],
    pub ambient: [f32; 4],
    pub specular: [f32; 4],
    pub emissive: [f32; 4],
    pub power: f32,
}

/// `D3DLIGHT8`: `kind` 1 point, 2 spot, 3 directional (world space, as the game set it).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Light {
    pub kind: u32,
    pub diffuse: [f32; 4],
    pub specular: [f32; 4],
    pub ambient: [f32; 4],
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub range: f32,
    pub falloff: f32,
    pub attenuation: [f32; 3],
    pub theta: f32,
    pub phi: f32,
}

/// The fixed-function lighting inputs of a draw: the enabled lights in index order, the
/// material and the global ambient colour (`D3DRS_AMBIENT`, RGBA floats).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lighting {
    pub ambient: [f32; 4],
    pub material: Material,
    pub lights: Vec<Light>,
}

/// One draw, with everything needed to render it independently.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawCall {
    pub state: StateKey,
    /// `D3DPRIMITIVETYPE`.
    pub prim: u32,
    pub fvf: u32,
    pub stride: u32,
    pub vertices: Vec<u8>,
    pub indices: Option<Vec<u16>>,
    /// Geometry already on the GPU ([`Renderer::caches_geometry`]): when set, `vertices` and
    /// `indices` are empty and the draw reads these buffers instead.
    pub cached: Option<Cached>,
    /// Texture ids per stage.
    pub textures: [Option<u32>; 8],
    pub transforms: Transforms,
    pub lighting: Lighting,
    pub viewport: Viewport,
    /// `D3DRS_TEXTUREFACTOR` and the alpha reference, used as shader constants.
    pub tfactor: u32,
    pub alpha_ref: u32,
}

/// An indexed triangle-list draw from GPU-resident buffers
/// ([`Renderer::cache_buffer`]/[`Renderer::cache_write`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cached {
    /// Vertex buffer key (vertices in the draw's layout, vertex `i` at `i * stride`).
    pub vertices: u64,
    /// Index buffer key.
    pub indices: u64,
    pub first_index: u32,
    pub index_count: u32,
    /// Added to every index.
    pub base_vertex: i32,
    /// 32-bit indices (else 16-bit).
    pub index32: bool,
    /// The bytes of each buffer the draw reads (a later write to them must not reach it).
    pub vertex_bytes: std::ops::Range<u64>,
    pub index_bytes: std::ops::Range<u64>,
}

/// An RGBA8 image (screenshots).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// `rect` of `img` (None when it does not fit inside).
pub fn crop(img: &Image, rect: Rect) -> Option<Image> {
    if rect.x.checked_add(rect.w)? > img.w || rect.y.checked_add(rect.h)? > img.h {
        return None;
    }
    let mut rgba = Vec::with_capacity((4 * rect.w * rect.h) as usize);
    for y in rect.y..rect.y + rect.h {
        let at = ((y * img.w + rect.x) * 4) as usize;
        rgba.extend_from_slice(&img.rgba[at..at + (4 * rect.w) as usize]);
    }
    Some(Image {
        w: rect.w,
        h: rect.h,
        rgba,
    })
}

/// Hit-test atlas tiles of 8x8 pixels, side by side in rows of [`HIT_ATLAS_SIDE`] / 8.
pub const HIT_TILES: u32 = 4096;
/// The hit-test atlas's width and height in pixels.
pub const HIT_ATLAS_SIDE: u32 = 512;

/// Top-left pixel of hit atlas tile `k`.
pub fn hit_tile_origin(k: u32) -> (u32, u32) {
    let per_row = HIT_ATLAS_SIDE / 8;
    ((k % per_row) * 8, (k / per_row) * 8)
}

/// The image of [`Renderer::read_back_later`], still to be copied out of the renderer's memory:
/// call it on a thread that has the time. None when the memory cannot be read.
pub type LateImage = Box<dyn FnOnce() -> Option<Image> + Send>;

pub trait Renderer {
    fn resize(&mut self, w: u32, h: u32);
    /// Shows frames in the game's window from now on (called when the device is created, once
    /// the game has made its window). Renderers without a screen ignore it.
    /// The host window's real size: presents scale the back buffer into it (aspect kept).
    fn set_output_size(&mut self, _w: u32, _h: u32) {}
    fn attach_window(
        &mut self,
        _window: raw_window_handle::RawWindowHandle,
        _display: Option<raw_window_handle::RawDisplayHandle>,
    ) -> Result<(), String> {
        Ok(())
    }
    /// The wgpu instance this renderer makes window surfaces with. A renderer driven from
    /// another thread ([`crate::ThreadedRenderer`]) makes the surface with it on the window's
    /// thread (a Metal surface can only be made on the main thread) and hands it over with
    /// [`Renderer::attach_surface`] instead of calling `attach_window`. `None`: `attach_window`
    /// may run on any thread.
    fn surface_instance(&self) -> Option<wgpu::Instance> {
        None
    }
    /// `attach_window` with the window's surface already made (see
    /// [`Renderer::surface_instance`]).
    fn attach_surface(&mut self, _surface: wgpu::Surface<'static>) -> Result<(), String> {
        Ok(())
    }
    fn create_texture(&mut self, id: u32, desc: TexDesc);
    /// A cube texture: six square faces in `D3DCUBEMAP_FACES` order, each with `desc`'s levels.
    /// Everywhere a level is named (`upload`, `set_target`), a face's level is [`face_level`].
    fn create_cube_texture(&mut self, _id: u32, _desc: TexDesc) {}
    /// Tightly packed rows (`pitch` bytes each) covering `rect` of `level`.
    fn upload(&mut self, id: u32, level: u32, rect: Rect, pitch: u32, bytes: &[u8]);
    /// Pixels the game wrote into the locked back buffer (Bink video frames): tightly packed
    /// rows (`pitch` bytes each) of `format` covering `rect`. Earlier draws land first.
    fn write_back_buffer(&mut self, _format: u32, _rect: Rect, _pitch: u32, _bytes: &[u8]) {}
    /// A video frame of `size` pixels in `format`, tightly packed, drawn into `to` of the back buffer at
    /// that size, on black when it is `alone` in the picture. Earlier draws land first.
    fn video_frame(&mut self, _format: u32, _size: (u32, u32), _bytes: &[u8], _to: Rect, _alone: bool) {}
    fn destroy(&mut self, id: u32);
    fn clear(&mut self, flags: u32, color: u32, z: f32, stencil: u32);
    fn draw(&mut self, call: DrawCall);
    /// Ends the frame; `visible` is false while the window is minimized (finish the frame,
    /// show nothing).
    fn present(&mut self, visible: bool);
    fn read_back(&mut self) -> Option<Image>;
    /// Whether [`Renderer::read_back_later`] works.
    fn reads_back_later(&self) -> bool {
        false
    }
    /// [`Renderer::read_back`] of what is drawn so far, without a wait for the GPU: the reply
    /// comes at one of the next presents. A failed one drops `reply` unused.
    fn read_back_later(&mut self, _reply: Sender<LateImage>) {}
    /// `rect` of the back buffer as drawn so far (every earlier draw, clear and back buffer
    /// write included), as RGBA8; None when the renderer keeps no pixels. A back buffer lock
    /// reads it so the game sees what was rendered (D3DDrv's hit testing reads its pixels back).
    fn read_back_rect(&mut self, rect: Rect) -> Option<Image> {
        let img = self.read_back()?;
        crop(&img, rect)
    }
    /// A host panel (the dev overlay) drawn over the game's image in the window, centred at the
    /// top, at one window pixel per image pixel, until replaced or cleared (`None`). Never part of
    /// `read_back`. The host's panels are drawn in this order: the overlay, the FPS counter
    /// ([`Renderer::set_counter`]), the wheel ([`Renderer::set_wheel`]), the card
    /// ([`Renderer::set_card`]).
    /// Renderers without a window ignore it.
    fn set_overlay(&mut self, _img: Option<&Image>) {}
    /// The game's gamma ramp (`SetGammaRamp`): red, green and blue tables of 256 16-bit
    /// entries, applied when the frame is shown; `None` is the straight ramp. Screenshots
    /// ([`Renderer::read_back`]) are not affected. Renderers without a window ignore it.
    fn set_gamma_ramp(&mut self, _ramp: Option<Box<[u16; 768]>>) {}
    /// The host panel of the pad's command wheel with its top-left corner at window pixel (`x`,
    /// `y`), drawn over the overlay and the counter; `None` clears it. Never part of `read_back`.
    fn set_wheel(&mut self, _img: Option<&Image>, _x: u32, _y: u32) {}
    /// The host panel of a TEST RUN's card with its top-left corner at window pixel (`x`, `y`),
    /// drawn over all the others; `None` clears it. Never part of `read_back`.
    fn set_card(&mut self, _img: Option<&Image>, _x: u32, _y: u32) {}
    /// The small FPS counter with its top-left corner at window pixel (`x`, `y`), drawn over the
    /// overlay and under the wheel and the card; `None` clears it. Never part of `read_back`.
    fn set_counter(&mut self, _img: Option<&Image>, _x: u32, _y: u32) {}
    /// Where draws and clears go from now on: a texture's level (`D3DUSAGE_RENDERTARGET`
    /// textures, through `GetSurfaceLevel` + `SetRenderTarget`), or `None` for the back buffer.
    fn set_target(&mut self, _target: Option<(u32, u32)>) {}
    /// A separable Gaussian on texture level `dst` through the texture `tmp` (horizontal into
    /// `tmp`, vertical back), with `dst`'s one-texel border set white: the pawn shadow's extra
    /// blur (`shadow_resolution`). `pairs` bilinear texel pairs each side; weights
    /// `exp2(falloff * d * d)` for a texel `d` away. In draw order. Renderers without a GPU ignore it.
    fn blur_target(&mut self, _dst: (u32, u32), _tmp: u32, _pairs: u32, _falloff: f32) {}
    /// Hit-test batching (D3DDrv's `PushHit`/`PopHit`, `docs/re/planning-click-notes.md`):
    /// whether the `hit_*` calls below work. Renderers without GPU pixels say no.
    fn hit_batching(&self) -> bool {
        false
    }
    /// Copies `rect` (at most 8x8) of the back buffer into the one save slot, after every
    /// earlier draw, clear and back buffer write.
    fn hit_save(&mut self, _rect: Rect) {}
    /// Copies the save slot back over `rect` of the back buffer, in draw order.
    fn hit_restore(&mut self, _rect: Rect) {}
    /// Copies `rect` (at most 8x8) of the back buffer into atlas tile `tile` (below
    /// [`HIT_TILES`]), in draw order, without reading anything back.
    fn hit_tile(&mut self, _tile: u32, _rect: Rect) {}
    /// Reads tiles `0..n` back at once: `n` blocks of 8x8 RGBA8 pixels (rows of 8), each
    /// copied box in its block's top-left corner. None when the renderer keeps no pixels.
    fn hit_tiles(&mut self, _n: u32) -> Option<Vec<u8>> {
        None
    }
    /// Whether draws may use GPU-resident geometry ([`DrawCall::cached`]).
    fn caches_geometry(&self) -> bool {
        false
    }
    /// Creates GPU buffer `key` of `size` bytes (`index`: an index buffer), replacing one with
    /// that key.
    fn cache_buffer(&mut self, _key: u64, _size: u64, _index: bool) {}
    /// Writes `bytes` (a multiple of 4, at a multiple of 4) into buffer `key`. Draws already
    /// given to [`Renderer::draw`] still see the old bytes.
    fn cache_write(&mut self, _key: u64, _offset: u64, _bytes: &[u8]) {}
    fn cache_drop(&mut self, _key: u64) {}
    /// Debug: the current contents of cached buffer `key` (after submitting pending work).
    fn cache_read(&mut self, _key: u64) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Upload {
    pub id: u32,
    pub level: u32,
    pub rect: Rect,
    pub pitch: u32,
    pub bytes: Vec<u8>,
}

/// A [`Renderer::write_back_buffer`] call.
#[derive(Debug, Clone, PartialEq)]
pub struct BackWrite {
    pub format: u32,
    pub rect: Rect,
    pub pitch: u32,
    pub bytes: Vec<u8>,
}

/// What a [`NullRenderer`] saw.
#[derive(Debug, Default)]
pub struct NullLog {
    pub size: (u32, u32),
    pub textures: Vec<(u32, TexDesc)>,
    pub cubes: Vec<(u32, TexDesc)>,
    pub uploads: VecDeque<Upload>,
    pub back_writes: VecDeque<BackWrite>,
    pub destroyed: Vec<u32>,
    pub clears: Vec<(u32, u32, f32, u32)>,
    pub draws: VecDeque<DrawCall>,
    pub presents: u64,
    /// Presents made while the window was minimized.
    pub hidden_presents: u64,
    /// Keep only the most recent draws (bounded memory for long runs).
    pub keep_draws: usize,
    /// Every render-target change ([`Renderer::set_target`]).
    pub targets: Vec<Option<(u32, u32)>>,
    /// The gamma ramp in force, and how many times the game set one.
    pub gamma: Option<Box<[u16; 768]>>,
    pub gamma_sets: u32,
    /// How many times each host panel was set or cleared.
    pub overlay_sets: u32,
    pub wheel_sets: u32,
    pub card_sets: u32,
    pub counter_sets: u32,
}

/// Records everything and draws nothing.
pub struct NullRenderer {
    log: Rc<RefCell<NullLog>>,
}

impl NullRenderer {
    pub fn new() -> (Self, Rc<RefCell<NullLog>>) {
        let log = Rc::new(RefCell::new(NullLog {
            keep_draws: 4096,
            ..NullLog::default()
        }));
        (Self { log: log.clone() }, log)
    }
}

impl Renderer for NullRenderer {
    fn resize(&mut self, w: u32, h: u32) {
        self.log.borrow_mut().size = (w, h);
    }
    fn create_texture(&mut self, id: u32, desc: TexDesc) {
        self.log.borrow_mut().textures.push((id, desc));
    }
    fn create_cube_texture(&mut self, id: u32, desc: TexDesc) {
        self.log.borrow_mut().cubes.push((id, desc));
    }
    fn upload(&mut self, id: u32, level: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        let mut log = self.log.borrow_mut();
        if log.uploads.len() >= 1024 {
            log.uploads.pop_front();
        }
        log.uploads.push_back(Upload {
            id,
            level,
            rect,
            pitch,
            bytes: bytes.to_vec(),
        });
    }
    fn write_back_buffer(&mut self, format: u32, rect: Rect, pitch: u32, bytes: &[u8]) {
        let mut log = self.log.borrow_mut();
        if log.back_writes.len() >= 64 {
            log.back_writes.pop_front();
        }
        log.back_writes.push_back(BackWrite {
            format,
            rect,
            pitch,
            bytes: bytes.to_vec(),
        });
    }
    fn destroy(&mut self, id: u32) {
        self.log.borrow_mut().destroyed.push(id);
    }
    fn clear(&mut self, flags: u32, color: u32, z: f32, stencil: u32) {
        self.log
            .borrow_mut()
            .clears
            .push((flags, color, z, stencil));
    }
    fn draw(&mut self, call: DrawCall) {
        let mut log = self.log.borrow_mut();
        if log.draws.len() >= log.keep_draws {
            log.draws.pop_front();
        }
        log.draws.push_back(call);
    }
    fn present(&mut self, visible: bool) {
        let mut l = self.log.borrow_mut();
        l.presents += 1;
        if !visible {
            l.hidden_presents += 1;
        }
    }
    fn read_back(&mut self) -> Option<Image> {
        None
    }
    fn set_target(&mut self, target: Option<(u32, u32)>) {
        self.log.borrow_mut().targets.push(target);
    }
    fn set_overlay(&mut self, _img: Option<&Image>) {
        self.log.borrow_mut().overlay_sets += 1;
    }
    fn set_wheel(&mut self, _img: Option<&Image>, _x: u32, _y: u32) {
        self.log.borrow_mut().wheel_sets += 1;
    }
    fn set_card(&mut self, _img: Option<&Image>, _x: u32, _y: u32) {
        self.log.borrow_mut().card_sets += 1;
    }
    fn set_counter(&mut self, _img: Option<&Image>, _x: u32, _y: u32) {
        self.log.borrow_mut().counter_sets += 1;
    }
    fn set_gamma_ramp(&mut self, ramp: Option<Box<[u16; 768]>>) {
        let mut l = self.log.borrow_mut();
        l.gamma = ramp;
        l.gamma_sets += 1;
    }
}
