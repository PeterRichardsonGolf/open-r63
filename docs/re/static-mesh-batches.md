# Static mesh batches, and a mesh swapped under them

Why the game died after a mission restart on Island_Dawn with the Community Edition pack (2026-12-22): the renderer
called through a texture the garbage collector had freed, held by the `m_Batches` of the map's sky actor. Each claim
says whether it was **read** (1.60 build 412's Engine.dll, disassembled) or **run** (the pack, headless).

## Who builds, clears and reads `m_Batches` (read)

`AActor::m_Batches` (+0x21c) is a `TArray` of 0x1c-byte entries, one per section of the actor's static mesh: the
batch (null for a section without one), the actor, the first index, the vertex range, the triangle count, the section.
A batch holds its material (+0x4) and copies of the sections' vertices in world space. The batcher is at level +0x101a8.

| What | Where | Notes |
|---|---|---|
| Built | 0x1047bd10, called only from `ULevel::PostLoad` (0x103c13f0) | once per level load, never on a restart. The actor must draw a static mesh and be `bStatic` or `bWorldGeometry`. A section's material is `AActor::GetSkin`, else the mesh's own |
| Emptied | `FDynamicActor::Render` (0x10412d88) | when a dynamic light reaches the actor: the engine's own way back to the plain path |
| Emptied | the `AActor` destructor (0x1033cf30) | `ULevel::Destroy` frees the batcher |
| Read | 0x10479c30 (vertex light), 0x1047a450 (add to the batches drawn) | from `FDynamicActor::Render` |
| Read | 0x1047a5b0 | from `UStaticMeshInstance::AttachProjectorClipped` |

- **Without entries** `FDynamicActor::Render` takes its ordinary path (0x10412ebe): the actor's present mesh with its
  present skins. A scene inside another (the sky zone's view behind the level) always takes that path, entries or not.
- **All three readers** loop over the sections of the mesh the actor has *now* and index `m_Batches` with that, with no
  check against its length. A mesh with more sections than the old one reads past the array.
- **The vertex light pass writes as well** (0x10479c30): one colour per vertex of the section the actor has now, into
  the batch from the old section's first vertex on, with no check. A section with more vertices than the old one is
  written over the vertices after it, and past the end of the batch if the old one was near it.
- **`AActor::SetStaticMesh`** (0x10378810) takes the actor out of the collision hash and its projectors, stores the mesh
  and puts it back. It does not touch `m_Batches`. `execSetStaticMesh` is its only caller, and `StaticMesh` is
  `const` in script, so every swap by script goes through it.
- **Replication does not.** `StaticMesh` is in `Actor`'s replication block (`Actor.uc:894`), so on a network client the
  new mesh is written without that call. How far this reaches batched actors, which are static, was not traced.
- The collector does not know the batches' material pointers, so they do not keep a material alive.
- The lists of visible entries inside a batch are emptied by each flush (0x1047b010): no pointer into `m_Batches`
  outlives a render.

## What happens on Island_Dawn (run)

1. The level loads: the sky actor gets five entries, for the old sky's five textures.
2. A few frames into the mission the pack's player controller swaps the sky mesh (5 sections to 2) and the first two
   skins. The other three skins stay, so those three textures stay referenced. The entries stay as built.
3. First restart: nothing is freed. The object that remembers the old mesh, for putting it back, belongs to the first
   round's controller and is still in memory.
4. Second restart: its collection frees the old mesh and the two textures the skins no longer name. This happened in
   every run, on four plans. The first two entries now point at freed memory.
5. The next time the main view draws the sky actor itself, the call at 0x1047a536 goes through the freed texture. The
   normal sky is the sky zone's view, which uses no batches, so most views survive: plain restarts alone did not crash.
   With the player stood at the sky actor after the second restart, three of three runs without the fix died in that
   call, two of them with the fault at that address, and both runs with it went on.

A crash does not need a restart. With the player stood at the sky actor in the first round, after the swap, four of
four runs without the fix died when the level was torn down (0x1013ab07, on an object whose name had been overwritten)
and none of the runs with it did. The unchecked write above would explain it, but it was not caught in the act.

The actor was never seen with its old mesh again after the first restart, although the pack means to put it back. Why
not was not settled; the fix does not depend on it.

## The original game (run)

The same code runs there, and it has the same fault. With the 2.6 pack on Island_Dawn, two mission restarts and the
player put at the sky actor by a test script, the original game ended in 2 of 2 runs with "General protection fault" in
`FStaticMeshBatcher::RenderSection`, under `FDynamicActor::Render`. Before that, the view at the sky actor showed two
old sections of the sky on black. A player who stays away from the sky actor was not seen to crash.

Without a mod it should be rare (read):

- Stock scripts call `SetStaticMesh` only on weapons, gadgets, pawn attachments and `R6InteractiveObject`s, which are
  not batched.
- The stock `R6TextureTrigger` writes the `Skins` of any actor a map names. If that actor is batched, its old skin can
  be freed under its batch. No stock map was checked for one.

## The fix

`crates/rs3-launch/src/staticbatch.rs` empties the entries, as the engine does for a dynamic light, at two places:

- when `SetStaticMesh` gives the actor another mesh;
- before `UObject::CollectGarbage`, for an actor with an entry whose material neither its skins nor its mesh hold any
  more. An actor that cannot be read is left alone.

`RS3_STATIC_BATCH_FIX=0` turns it off.

What it does not catch:

- **A mesh written directly**, not through `SetStaticMesh`, as replication does. Only the second check can find it, and
  only by a material the actor no longer refers to. A new mesh with the old one's materials keeps the old entries for
  good: the old sections are drawn, and one with more sections is read past the array, as in the original game.
- **A new skin** alone is not drawn at once. The actor keeps its old look, as in the original game, until a collection
  finds the old material lost. The check looks for the material anywhere in the actor's skins, night skins and mesh, not
  in the section's own slot. So a skin that is still used in another slot goes on showing the old look after that too,
  until no slot has it. Its material is alive then, so this is a wrong picture and not a crash.

A comparison of the mesh at every draw would catch both. It would cost time in every frame, and is not done.

What it changes on screen (run): the normal view of the swapped sky has the same pixels with and without the fix. A main
view of the sky actor itself drew the first two sections of the old sky and now draws the new one. On Bank, Island_Dawn
and Oil_Refinery without mods, 1351 frames each, the draw hashes are those of the build before the fix.
