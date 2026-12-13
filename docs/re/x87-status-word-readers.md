# x87 status-word readers in the game and pack DLLs

Background for the compare-and-branch fusion in the x86 JIT. Generated from a static disassembly of each PE file (nothing executed). Facts only: RVAs, counts, class names, bit masks.

## Method

- Every `fnstsw`/`fstsw` is a site. The stored value (register `ax`, or a memory slot) is followed forward for
  at most **N = 16 instructions** along the fall-through path and direct `jmp`s, through register copies,
  `and`-narrowing, constants set by `mov`/`xor`/`inc` (for `test bl,ah`), and `sahf` (flags CF=C0, PF=C2, ZF=C3,
  AF=top bit 0, SF=B) up to the jcc/setcc/cmov/adc/sbb that reads them. Calls clobber eax/ecx/edx; `ret` with
  eax live counts as `whole` only when nothing else read the value.
- Status-word bits: C0 = 0x0100, C1 = 0x0200, C2 = 0x0400, C3 = 0x4000, TOP = 0x3800, exceptions = low 8 bits
  (IE, DE, ZE, OE, UE, PE, SF, ES) = 0x00FF, busy B = 0x8000.
- Classes: `cond(<bits>)` (C0/C2/C3 only), `exceptions`, `c1`, `top`, `busy`, `whole` (stored to memory, pushed,
  returned, compared or tested unnarrowed), `unknown` (not decided within N, with the reason). A site that reads
  several kinds is shown joined by `+` (for example `c1+cond(C0|C3)`), and counts as non-cond.
- `fnstenv`/`fnsave`/`fxsave` sites are class `env`, listed per site.
- Hot judgement: a non-cond site is "hot" only if its function is in a named hot list
  (`HOT_NAMES` in the script: `ULevel::MultiLineCheck`, `FOctreeNode::Actor*LineCheck`,
  `FOctreeNode::ActorEncroachmentCheck`, `UModel::ConvexVolumeMultiCheck`, `AActor::LocalToWorld`,
  `FLevelSceneNode::FilterActor`, `FMatrix::Inverse`, `FMatrix::operator*`, `FMatrix::operator*=`,
  `FCoords::operator*=`, `FBox::TransformBy`, `FGlobalMath::CosFloat`, `FConvexVolume::BoxCheck`,
  `FConvexVolume::SphereCheck`, `FTempLineBatcher::Render`, and Core `sub_52c0`/`sub_5240`). Otherwise
  "not known hot": there is no function-level profile for the CRT, Bink, EAX, OpenAL or sound DLLs, so that
  label means unknown, not cold.
- Function names come from `data/functions-1.60.csv` (nearest function start at or below the RVA; `sub_<rva>` is
  unnamed). The CE pack DLLs that are byte-identical to the stock copy are skipped; the others have no
  function names here.
- Limits: linear-sweep disassembly (a data byte pair `df e0` inside code would count as a site), no
  inter-procedural tracking (a value stored and re-read in another function is `whole`), the first 24 instructions
  before a site are scanned for constant registers without knowing block boundaries.

## Headlines

- Stock `system/*.dll`: 6,226 `fnstsw` sites; **6,064 cond-only, 162 non-cond**; 36 env sites as decoded, 24 real (the 12 IpDrv `fnsave` are a misdecoded jump table).
- **Engine.dll 3,725 / Core.dll 308 / D3DDrv.dll 38 / R6Engine.dll 464 / R6Game.dll 22 / R6GameService.dll 20 /
  R6Weapons.dll 26 / Editor.dll 156 / Fire.dll 3 / IpDrv.dll 7 / Window.dll, WinDrv.dll, vorbis*.dll, DareAudio*.dll:
  all cond-only.** The engine and game code read only C0/C2/C3, by `test ah,imm` or `sahf`+jcc. No site in these
  DLLs reads exception, C1 or TOP bits, and none stores the word to memory. They do not execute `fnsave`/`fnstenv` either, except the IpDrv `fnsave` sites, which are misdecoded data (see the env paragraph).
- All 162 non-cond sites are in statically linked C runtime and third-party code: `msvcr71.dll`, `MSVCRT.dll`,
  `MFC71.dll`, `binkw32.dll`, `eax.dll`, `OpenAL32.dll`, `SNDDSound3DDLL_ret.dll`,
  `SNDDSound3DDLL_VSR.dll`. The recurring patterns are the CRT's `_adj_fdiv_m*` (8 `top` sites: stack-empty
  check), `_statusfp`/`_clearfp`/`_control87` (`whole`, `exceptions`), and `fmod`/`pow`-class routines
  (`c1+cond(C0|C3)`). None is in a function on a named hot list: **0 hot non-cond sites**.
