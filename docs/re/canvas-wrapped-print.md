# `UCanvas::WrappedPrint`: how the engine wraps and places text

Read from 1.60 `Engine.dll` build 412. Written for the widescreen HUD's label
fit (`crates/rs3-launch/src/hudwide/hooks.rs`).

## The functions
- `UCanvas::WrappedPrint(style, int& XL, int& YL, font, centre, text)`, Engine.dll +0x8b180,
  cdecl with the canvas as the first argument. It is the worker for:
  - `WrappedPrintf(font, centre, fmt, ...)` (+0x8b500, canvas vtable +0x84): formats, then calls
    it with a style that draws.
  - `WrappedStrLenf(font, XL, YL, fmt, ...)` (+0x8b450, vtable +0x80): formats, then calls it with
    style 0, which measures only.
- In `AR6HUD::execDrawNativeHUD`'s code (R6Game.dll +0xbeb0 to +0xf800) there are eight
  `WrappedPrintf` calls and one `WrappedStrLenf` call (+0xe0c4, in the weapon panel).

## The wrap rule
- `XL` and `YL` start at 0. A negative `ClipX` or `ClipY` prints nothing.
- A line's width is measured from the pen (`CurX`, truncated to an integer). Each character
  adds its glyph width plus `SpaceX`, truncated; the line's height is its tallest glyph plus
  `SpaceY` (truncated).
- A line ends at the terminator, at a line feed, or before the character that would take the
  width past `ClipX` (strictly greater; a line that ends exactly at `ClipX` fits).
- Lines break after a word: the break falls before a space, a line feed or the terminator.
  A first word wider than the box has no such point, so it is cut in the middle, at the last
  character that fits. If not even one glyph fits, the print ends.
- A drawing style draws the line at the pen, or centred: shifted right by half of what is left
  between the line's width and `ClipX`. The width includes the pen, so a centred line sits in
  the middle between the pen and `ClipX`.
- After each line the pen goes back to X 0 and down by the line's height. `YL` sums the line
  heights and `XL` keeps the widest line.
- Spaces after a break are skipped. The terminator ends the print, and so does a line feed:
  the line after it records no break point.

## What follows for a hook
- The wrap is decided in the canvas's own units; the stretch only scales the drawn glyphs.
- A following line starts at pen 0. A hook that moves a block by adding to `CurX` and `ClipX`
  moves the first line only.
- `XL` counts from 0, not from the pen: a measurement taken with a moved pen includes the move.
- A word is never split when every word of the text fits the box in the font used.

## The engine's own text (`UGameEngine::Draw`, Engine.dll +0xaa6e0 to +0xae6ea)
- It draws the HUD's message lists, the kill feed and server messages itself, in pixels, at the
  glyphs' native size. Its text calls: the draw-string worker (+0x8ac40) directly, eleven times;
  `WrappedStrLenf` five times (each after a `SetClip`) for a line's height; `WrappedPrintf` twice.
- The worker is cdecl: canvas, font, X, Y, text, a colour as four floats, three more values. It
  returns the width drawn in the canvas's units and places a glyph at the position plus the
  canvas origin, times the stretch (EnhancedRS3's reading, which our hook follows).
- A message list: a clip box at the origin as high as the viewport and a fixed fraction of its
  width (the width argument is set up at +0xaccba), a measurement of a single space for the line
  height, then up to six lines of the HUD's `TextMessages` (HUD +0x454, 12 bytes each) through
  the worker at X 4, each one line height plus 1 lower.
- A message is cut into lines when it is added, not when it is drawn:
  `AActor::execAddMessageToConsole` (+0x12da60) sums the glyph widths at native size and tests
  the sum against the viewport's `SizeX` (viewport +0xa4) at +0x12dbf2.
- In a single-player game these lists stay empty in the stock game: `PlayerController.Say` and
  `R6PlayerController.ClientDeathMessage` both return at once when the net mode is standalone
  (1.60 script). They are the chat and the kill feed of a multiplayer game.

## How the worker draws a glyph (Engine.dll +0x8ac40)
- It makes one `FCanvasUtil` (0xca8 bytes) per page of the font, on the viewport and its render
  interface (`UViewport` +0x164); only the first one is marked as the first. They are all
  finished together after the string.
- A canvas whose style byte (+0x5c) is 0 draws nothing: the worker only measures.
- Each glyph is one `FCanvasUtil::DrawTile` on its page's util: both corners are the canvas
  position plus the canvas origin, times the stretch on each axis; the texel box is the glyph's
  rectangle; Z is 0; the material is the page's (page +4); the colour is the caller's `FPlane`
  converted to an `FColor`.
- The pen advances by the caller's fixed advance when one is given, else by the glyph width plus
  `SpaceX`, truncated. The worker returns the pen: the string's width in canvas units.
- `UFont`: characters per page at +0x2c, the pages array at +0x30 (20 bytes a page; glyphs
  array at +8; 16 bytes a glyph: texel left, top, width, height). A font's line height is its
  tallest glyph.
- `UCanvas::Update` (+0x888e0) runs once a frame and hands the canvas its fonts (`Font` +0x2c,
  `SmallFont` +0x74).
