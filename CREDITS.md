# Credits

This project exists because the Raven Shield community has kept the game alive for more than 20 years. Huge thanks to everyone below. Their tools, research, mods, and servers made this possible.

## The original game
- **Red Storm Entertainment and Ubisoft** (Montréal, Casablanca) made *Tom Clancy's Rainbow Six 3: Raven Shield*, *Athena Sword*, and *Iron Wrath*.
- This project is unaffiliated and ships no game files. You need your own copy (Steam: *Rainbow Six 3 Gold*). All trademarks belong to their owners.

## Community projects we build on or learn from
- **OpenRVS** ([OpenRVS-devs](https://github.com/OpenRVS-devs/OpenRVS)) keeps online play alive with community servers. Our planned server list will follow its design.
- **EnhancedRS3** ([Joshhhuaaa](https://github.com/Joshhhuaaa/EnhancedRS3)) supplies widescreen, raw input, AA, EAX, and crash fixes. It is the feature baseline our client builds in natively.
- **UELib / UE Explorer** ([EliotVU](https://github.com/EliotVU/Unreal-Library)) is the Unreal package library with Raven Shield support, and our format reference and cross-check.
- **raven-shield-cpp-headers** and **UnrealScript docs** ([tupo2](https://github.com/tupo2)) are the 1.60 class layouts.
- **raven-shield-2020**, **openrvs-registry**, and **openrvs-stats** ([willroberts](https://github.com/willroberts)) are community guides and the server registry.
- **R6GameService patcher** (chriswak) removes the Ubi.com hangs.
- **Twi** made SupplyDrops, Advanced Team Commands, new game types, the tango AI, and the Iron Wrath manual installer. Our command mod answers the console commands of Twi's *Advanced Console Commands* manual under the same names, and the unfinished **Project VI** gave us ideas for future game modes.
- **DSOAL** ([kcat](https://github.com/kcat/dsoal), LGPL-2.1) implements DirectSound, DirectSound3D and EAX on OpenAL Soft. It was our behaviour reference for the `dsound` layer.
- **Unreal II recompiled** (MIT) showed how a 2003 Unreal engine game can be run from its x86 code. Its performance reports informed our register-cache, call and x87 work.
- **blueq** made the *Rainbow Six 3 Community Edition* pack and the all-in-one guide. That pack is our mod-compatibility test.
- **Tactical Gaming Network** ([tactical-gaming.net](https://tactical-gaming.net)) is the community Discord where Raven Shield players, modders, and server hosts gather. It is the home of the Community Edition pack.
- **furrycat** wrote the *Map Build Converter* / `rsmkcompat` (2003), which documented the Raven Shield package build-version field.
- **[rvs.go2.rip](https://rvs.go2.rip/maps)** is a community archive of custom Raven Shield maps.
- **Elite Counter-Terror** and the **Ravenshield modding notes** ([R0NIN-6 / ac11b](https://github.com/R0NIN-6/Ravenshield_EliteCT)) document the squad AI mod, file types, templates, and tick behavior. Our companion patch (`mods-src/ect-fix/`) makes ECT run better here; its two stubs declare ECT's class and function names so the compiler can resolve them.
- **[ALLR6](https://allr6.com/discuss/viewforum.php?id=8)** runs community servers and a modding forum.
- **juguLator01, ac11b, Apkin, Legacy Tactical, dm610 (R6OTS), BRAGme, Crazy Jake, Jo92, ATS clan**, and every mapper, skinner, and server host who kept the game going.

## Third-party pieces in this repository
- **SMAA** (Jorge Jimenez, Jose I. Echevarria, Belen Masia, Fernando Navarro, Diego Gutierrez; [iryoku/smaa](https://github.com/iryoku/smaa), MIT). Our antialiasing pass (`crates/d3d8/src/gpu/smaa.wgsl`) is a WGSL port of their `SMAA.hlsl`, and `smaa_area.bin` and `smaa_search.bin` next to it are their precomputed lookup tables. The license is in `crates/d3d8/src/gpu/SMAA-LICENSE.txt`. EnhancedRS3's SMAA set the settings we use.
- **EnhancedRS3** ([Joshhhuaaa](https://github.com/Joshhhuaaa/EnhancedRS3), MIT). Our widescreen HUD (`crates/rs3-launch/src/hudwide/`), the scaling of the hip reticle with the HUD (`crates/rs3-launch/src/reticle.rs`) and the 4:3 confinement of the optic overlays and the night-vision cone (`crates/rs3-launch/src/center_optics.rs`) are a Rust port of its `hud_widescreen.cpp`: the anchor regions, the HUD scale formula, the edge split, the font pick and the overlay confinement are EnhancedRS3's. The HUD size setting, the ultrawide area, aspects narrower than 4:3 and labels that break only at spaces are ours. The license is in `crates/rs3-launch/src/hudwide/EnhancedRS3-LICENSE.txt`. The menus of a mission at the screen's size (`crates/rs3-launch/src/hudwide/hooks/menus.rs`) follow its `menu_resolution.cpp`. The look and menu mouse multipliers, the zoom ramp (`zoomramp.rs`), the crosshair-while-zoomed rule (`reticle.rs`) and the own-shadow fix (`ownshadow.rs`) are ports of its `raw_input.cpp`, `zoom_ramp.cpp`, `hud_widescreen.cpp` and `own_shadow.cpp`. The shadow resolution hook and its blur maths (`shadowres.rs`, the blur op in `crates/d3d8/src/gpu/mod.rs`) port its `shadow_resolution.cpp`; our MSAA follows the pitfalls its `msaa.cpp` documents (render targets, locks). The native render size (`nativesize.rs`), the side-button key names (`keynames.rs`), the spark timer reset (`sparks.rs`) and `fps_limit = auto` port its `display_mode.cpp`, `localization.cpp`, `spark_throttle.cpp` and `fps_limit.cpp`. Its bundled DSOAL is the behaviour reference for our EAX 3 reverb (`crates/dsound/src/reverb.rs`), which is our own code.
- **Noto Sans** (The Noto Project Authors, [notofonts/latin-greek-cyrillic](https://github.com/notofonts/latin-greek-cyrillic), SIL Open Font License 1.1). The FPS counter's digits and letters (`crates/rs3-launch/src/devenv/counter-glyphs.bin`) are drawn from Noto Sans Regular by `tools/gen-counter-glyphs.py`. The license is in `crates/rs3-launch/src/devenv/NotoSans-LICENSE.txt`.

## Dependencies
This project's own code is GPL-3.0-or-later. It builds on open-source Rust crates, all but those of Slint (see below) under permissive licences (MIT, Apache-2.0, BSD, BSL-1.0, Zlib, ISC, Unlicense, Unicode, CDLA-Permissive, or a choice among them): among them **wgpu** and **naga** (gfx-rs), **winit**, **cpal**, **Cranelift** and **regalloc2** (Bytecode Alliance, Apache-2.0 with LLVM exception), **iced-x86**, **serde**, **clap**, **png**, **flate2**, **font8x8**, **SDL3** (zlib; optional, for the Steam Controller) and the crates beneath them. Their licences are in `Cargo.lock`'s crates and listed by `cargo metadata`; a release download holds their texts in `THIRD-PARTY-LICENSES.txt`.

The launcher's window (`open-r63`) is made with **Slint** ([slint.dev](https://slint.dev), SixtyFPS GmbH). Of the licences that Slint offers we use the GNU General Public License, version 3 only, so the `open-r63` program as a whole is under version 3 of the GPL. Its letters are the **Liberation Sans** fonts (Google Corporation and Red Hat, Inc.; SIL Open Font License 1.1, in `crates/rs3-launcher/fonts/LICENSE`).

## Inspiration for the approach
- **SWAT 4 and its community mods** (SEF, FR:TE) inspired the numbered command list and the breaching orders.
- **SurrealEngine** ([dpjudas](https://github.com/dpjudas/SurrealEngine)) reimplements an Unreal engine and runs the original script bytecode.
- **IW4L** ([vladtrc](https://github.com/vladtrc/iw4L)) is a Rust runtime that loads a game from the player's own install.
- **rust-anything** ([erkamyaman](https://github.com/erkamyaman/rust-anything)) taught us the record-then-replay method for proving a rewrite.

Missing someone? Open an issue. We'll add them.
