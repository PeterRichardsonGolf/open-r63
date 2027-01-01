# The draw list of a projector on the level's BSP, and a vertex count that is too low

Why a round on Oil Refinery died while the game shut down (2026-12-23): the renderer released a vertex buffer whose
memory a shadow's vertices had been written over. Each claim says whether it was **read** (1.60 build 412's Engine.dll
and D3DDrv.dll, disassembled) or **run** (headless). Addresses are Engine.dll's unless named.

## How a projector gets on the BSP (read)

- `UModel::AttachProjector` (0x103cea90) adds an entry to the node's projector array (node +0x84, 16 bytes an entry: the
  render info, then a `TArray` of points). Before that it drops the entries that have expired.
- With clip planes given it copies the node's polygon to the entry and clips it with six planes. Three results:
  - nothing is left: the entry is removed;
  - a plane cut something: the entry keeps the clipped polygon;
  - no plane cut anything: the entry's polygon is **emptied**, which means "the whole node".
- `AddNodeToBspDrawList` (0x1040aed0) runs for each visible node and gathers the entries by projector in lists
  (`FBspProjectorDrawList`):

| Offset | What |
|---|---|
| +0x08 | number of entries |
| +0x0c | number of triangles |
| +0x10 | node index of each entry |
| +0x14 | the projector's render info |
| +0x18 | pointer to each entry |
| +0x1c | 1: draw the entries' clipped polygons. 0: draw the nodes |

- **The fault:** +0x1c is set once, from the first entry of the list. After that every entry of a list with +0x1c = 1
  adds *its polygon's points less two* to the triangle count. A node that is wholly inside has an empty polygon, so it
  adds **minus two**.

## What the count is used for (read)

- `FBspProjectorDrawList::Render` (0x10409400) draws a list with +0x1c = 1 from a stream made on the spot. The stream's
  size (0x10408f00) is the triangle count times 36 bytes. What fills it (0x10408f40) walks the entries and writes a fan
  for each polygon of three points or more, with no look at the size.
- `FD3DDynamicVertexStream::AddVertices` (D3DDrv.dll 0x100175e0) reserves the stream's size in one shared buffer of
  0x10000 bytes and lets the stream fill it.
- So with each wholly covered node in the list the space is two triangles, 72 bytes, short. In the middle of the buffer
  nothing is seen, since the next stream writes over the rest. At the end of the buffer it goes past it.
- The same count goes to the draw call, so the last triangles of such a list are missing on the screen.

## The crash (run)

- Oil Refinery, seed 14, 2400 frames, with a squad AI under test, the translating backend: it faulted every time at the end of the
  round, D3DDrv.dll 0x10016d05 (a destructor releases its vertex buffer). The word it calls through held the float 1276.
- A watch on that word caught the last write: the fill function above. 144 bytes had been reserved at 0xff30 of the
  shared buffer (12 vertices, 4 triangles), and at least 288 were written. The next heap block is the vertex buffer
  object.
- The fault happens inside the window procedure's call for `WM_DESTROY`. The viewport stays half taken down, and the
  engine then calls through it into text. This second fault is the one a log shows last.
- It needs the write to come at the very end of the buffer, so whether a round dies depends on everything drawn before
  it. That AI does not write there; it changes who stands where.
- A round of this kind draws 41 lists with a wrong count. One of them: the engine counts 4 triangles, the polygons have
  8, their points are 4, 4, 0, 4, 0, 4. That is the 144 and 288 bytes of the write above.
- The proof: one program with the hook below, run in turn with the count only logged and with it corrected. Logged, it
  faulted in three rounds of three; corrected, in none of three. Nothing else differed.

## The fix

`crates/rs3-launch/src/projlist.rs` counts the polygons' triangles on entry to `FBspProjectorDrawList::Render`, for a
list with +0x1c = 1, and stores the sum. `RS3_PROJECTOR_LIST_FIX=0` turns it off; `live.json` `projector_lists` has the
lists drawn, those corrected and the triangles they were short.

What it changes on the screen (read): the last triangles of such a list are drawn. A node that is wholly inside is still
left out of a clipped list, as in 1.60.
