# A hole in a door, "like SWAT 4 does" (research, 2026-12-05)

The question: "blow a hole in it completely like swat 4 does?" This note covers the research only:
the sources, a gap audit and the options with their costs.

Paths under `D/` are in the decompiled 1.60 script. FR:TE (GPL) is the prior art for the breach mechanics.

## What the stock game does to a door (1.60)

- **Damage states are map data.** `R6InteractiveObject.m_StateList` is an array of `stDamageState`
  (`D/R6Engine/R6InteractiveObject.uc:20-40, :69`). Each state can carry:
  - a random static mesh;
  - random skins;
  - actors spawned at a helper tag;
  - sounds.

  `SetNewDamageState` picks a state by the damage percentage (`:486` on). The last state in the list
  breaks the object. `ChangeStaticMesh` (`:237-250`) swaps the mesh. With no mesh, it also turns off
  collision.
- **A stock door goes away whole.** A broken door has:
  - no mesh and no collision, so it vanishes;
  - its door nodes made free (`R6IORotatingDoor.SetBroken`, `SetDoorState(false)`, `D/R6Engine/R6IORotatingDoor.uc:1121-1127, 1253-1275`);
  - its portal open (`m_bHidePortal=false`);
  - a plank debris emitter (`R6SFX.R6BreakableDoor`, an emitter only, 10 s).

  The state lists sit in the maps. "R6BreakableDoor" appears in several stock `.rsm` files, but I only
  checked that the string is there; I did not parse the states.
- **There is no stock door mesh with a hole.** No door mesh named broken, damaged, holed or breached is
  in `game/staticmeshes/*.usx`; the `*_Broken` meshes there are props. I checked names only. I did not
  search the packs' meshes.
- **The door can take a new mesh at run time.** `SetStaticMesh` is a native on Actor
  (`D/Engine/Actor.uc:1078`), and the stock damage states already use it on doors. Doors set
  `m_bUseDifferentVisibleCollide=true` (`D/R6Engine/R6IORotatingDoor.uc` defaults).

## Decals (1.60)

- The classes are `Projector`, `R6Decal`, `R6DecalGroup` (at most 150 per group) and `R6DecalManager`
  (`Level.m_DecalManager`). It has groups for footsteps, wall hits, blood and grenades.
- Script adds grenade and blood decals through `m_DecalManager.AddDecal`
  (`D/R6Engine/R6GrenadeDecal.uc:15`, `R6BloodSplat.uc:14`, `R6Pawn.uc:931`). Bullet holes come from
  native code, driven by the `R6WallHit` effect classes' `m_DecalTexture`.
- Doors accept projectors (`R6InteractiveObject` sets `bAcceptsProjectors=true`, `:835`).
  `R6Decal` sets `bProjectActor=false`.

## What SWAT 4 / FR:TE does (ideas only)