- CE pack: DLLs byte-identical to stock are skipped (Engine, Core, D3DDrv, R6Engine, R6Game, R6Weapons, and the
  rest of the stock set; `MP2Game.dll` is one file, identical in `system/` and in the four `Mods/*/System/` copies, counted once). New
  code with sites: `R6DeathCam_DARE.dll`, `R6GameService.dll` (cond-only), `MP2Game.dll` (cond-only),
  `EnhancedRS3.asi`, the proxies `d3d8.dll`/`dinput8.dll`/`winmm.dll`/`wsock32.dll`/`dsoal-aldrv.dll`, and
  `D3DImm.dll`/`DDraw.dll` (their disassembly is mostly junk: packed or obfuscated, so those counts are
  not reliable). `R6HitMarker`, `R6IntelTask`, `R6MenuSong_DARE`, `R6ModernMenus`, `R6ZombieExpedition`,
  `R6ArcadeAudio`, `R6ActiveRagdoll.asi`, `R6TeammateCollision.asi` and `dsound.dll` have no `fnstsw`.

## Env sites (fnsave / fnstenv / fxsave)

36 stock sites as decoded, 24 real: IpDrv 12 (misdecoded, 0 real), binkw32 4, eax 5, MFC71 1, msvcr71 3, MSVCRT 3, SNDDSound3DDLL_ret 4, SNDDSound3DDLL_VSR 4 (the CE pack adds 94 more, see its section; many of those in packed D3DImm/DDraw are unreliable).
**IpDrv 12 `fnsave` sites (RVA de0d to de8d): misdecoded.** The bytes there are a table of 32-bit absolute
pointers into the same `.text` section (each entry a 0x1070ddxx address, 4 bytes apart; the upper three bytes of such an address happen to decode as an `fnsave` with a memory operand, at 1-4 byte
spacing). The function containing them (`sub_dbb0`) is a switch with an inline jump table; the linear sweep read the table as code. They are not reachable instructions, so IpDrv has 0 real env sites. Counts above stay as found.
The other stock env sites (CRT `_clearfp`/`_control87`-class, Bink, EAX, sound DLL) are in function bodies and are treated as real.

## Decisions needed

None. No non-cond site is in a named hot function, and every site in the engine, core, renderer and game
DLLs is cond-only, so the JIT can fuse `fcom*`+`fnstsw`+(`test ah`|`sahf`)+jcc there without changing any other
status-word bit that those DLLs observe. Caveat: the non-cond readers above (CRT,
Bink, EAX, OpenAL, sound DLL, proxies) read exception, C1, TOP and the whole word, so fusion must be a
pattern-match on the exact compare/fnstsw/test-or-sahf/jcc sequence and leave the architectural FSW (including
C1 and exception flags) materialised for every other `fnstsw`, and must leave FSW (C1, TOP, exception bits) correct at every `fnsave`/`fnstenv`/`fxsave` (the real stock env sites are in the CRT, Bink, EAX and sound DLL code, plus the CE ones) and at any `fnstsw` or `fwait` reached by another path (a fused compare whose result is read later, or a fall-in from another block). The sound DLL has about 4 to 5% of game-thread
samples but no function-level data; before dropping any of C1/TOP/
exception tracking, profile its CRT math calls first.

## Per DLL: stock `system/`

### binkw32.dll

fnstsw 54: cond-only 33, non-cond 21; fnstenv/fnsave/fxsave 4.

| class | sites |
|---|---|
| c1+cond(C0\|C3) | 2 |
| cond(C0) | 5 |
| cond(C0\|C2) | 7 |
| cond(C0\|C3) | 12 |
| cond(C2\|C3) | 5 |
| cond(C3) | 4 |
| exceptions | 2 |
| top | 8 |
| unknown | 4 |
| whole | 5 |

Non-cond `c1+cond(C0|C3)`, 2 sites (RVA function [hot]): cd02 sub_cb56 [not known hot], cfba sub_ce0e [not known hot]

Non-cond `exceptions`, 2 sites (RVA function [hot]): b75b sub_b6e5 [not known hot], b7b4 sub_b6e5 [not known hot]

Non-cond `top`, 8 sites (RVA function [hot]): c93d sub_c919 [not known hot], c989 sub_c919 [not known hot], c9c5 sub_c919 [not known hot], c9f9 sub_c919 [not known hot], ca3d sub_c919 [not known hot], ca89 sub_c919 [not known hot], cac5 sub_c919 [not known hot], caf9 sub_c919 [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): b3e1 sub_b3be [not known hot], b3f5 sub_b3be [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): e1fb sub_e1d3 [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): e1ee sub_e1d3 [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): b4a5 sub_b470 [not known hot], b50c sub_b470 [not known hot], b524 sub_b470 [not known hot], e195 sub_e194 [not known hot], e1a2 sub_e1a1 [not known hot]

