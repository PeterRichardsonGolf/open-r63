# Shadow resolution and MSAA (EnhancedRS3 parity, group 2)

Notes for the MSAA and shadow-resolution work. Build 412 `Engine.dll`
(base 0x10300000), checked 2026-12-05; layouts from the 1.60 headers
(`EngineClasses.h:3214-3238` in the 1.60 C++ class headers).

## Pawn shadow texture

- `UShadowBitmapMaterial::UShadowBitmapMaterial()` is exported (RVA 0x9590). `StaticAllocateObject` copies
  class defaults before the constructor runs, so values written after the constructor returns stick
  (EnhancedRS3 `shadow_resolution.cpp`, MIT).
- `UBitmapMaterial` fields after `URenderedMaterial`: `Format`, `UClampMode`, `VClampMode`, `UBits`,
  `VBits` (bytes), then `USize`, `VSize`, `UClamp`, `VClamp` (ints). EnhancedRS3's offsets: `UBits` 0x5b,
  `VBits` 0x5c, `USize` 0x60, `VSize` 0x64, `UClamp` 0x68, `VClamp` 0x6c; the header's order agrees. The
  engine sizes both the render target and the projector's footprint from these, so all six change
  together. Stock is 128 (bits 7).
- `UShadowBitmapMaterial::Get(double, UViewport*)` (RVA 0x12e6e0) renders the pawn into the target and runs
  the stock blur. The byte run EnhancedRS3 hooks (the stock blur's `Flush`, then the next call) is unique at
  RVA 0x12ef03; its hook point is RVA 0x12ef0e (just after the `Flush` call), with the viewport's render
  interface at `[ebp-0x34]`. At that point the stock blur's temporary target is bound as texture 0 and the
  shadow's own target as render target 0.
- The same `Get` is the function our `RS3_SHADOW_ABLATE=get` stub replaces
  (`crates/rs3-launch/src/hle/shadowprobe.rs`), so build-412 checks for it exist.
- EnhancedRS3's extra blur: a separable Gaussian (two passes through the temporary target), sized so the
  shadow's softness on the ground stays stock at 128 and 256 and shrinks to a quarter by 2048 when
  `ShadowDetail = 1`: softness = min(1, (256 / size)^(2/3)); added variance = 1.25 * ((size / 128 *
  softness)^2 - 1) texels^2; taps = ceil(1.5 * sigma) pairs (at most 255). Then the target's one-texel
  border is filled white, because the projector clamps its UVs and would smear edge texels across every
  receiver it does not clip.
- Our renderer: the engine's stock blur reaches us as ordinary D3D8 draws into render-target textures
  (`Op::Target`, `crates/d3d8/src/gpu/mod.rs:60-66`); texture targets already get a depth buffer of their
  own size (`target_depth`, mod.rs:132, 679-715). Nothing of ours knows that a target is a shadow; the
  hook above is where that is known.
- Memory: every shadow-casting pawn has its own material. At 2048 one RGBA8 target is 16 MiB (plus the
  temporary), so 20 pawns is about 320 MiB of targets. At 512 it is 1 MiB each. To be measured
  (`allocated_bytes`), not assumed.

## MSAA in our renderer

- Every frame renders into an offscreen RGBA8 colour target and a `Depth24PlusStencil8` depth target at the
  back-buffer size, both `sample_count: 1` (`targets()`, mod.rs:447-483); `present` copies to the window,
  `read_back`/`read_back_rect` read it (hit tests, screenshots), `write_back_buffer` writes CPU pixels into
  it (movies), `run_smaa` post-processes it.
- `CheckDeviceMultiSampleType` is answered (`crates/d3d8/src/objects.rs:202`); the game's present
  parameters are not changed by us.
- What EnhancedRS3 had to work around under D3D9 does not all apply: (1) the game's lockable COPY swap
  chain refuses multisampling; ours is a host target, so the game's parameters can stay as they are. (2)
  Render-target textures paired with a multisampled auto depth buffer lose their draws (night vision);
  ours give texture targets their own depth already. (3) A back-buffer lock must read resolved pixels; ours
  must resolve before `read_back_rect` (hit tests, F12 shots) and before SMAA and the present copy.