FR:TE ships compiled packages only (FR:TE's `SwatGame.u`). The facts below come
from the script text the package keeps (the `SwatDoor` class):

- **A swapped damaged mesh.** A door has a `BrokenStaticMesh`. When it is broken (a shotgun breach or a
  ram, with a random chance per door material, and never for thick metal), the door model is set to
  that mesh. The stock default is a damaged door mesh. The "hole" is art baked into the mesh, not a
  decal.
- **Or the leaf leaves the frame.** `RemoveDoorFromFrame` spawns a separate falling door, a physics
  static mesh with the door's mesh, and clears the door model. Our falling slab already does this
  (`SmartTargetDoorSlab`).
- A shotgun breach in SEF does not swing the door open (the FR:TE readme). A breached door is
  open to pass through because of the broken state, not because the door was pushed.

## Gap audit

| What a hole needs | Rests on | Status |
|---|---|---|
| Swap the leaf's mesh at run time | `SetStaticMesh` native, stock `ChangeStaticMesh` | script: verified |
| Collision follows the swapped mesh (a pellet or a look through the hole) | `AActor::execSetStaticMesh`, `m_bUseDifferentVisibleCollide` (Engine.dll) | **unknown**: needs a binary check |
| A decal stays on the rotating leaf as it swings | `AProjector` attach and `m_bRelative` (Engine.dll) | **unknown**: needs a binary check |
| A decal draws on a statically lit door | native render | **unknown** |
| A door mesh with a hole | art | **none in the stock game** |
| The AI and sight through the hole | collision of the holed mesh, the portal | unknown: needs the mesh first |

## Options and costs

1. **A hole decal at the latch.**
   - It needs one alpha texture of ours and a script call through the decal manager.
   - It is cheap, but it reads as a dark stain, not a hole: no light comes through, and neither the AI
     nor the player can see or shoot through it.
   - Whether it follows a swinging leaf is unknown (check `AProjector::AttachActor`).
   - Cost: small (1 texture, about 50 lines of script, 1 binary check).
2. **A holed door mesh, swapped in on the latch hit.** This is the SWAT 4 way.
   - It needs, per stock door model, a copy of the mesh with the lock area cut out. That is about 30 door
     meshes in the stock packages, plus the packs' doors.
   - It also needs the art path into a UE2 static mesh package of ours. The project has no FBX-to-UE2
     import path yet (the CC0 model notes). The meshes must be our own art: no Ubisoft mesh is shipped
     or modified in the repo.
   - The script is small: one `SetStaticMesh` and the slab copies the current mesh.
   - Seeing and shooting through the hole depends on the collision question above.
   - Cost: large (an art pipeline and per-door-model art), a check of `execSetStaticMesh`, then about 100
     lines of script.
3. **Part of the leaf removed** (the lock corner gone, the rest standing). The stock pipeline has no
   partial removal. In practice it is option 2 with the cut-out mesh.
4. **Real geometry cut at run time** (CSG). The engine cannot do this without native work. It is not
   realistic for this project's script mod.
5. **What we have:** the latch blown (lock destroyed) and the full fall (latch and
   both hinges). The fall already removes the whole leaf, as SWAT 4's `RemoveDoorFromFrame` does.

## Recommendation

- For the look soon, option 1 is a day's work. It is cosmetic only, and it is gated on
  one binary check (does a decal follow the leaf).
- For a real hole, it is option 2. It waits for an art import path and per-door art, so
  it is a phase of its own after the cut-down M1 (the art-import spike in the spec's follow-ups).

## The pick and the check (2026-12-05)

The pick is "decal now, mesh later". Check of `game/system/Engine.dll` (read only):

- `AProjector::Attach` (0x103fb160): with `bProjectStaticMesh` it walks the actors in the projector's box. It takes
  those with `bAcceptsProjectors` (AActor bit 0x200000 at +0xa0), whose `Tag` matches `ProjectTag` (or no tag) and
  that have a static mesh. With `bProjectOnlyFirst` (projector bit 0x20000) it takes only the nearest one. Each
  goes to `AActor::AttachProjector`.
- `AActor::AttachProjector` (0x1042dfa0):
  - A static-mesh actor with `m_bClipStaticMesh` (projector bit 0x100) gets a clipped copy in a
    `UStaticMeshInstance`.
  - Otherwise the projector is added to the actor's projector list. When the actor has
    `m_bHandleRelativeProjectors` (bit 0x400000) and the projector `m_bRelative` (bit 0x200), the entry stores the
    projector's location and rotation in the actor's own frame. That is the place the decal keeps as the actor
    moves.
- The script side: `R6IActionObject` (the door's parent) sets `m_bHandleRelativeProjectors=true`
  (`D/R6Engine/R6IActionObject.uc:31`), as `Mover` does.

So a projector with `m_bRelative`, `bProjectStaticMesh` and `bProjectOnlyFirst`, and no clipping, attaches to the
leaf and keeps its place on it. The render side reads the stored relative place each frame. That part is
inferred: I did not decompile the renderer. It is unverified on screen for a swinging leaf, and the build's test
takes a still frame only.

What the build found:

- An alpha-blended projector that is not clipped goes through the renderer's combined-material path
  (`FD3DRenderInterface::HandleCombinedMaterial`). That path asked our D3D8 layer for a 64 x 64, 7-level texture of
  format 0 (`D3DFMT_UNKNOWN`). The create failed and the game stopped. A real D3D8 refuses that format too.
- The shipped decal therefore takes the stock decals' path: `m_bClipStaticMesh` (clipped into the leaf's own
  `UStaticMeshInstance`) and the default modulate blend, with a mid-grey texture. It spawns and attaches
  (game_door_zones: two decals per latch hit).
- **Correction (fix pass 4).** The runs above had no hole texture: the 24-bit TGA was refused by the importer (one
  build warning), so nothing was drawn. With a 32-bit TGA the package has the texture and the first frame with a decal
  stopped the game: the combined-material path asks our D3D8 layer for a 1x1 texture of format 0, with the stock
  decal texture as well. `CreateTexture` now takes format 0 as A8R8G8B8. Then the decal draws, and it follows the
  swinging leaf (the door state's `hole_err`: the decals sit at the latch's faces at the leaf's new yaw; frame
  `hole_swung` of the zone rule shows the black hole at the latch of the swung leaf).
- (Superseded by the fix pass 4 correction above: seen on screen and checked by the decals' places.) Not seen on screen: the test's frame has the gun over the latch. Whether the clipped copy moves with a swinging
  leaf is also unverified. It is the actor's own mesh instance, drawn with the actor, so it should, but this is
  inferred.

The mesh option stays as written above. The check of `AActor::execSetStaticMesh` waits until that phase.