Env sites (RVA mnemonic function): a0cc fsave sub_9fbd, b448 fsave sub_b401, cd43 fnstenv sub_cb56, cffb fnstenv sub_ce0e

### Core.dll

fnstsw 308: cond-only 308, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 89 |
| cond(C0\|C2) | 38 |
| cond(C0\|C3) | 99 |
| cond(C2\|C3) | 82 |

### D3DDrv.dll

fnstsw 38: cond-only 38, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 15 |
| cond(C0\|C2) | 7 |
| cond(C0\|C3) | 14 |
| cond(C2\|C3) | 2 |

### DareAudio.dll

fnstsw 11: cond-only 11, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C2) | 2 |
| cond(C0\|C3) | 3 |
| cond(C2\|C3) | 4 |

### DareAudioRelease.dll

fnstsw 11: cond-only 11, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C2) | 2 |
| cond(C0\|C3) | 3 |
| cond(C2\|C3) | 4 |

### DareAudioScript.dll

fnstsw 11: cond-only 11, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C2) | 2 |
| cond(C0\|C3) | 3 |
| cond(C2\|C3) | 4 |

### eax.dll

fnstsw 139: cond-only 117, non-cond 22; fnstenv/fnsave/fxsave 5.

| class | sites |
|---|---|
| c1+cond(C0\|C3) | 2 |
| cond(C0) | 38 |
| cond(C0\|C3) | 29 |
| cond(C3) | 50 |
| exceptions | 2 |
| top | 8 |
| unknown | 4 |
| whole | 6 |

Non-cond `c1+cond(C0|C3)`, 2 sites (RVA function [hot]): 152b2 [not known hot], 1556a [not known hot]

Non-cond `exceptions`, 2 sites (RVA function [hot]): 11edb [not known hot], 11f34 [not known hot]

Non-cond `top`, 8 sites (RVA function [hot]): 14eed [not known hot], 14f39 [not known hot], 14f75 [not known hot], 14fa9 [not known hot], 14fed [not known hot], 15039 [not known hot], 15075 [not known hot], 150a9 [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 11b61 [not known hot], 11b75 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 127df [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 127d3 [not known hot]

Non-cond `whole`, 6 sites (RVA function [hot]): f05d [not known hot], 11c25 [not known hot], 11c8c [not known hot], 11ca4 [not known hot], 1277b [not known hot], 12789 [not known hot]

Env sites (RVA mnemonic function): 71e4 fnsave, fb51 fsave, 11bc8 fsave, 152f3 fnstenv, 155ab fnstenv

### Editor.dll

fnstsw 156: cond-only 156, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 35 |
| cond(C0\|C2) | 45 |
| cond(C0\|C3) | 53 |
| cond(C2\|C3) | 23 |

### Engine.dll

fnstsw 3725: cond-only 3725, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 413 |
| cond(C0\|C2) | 1363 |
| cond(C0\|C3) | 1576 |
| cond(C2\|C3) | 373 |

### Fire.dll

fnstsw 3: cond-only 3, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 1 |
| cond(C0\|C2) | 2 |

### IpDrv.dll

fnstsw 7: cond-only 7, non-cond 0; fnstenv/fnsave/fxsave 12 (all misdecoded: an inline jump table, see the env paragraph; 0 real).

| class | sites |
|---|---|
| cond(C0\|C2) | 3 |
| cond(C0\|C3) | 4 |

Env sites (RVA mnemonic function): de0d fnsave sub_dbb0, de1c fnsave sub_dbb0, de29 fnsave sub_dbb0, de2d fnsave sub_dbb0, de31 fnsave sub_dbb0, de35 fnsave sub_dbb0, de39 fnsave sub_dbb0, de3d fnsave sub_dbb0, de40 fnsave sub_dbb0, de85 fnsave sub_dbb0, de89 fnsave sub_dbb0, de8d fnsave sub_dbb0

### MFC71.dll

fnstsw 21: cond-only 19, non-cond 2; fnstenv/fnsave/fxsave 1.

| class | sites |
|---|---|
| cond(C0) | 1 |
| cond(C0\|C2) | 3 |
| cond(C0\|C3) | 3 |
| cond(C2\|C3) | 12 |
| unknown | 2 |

Non-cond `unknown (indirect or looping jmp)`, 1 sites (RVA function [hot]): 1d448 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 1e7cc [not known hot]

Env sites (RVA mnemonic function): d562c fnstenv

### msvcp71.dll

fnstsw 159: cond-only 159, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0\|C2) | 84 |
| cond(C0\|C3) | 21 |
| cond(C2\|C3) | 54 |

### msvcr71.dll

fnstsw 145: cond-only 113, non-cond 32; fnstenv/fnsave/fxsave 3.

| class | sites |
|---|---|
| c1+cond(C0\|C3) | 2 |
| cond(C0) | 6 |
| cond(C0\|C2) | 41 |
| cond(C0\|C3) | 37 |
| cond(C2) | 7 |
| cond(C2\|C3) | 20 |
| cond(C3) | 2 |
| exceptions | 3 |
| top | 8 |
| unknown | 4 |
| whole | 15 |

Non-cond `c1+cond(C0|C3)`, 2 sites (RVA function [hot]): 4e84 sub_4cd8 [not known hot], 513c sub_4f90 [not known hot]

Non-cond `exceptions`, 3 sites (RVA function [hot]): 58ce sub_589b [not known hot], 5913 sub_589b [not known hot], 5dd3 sub_5d93 [not known hot]

Non-cond `top`, 8 sites (RVA function [hot]): 4abf _adj_fdiv_m32 [not known hot], 4b0b _adj_fdiv_m64 [not known hot], 4b47 _adj_fdiv_m16i [not known hot], 4b7b _adj_fdiv_m32i [not known hot], 4bbf _adj_fdivr_m32 [not known hot], 4c0b _adj_fdivr_m64 [not known hot], 4c47 _adj_fdivr_m16i [not known hot], 4c7b _adj_fdivr_m32i [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 63a3 sub_6380 [not known hot], 63b7 sub_6380 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 35cc2 sub_35c9b [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 35cb6 sub_35c9b [not known hot]

Non-cond `whole`, 15 sites (RVA function [hot]): 5639 sub_5604 [not known hot], 56a0 sub_566b [not known hot], 56b8 sub_566b [not known hot], 11bb0 _statusfp [not known hot], 11bc0 _clearfp [not known hot], 35c61 sub_35c60 [not known hot], 35c6c sub_35c6b [not known hot], 37a0d sub_376eb [not known hot], 37a18 sub_376eb [not known hot], 37a23 sub_376eb [not known hot], 37a2f sub_376eb [not known hot], 37a6f sub_376eb [not known hot], 37a7d sub_376eb [not known hot], 37a89 sub_376eb [not known hot], 37a95 sub_376eb [not known hot]

Env sites (RVA mnemonic function): 41da fsave sub_40cb, 4ec5 fnstenv sub_4cd8, 517d fnstenv sub_4f90

### MSVCRT.dll

fnstsw 145: cond-only 113, non-cond 32; fnstenv/fnsave/fxsave 3.

| class | sites |
|---|---|
| c1+cond(C0\|C3) | 2 |
| cond(C0) | 45 |
| cond(C0\|C3) | 39 |
| cond(C2) | 7 |
| cond(C3) | 22 |
| exceptions | 3 |
| top | 8 |
| unknown | 4 |
| whole | 15 |

Non-cond `c1+cond(C0|C3)`, 2 sites (RVA function [hot]): 29804 [not known hot], 29abc [not known hot]

Non-cond `exceptions`, 3 sites (RVA function [hot]): 28448 [not known hot], 28a9e [not known hot], 2c0a5 [not known hot]

Non-cond `top`, 8 sites (RVA function [hot]): 2944b [not known hot], 29497 [not known hot], 294d3 [not known hot], 29507 [not known hot], 2954b [not known hot], 29597 [not known hot], 295d3 [not known hot], 29607 [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 2c320 [not known hot], 2c334 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 2ce74 [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 2ce68 [not known hot]

Non-cond `whole`, 15 sites (RVA function [hot]): 10d0d [not known hot], 10d20 [not known hot], 2bc8e [not known hot], 2bcf9 [not known hot], 2bd11 [not known hot], 2ce10 [not known hot], 2ce1e [not known hot], 2e782 [not known hot], 2e793 [not known hot], 2e7a1 [not known hot], 2e7b0 [not known hot], 2e7f6 [not known hot], 2e80a [not known hot], 2e819 [not known hot], 2e828 [not known hot]

Env sites (RVA mnemonic function): 28b03 fsave, 29845 fnstenv, 29afd fnstenv

### ogg.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### OpenAL32.dll

fnstsw 48: cond-only 39, non-cond 9; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 11 |
| cond(C0\|C2) | 3 |
| cond(C0\|C3) | 17 |
| cond(C2\|C3) | 6 |
| cond(C3) | 2 |
| exceptions | 2 |
| unknown | 2 |
| whole | 5 |

Non-cond `exceptions`, 2 sites (RVA function [hot]): b84b [not known hot], b8a4 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): f0da [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): f0ce [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): b595 [not known hot], b5fc [not known hot], b614 [not known hot], f076 [not known hot], f084 [not known hot]

### R6Abstract.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### R6Engine.dll

fnstsw 464: cond-only 464, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 33 |
| cond(C0\|C2) | 130 |
| cond(C0\|C3) | 108 |
| cond(C2\|C3) | 193 |

### R6Game.dll

fnstsw 22: cond-only 22, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 1 |
| cond(C0\|C2) | 7 |
| cond(C0\|C3) | 11 |
| cond(C2\|C3) | 3 |

### R6GameService.dll

fnstsw 20: cond-only 20, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0\|C2) | 3 |
| cond(C0\|C3) | 17 |

### R6Weapons.dll

fnstsw 26: cond-only 26, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C2) | 1 |
| cond(C0\|C3) | 18 |
| cond(C2\|C3) | 5 |

### SNDDSound3DDLL_ret.dll

fnstsw 222: cond-only 201, non-cond 21; fnstenv/fnsave/fxsave 4.

| class | sites |
|---|---|
| c1+cond(C0\|C3) | 2 |
| cond(C0) | 21 |
| cond(C0\|C2) | 49 |
| cond(C0\|C3) | 89 |
| cond(C2\|C3) | 30 |
| cond(C3) | 12 |
| exceptions | 2 |
| top | 8 |
| unknown | 4 |
| whole | 5 |

Non-cond `c1+cond(C0|C3)`, 2 sites (RVA function [hot]): 3eeb2 sub_3ed06 [not known hot], 3f16a sub_3efbe [not known hot]

Non-cond `exceptions`, 2 sites (RVA function [hot]): 3acdb sub_3aca8 [not known hot], 3ad34 sub_3aca8 [not known hot]

Non-cond `top`, 8 sites (RVA function [hot]): 3eaed sub_3eac9 [not known hot], 3eb39 sub_3eac9 [not known hot], 3eb75 sub_3eac9 [not known hot], 3eba9 sub_3eac9 [not known hot], 3ebed sub_3eac9 [not known hot], 3ec39 sub_3eac9 [not known hot], 3ec75 sub_3eac9 [not known hot], 3eca9 sub_3eac9 [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 3a961 sub_3a93e [not known hot], 3a975 sub_3a93e [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 38392 sub_3836a [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 38386 sub_3836a [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): 3832e sub_3832a [not known hot], 3833c sub_38338 [not known hot], 3aa25 sub_3a9f0 [not known hot], 3aa8c sub_3a9f0 [not known hot], 3aaa4 sub_3a9f0 [not known hot]

Env sites (RVA mnemonic function): 35c61 fsave sub_35b52, 3a9c8 fsave sub_3a981, 3eef3 fnstenv sub_3ed06, 3f1ab fnstenv sub_3efbe

### SNDDSound3DDLL_VSR.dll

fnstsw 340: cond-only 317, non-cond 23; fnstenv/fnsave/fxsave 4.

| class | sites |
|---|---|
| c1+cond(C0\|C3) | 2 |
| cond(C0) | 50 |
| cond(C0\|C2) | 71 |
| cond(C0\|C3) | 148 |
| cond(C2\|C3) | 33 |
| cond(C3) | 15 |
| exceptions | 2 |
| top | 8 |
| unknown | 4 |
| whole | 7 |

Non-cond `c1+cond(C0|C3)`, 2 sites (RVA function [hot]): 5cc42 [not known hot], 5cefa [not known hot]

Non-cond `exceptions`, 2 sites (RVA function [hot]): 5600b [not known hot], 56064 [not known hot]

Non-cond `top`, 8 sites (RVA function [hot]): 5c87d [not known hot], 5c8c9 [not known hot], 5c905 [not known hot], 5c939 [not known hot], 5c97d [not known hot], 5c9c9 [not known hot], 5ca05 [not known hot], 5ca39 [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 55c91 [not known hot], 55ca5 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 529e5 [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 529d9 [not known hot]

Non-cond `whole`, 7 sites (RVA function [hot]): 52981 [not known hot], 5298f [not known hot], 55d55 [not known hot], 55dbc [not known hot], 55dd4 [not known hot], 57053 [not known hot], 57066 [not known hot]

Env sites (RVA mnemonic function): 50121 fsave, 55cf8 fsave, 5cc83 fnstenv, 5cf3b fnstenv

### SNDext_ret.dll

fnstsw 1: cond-only 1, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0\|C3) | 1 |

### SNDext_VSR.dll

fnstsw 1: cond-only 1, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0\|C3) | 1 |

### vorbis.dll

fnstsw 112: cond-only 112, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 47 |
| cond(C0\|C3) | 52 |
| cond(C3) | 13 |

### vorbisfile.dll

fnstsw 7: cond-only 7, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 4 |
| cond(C0\|C3) | 2 |
| cond(C3) | 1 |

### Window.dll

fnstsw 28: cond-only 28, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C2) | 10 |
| cond(C0\|C3) | 11 |
| cond(C2\|C3) | 5 |

### WinDrv.dll

fnstsw 2: cond-only 2, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0\|C2) | 1 |
| cond(C0\|C3) | 1 |

Total: fnstsw 6226, cond-only 6064, non-cond 162, env 36 (24 real; IpDrv 12 misdecoded)

## Per file: CE pack (`<CE pack>/system/`, `<CE pack>/system/plugins/`, `<CE pack>/system/scripts/`, `MP2Game.dll` is the same file in `system/` and in each `Mods/*/System/`, so it is listed once)

### binkw32.dll

Identical to the stock copy: skipped.

### Core.dll

Identical to the stock copy: skipped.

### d3d8.dll

fnstsw 20: cond-only 7, non-cond 13; fnstenv/fnsave/fxsave 4.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C3) | 3 |
| cond(C3) | 2 |
| exceptions | 3 |
| exceptions+whole | 1 |
| unknown | 4 |
| whole | 5 |

Non-cond `exceptions`, 3 sites (RVA function [hot]): 352a9 [not known hot], 367eb [not known hot], 36844 [not known hot]

Non-cond `exceptions+whole`, 1 sites (RVA function [hot]): 338fe [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 36440 [not known hot], 36454 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 302eb [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 302df [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): 30276 [not known hot], 30326 [not known hot], 36505 [not known hot], 3657a [not known hot], 36592 [not known hot]

Env sites (RVA mnemonic function): 3372e fnstenv, 33ab1 fnstenv, 33c69 fnstenv, 364a7 fsave

### D3DDrv.dll

Identical to the stock copy: skipped.

### D3DImm.dll

fnstsw 16: cond-only 0, non-cond 16; fnstenv/fnsave/fxsave 33.

| class | sites |
|---|---|
| unknown | 12 |
| whole | 4 |

Non-cond `unknown (function ends)`, 1 sites (RVA function [hot]): b344f [not known hot]

Non-cond `unknown (indirect or looping jmp)`, 2 sites (RVA function [hot]): 9644a [not known hot], a4601 [not known hot]

Non-cond `unknown (nothing read within N)`, 8 sites (RVA function [hot]): 99de1 [not known hot], 9adb5 [not known hot], 9bbc0 [not known hot], ad11c [not known hot], b61a2 [not known hot], bb6da [not known hot], bca9a [not known hot], bcff7 [not known hot]

Non-cond `unknown (sahf of an untracked ah)`, 1 sites (RVA function [hot]): a03d6 [not known hot]

Non-cond `whole`, 4 sites (RVA function [hot]): 9d8a1 [not known hot], b391a [not known hot], b8d95 [not known hot], ba2b7 [not known hot]

Env sites (RVA mnemonic function): 9637a fnsave, 9693a fnsave, 96c3a fnstenv, 978ae fnsave, 9a4ed fnstenv, 9d7b8 fnstenv, 9fbd1 fnstenv, a183b fnsave, a269c fnsave, a2bb7 fnstenv, a2bd7 fnstenv, a8608 fnsave, abd1d fnsave, ac172 fnsave, b0983 fnsave, b0e76 fnsave, b10d9 fxsave, b1c54 fnstenv, b4d28 fnsave, b4d68 fnstenv, b8b06 fnsave, b95e1 fnsave, ba1d6 fnstenv, ba210 fnstenv, bae97 fnstenv, bbcdd fnstenv, bc773 fnsave, bddd1 fnsave, be91e fnstenv, c0155 fnstenv, c0382 fnstenv, c0ec3 fnsave, c115a fnstenv

### DareAudio.dll

Identical to the stock copy: skipped.

### DareAudioRelease.dll

Identical to the stock copy: skipped.

### DareAudioScript.dll

Identical to the stock copy: skipped.

### DDraw.dll

fnstsw 17: cond-only 0, non-cond 17; fnstenv/fnsave/fxsave 36.

| class | sites |
|---|---|
| unknown | 14 |
| whole | 3 |

Non-cond `unknown (function ends)`, 3 sites (RVA function [hot]): b6c01 [not known hot], b70ae [not known hot], d1f57 [not known hot]

Non-cond `unknown (indirect or looping jmp)`, 2 sites (RVA function [hot]): c40b0 [not known hot], cf815 [not known hot]

Non-cond `unknown (nothing read within N)`, 8 sites (RVA function [hot]): c37d3 [not known hot], c6511 [not known hot], c934e [not known hot], cb947 [not known hot], d024c [not known hot], d4b3e [not known hot], d6623 [not known hot], df763 [not known hot]

Non-cond `unknown (sahf of an untracked ah)`, 1 sites (RVA function [hot]): da56e [not known hot]

Non-cond `whole`, 3 sites (RVA function [hot]): b5812 [not known hot], b6921 [not known hot], cee8a [not known hot]

Env sites (RVA mnemonic function): ab0bb fnstenv, ac97b fnsave, afed3 fnsave, b08bb fnsave, b3685 fnsave, b4167 fnsave, b55d8 fnsave, b916e fnsave, b9d34 fnstenv, ba764 fnstenv, bacbb fnstenv, bd88d fnsave, be883 fnsave, bf22a fnstenv, c1818 fnstenv, c1ac9 fnstenv, c286d fnsave, c63c1 fnsave, c740d fnstenv, c77a8 fnstenv, c7baa fnstenv, cd82a fnsave, cfc62 fnstenv, d03b6 fnstenv, d0e80 fnsave, d2411 fnsave, d4300 fnsave, d4f38 fnsave, d549f fnstenv, d59e1 fnstenv, d7c9f fnstenv, d95b2 fnsave, da71e fnstenv, de936 fnsave, e4b01 fnstenv, e4f46 fnstenv

### dinput8.dll

fnstsw 20: cond-only 7, non-cond 13; fnstenv/fnsave/fxsave 4.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C3) | 3 |
| cond(C3) | 2 |
| exceptions | 3 |
| exceptions+whole | 1 |
| unknown | 4 |
| whole | 5 |

Non-cond `exceptions`, 3 sites (RVA function [hot]): 953f9 [not known hot], 9626b [not known hot], 962c4 [not known hot]

Non-cond `exceptions+whole`, 1 sites (RVA function [hot]): 8dd1e [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 95ec0 [not known hot], 95ed4 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 8daab [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 8da9f [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): 8da36 [not known hot], 8dae6 [not known hot], 95f85 [not known hot], 95ffa [not known hot], 96012 [not known hot]

Env sites (RVA mnemonic function): 8db4e fnstenv, 8dece fnstenv, 8e089 fnstenv, 95f27 fsave

### dsoal-aldrv.dll

fnstsw 1: cond-only 0, non-cond 1; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| whole | 1 |

Non-cond `whole`, 1 sites (RVA function [hot]): 34904 [not known hot]

### dsound.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### eax.dll

Identical to the stock copy: skipped.

### Editor.dll

Identical to the stock copy: skipped.

### Engine.dll

Identical to the stock copy: skipped.

### Fire.dll

Identical to the stock copy: skipped.

### IpDrv.dll

Identical to the stock copy: skipped.

### MFC71.dll

Identical to the stock copy: skipped.

### MP2Game.dll

fnstsw 49: cond-only 49, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0) | 6 |
| cond(C0\|C2) | 12 |
| cond(C0\|C3) | 27 |
| cond(C2\|C3) | 4 |

### msvcp71.dll

Identical to the stock copy: skipped.

### msvcr71.dll

Identical to the stock copy: skipped.

### MSVCRT.dll

Identical to the stock copy: skipped.

### ogg.dll

Identical to the stock copy: skipped.

### OpenAL32.dll

Identical to the stock copy: skipped.

### R6Abstract.dll

Identical to the stock copy: skipped.

### R6ArcadeAudio.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### R6DeathCam_DARE.dll

fnstsw 222: cond-only 201, non-cond 21; fnstenv/fnsave/fxsave 4.

| class | sites |
|---|---|
| c1+cond(C0\|C3) | 2 |
| cond(C0) | 21 |
| cond(C0\|C2) | 49 |
| cond(C0\|C3) | 89 |
| cond(C2\|C3) | 30 |
| cond(C3) | 12 |
| exceptions | 2 |
| top | 8 |
| unknown | 4 |
| whole | 5 |

Non-cond `c1+cond(C0|C3)`, 2 sites (RVA function [hot]): 3eeb2 [not known hot], 3f16a [not known hot]

Non-cond `exceptions`, 2 sites (RVA function [hot]): 3acdb [not known hot], 3ad34 [not known hot]

Non-cond `top`, 8 sites (RVA function [hot]): 3eaed [not known hot], 3eb39 [not known hot], 3eb75 [not known hot], 3eba9 [not known hot], 3ebed [not known hot], 3ec39 [not known hot], 3ec75 [not known hot], 3eca9 [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 3a961 [not known hot], 3a975 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 38392 [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 38386 [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): 3832e [not known hot], 3833c [not known hot], 3aa25 [not known hot], 3aa8c [not known hot], 3aaa4 [not known hot]

Env sites (RVA mnemonic function): 35c61 fsave, 3a9c8 fsave, 3eef3 fnstenv, 3f1ab fnstenv

### R6Engine.dll

Identical to the stock copy: skipped.

### R6Game.dll

Identical to the stock copy: skipped.

### R6GameService.dll

fnstsw 20: cond-only 20, non-cond 0; fnstenv/fnsave/fxsave 0.

| class | sites |
|---|---|
| cond(C0\|C2) | 3 |
| cond(C0\|C3) | 17 |

### R6HitMarker.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### R6IntelTask.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### R6MenuSong_DARE.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### R6ModernMenus.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### R6Weapons.dll

Identical to the stock copy: skipped.

### R6ZombieExpedition.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### SNDDSound3DDLL_ret.dll

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### SNDDSound3DDLL_VSR.dll

Identical to the stock copy: skipped.

### SNDext_ret.dll

Identical to the stock copy: skipped.

### SNDext_VSR.dll

Identical to the stock copy: skipped.

### vorbis.dll

Identical to the stock copy: skipped.

### vorbisfile.dll

Identical to the stock copy: skipped.

### Window.dll

Identical to the stock copy: skipped.

### WinDrv.dll

Identical to the stock copy: skipped.

### winmm.dll

fnstsw 20: cond-only 7, non-cond 13; fnstenv/fnsave/fxsave 4.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C3) | 3 |
| cond(C3) | 2 |
| exceptions | 3 |
| exceptions+whole | 1 |
| unknown | 4 |
| whole | 5 |

Non-cond `exceptions`, 3 sites (RVA function [hot]): 953f9 [not known hot], 9626b [not known hot], 962c4 [not known hot]

Non-cond `exceptions+whole`, 1 sites (RVA function [hot]): 8dd1e [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 95ec0 [not known hot], 95ed4 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 8daab [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 8da9f [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): 8da36 [not known hot], 8dae6 [not known hot], 95f85 [not known hot], 95ffa [not known hot], 96012 [not known hot]

Env sites (RVA mnemonic function): 8db4e fnstenv, 8dece fnstenv, 8e089 fnstenv, 95f27 fsave

### wsock32.dll

fnstsw 20: cond-only 7, non-cond 13; fnstenv/fnsave/fxsave 4.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C3) | 3 |
| cond(C3) | 2 |
| exceptions | 3 |
| exceptions+whole | 1 |
| unknown | 4 |
| whole | 5 |

Non-cond `exceptions`, 3 sites (RVA function [hot]): 3c779 [not known hot], 3d60b [not known hot], 3d664 [not known hot]

Non-cond `exceptions+whole`, 1 sites (RVA function [hot]): 383ae [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): 3d260 [not known hot], 3d274 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): 3722b [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): 3721f [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): 371b6 [not known hot], 37266 [not known hot], 3d325 [not known hot], 3d39a [not known hot], 3d3b2 [not known hot]

Env sites (RVA mnemonic function): 381de fnstenv, 38561 fnstenv, 38719 fnstenv, 3d2c7 fsave

### EnhancedRS3.asi

fnstsw 25: cond-only 12, non-cond 13; fnstenv/fnsave/fxsave 5.

| class | sites |
|---|---|
| cond(C0) | 2 |
| cond(C0\|C3) | 3 |
| cond(C2) | 2 |
| cond(C3) | 5 |
| exceptions | 3 |
| exceptions+whole | 1 |
| unknown | 4 |
| whole | 5 |

Non-cond `exceptions`, 3 sites (RVA function [hot]): b54a9 [not known hot], b66db [not known hot], b6734 [not known hot]

Non-cond `exceptions+whole`, 1 sites (RVA function [hot]): b2b4e [not known hot]

Non-cond `unknown (function ends)`, 2 sites (RVA function [hot]): b6330 [not known hot], b6344 [not known hot]

Non-cond `unknown (nothing read within N)`, 1 sites (RVA function [hot]): afe6b [not known hot]

Non-cond `unknown (overwritten)`, 1 sites (RVA function [hot]): afe5f [not known hot]

Non-cond `whole`, 5 sites (RVA function [hot]): afdf6 [not known hot], afea6 [not known hot], b63f5 [not known hot], b646a [not known hot], b6482 [not known hot]

Env sites (RVA mnemonic function): b297e fnstenv, b2d01 fnstenv, b2eb9 fnstenv, b6397 fsave, ba77b fsave

### R6ActiveRagdoll.asi

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


### R6TeammateCollision.asi

fnstsw 0: cond-only 0, non-cond 0; fnstenv/fnsave/fxsave 0.


Total: fnstsw 430, cond-only 310, non-cond 120, env 94
