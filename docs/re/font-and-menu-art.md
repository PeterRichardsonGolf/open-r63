# The game's font and menu art

What the launcher reads from the player's own install to draw its captions and its ground. Every
fact here was checked against the 1.60 files with a small reader that drew strings, character
charts and pictures, unless it is marked **unverified**.

## In short
- The caps font is in `textures/R6Font.utx`, in six strikes. `textures/R6HudFonts.utx` has seven
  more strikes of the same face, which fill the gaps between them.
- `À É Ü ñ` exist in every strike. `… → ◄ ►` exist in none.
- The menu ground, the red logo band and the emblem are **not in a package**. They are baked into
  plain TGA files in `backgrounds/`. The two textures the script names for them are black.

## Font object (class `Font`)
An export's data, in file order. "index" is the package format's compact index; the other numbers
are little-endian.

| Field | Type | Value in these files |
|---|---|---|
| properties | tagged list | only the end mark, the name `None`: 2 bytes in `R6Font`, 1 in `R6HudFonts` |
| page count | index | 4, or 1 in `Rainbow44`, `46`, `48`, `50` and `60` (see below) |
| for each page: texture | index (object reference) | the page's `Texture` export |
| for each page: glyph count | index | 64, or 128 in the three console fonts; 33 to 58 in those five |
| for each glyph: left, top, width, height | 4 x i32 (16 bytes) | texels in the page |
| characters per page | i32 | 64 or 128 |
| remap count | index | 0, or 260 in the three console fonts |
| for each remap entry: character, glyph | 2 x u16 | |
| is remapped | i32 | 0, or 1 in the three console fonts |

The data ends exactly there for all 23 fonts in the two packages.

- **Finding a glyph** when "is remapped" is 0: page = code / characters per page, glyph = the
  remainder. The code is the Latin-1 character code. All the caps strikes work this way.
- When it is 1, look the character up in the remap first (`SmallFont`, `MediumFont`,
  `ConsoleFont`). These three have `’` and `–` as well; the launcher does not need them.
- **Advance:** the glyph's width, plus the tracking. There is no kerning and no bearing: some
  glyphs have ink in their first or last column, so tracking 0 can make letters touch.
- **Height:** every glyph of a strike has the same height, the line height. Accents fit inside it.
  Drawing glyphs top-aligned puts them on one baseline.
- `Font` and page folder share a name: `Rainbow6_36pt` is both a `Package` export and a `Font`
  export. Look up by class **and** name; the first export with the name may be the folder.

### Strikes
"Cap" is the height of H in pixels. "Baseline" is the row under the caps, counted from the top of
the glyph. The width is the sum of the glyph widths of SETTINGS; add 7 times the tracking.

| Package | Object | Line height | Cap | Baseline | SETTINGS | Page sizes |
|---|---|---|---|---|---|---|
| `R6Font` | `Rainbow6_12pt` | 11 | 7 | 9 | 49 | 4 of 256x32 |
| `R6Font` | `Rainbow6_14pt` | 14 | 8 | 11 | 57 | 256x32, x64, x32, x64 |
| `R6Font` | `Rainbow6_15pt` | 15 | 9 | 12 | 61 | 4 of 256x64 |
| `R6Font` | `Rainbow6_17pt` | 16 | 10 | 13 | 71 | 4 of 256x64 |
| `R6Font` | `Rainbow6_22pt` | 21 | 12 | 17 | 89 | 4 of 256x128 |
| `R6Font` | `Rainbow6_36pt` | 35 | 21 | 28 | 147 | 4 of 256x256 |
| `R6HudFonts` | `Rainbow22` | 21 | 12 | 17 | 89 | 4 of 256x128 |
| `R6HudFonts` | `Rainbow24` | 23 | 14 | 19 | 97 | 4 of 256x128 |
| `R6HudFonts` | `Rainbow30` | 29 | 17 | 23 | 124 | 256x128, then 3 of 256x256 |
| `R6HudFonts` | `Rainbow32` | 31 | 20 | 26 | 131 | 4 of 256x256 |
| `R6HudFonts` | `Rainbow36` | 35 | 22 | 29 | 147 | 4 of 256x256 |
| `R6HudFonts` | `Rainbow40` | 38 | 25 | 32 | 163 | 4 of 256x256 |
| `R6HudFonts` | `Rainbow42` | 41 | 26 | 34 | 173 | 4 of 256x256 |

- `R6Font` also has `Arial_10pt`, `OcraExt_14pt`, `SmallFont`, `MediumFont` and `ConsoleFont`.
  They are other faces.
- `Rainbow44`, `46`, `48`, `50` and `60` in `R6HudFonts` have one page with a null texture and
  cannot be drawn. A reader must return an error for them, not panic.
- The main menu's items use `Rainbow6_36pt` (font slot 14 of the 1.60 script's root window).

### Which strike for which role
The nearest cap height to the launcher's design sizes in a 1280x720 window. Those sizes were set
with Liberation Sans Bold, whose caps are about 0.69 of its size.

| Role (px) | Wanted cap | Strike | Cap |
|---|---|---|---|
| Strip titles, tags, table heads (16) | 11-12 | `Rainbow6_17pt`, or `Rainbow6_22pt` where there is room | 10 or 12 |
| Buttons (16-19) | 12-13 | `Rainbow6_22pt` | 12 |
| Tabs (22) | 15 | `Rainbow24` | 14 |
| QUIT, RETURN, BACK (24), Setup Done title (26) | 17 | `Rainbow30` | 17 |
| PLAY (30, phone 28) | 19-20 | `Rainbow32` | 20 |
| Sub-screen title (52) | 35 | none at 1x | 26 (`Rainbow42`) |

**Not settled:** no strike is large enough for the 52 px title at 1x. `Rainbow30` at 2x has a cap
of 34, against 35 for Liberation Sans Bold. Its SETTINGS is 248 wide without tracking, and 255
with a tracking of 1 pixel on the screen (262 if the tracking is doubled too), against 255. That is
a whole-number scale, but the design draws at 1x in windows 720 to 900 high. `Rainbow42` at 1x
keeps to that and gives a title a quarter smaller.

### Characters
The same codes are real glyphs in all 13 strikes:

`20-7E`, `A1-A9`, `AE-B1`, `B4-B8`, `BF-FF` (hexadecimal, Latin-1).

- The rest are not usable. `00-1F`, `7F-A0`, `AA-AD` and `B3` draw a hollow box; `BA` is blank;
  `B2` is blank but for `Rainbow24`, where it has three faint texels in its first column; `B9` and
  `BB-BE` differ between strikes. Nothing in the object marks them, so the reader needs this list:
  return "missing" for a code outside it.
- `… → ◄ ►` are above FF and there is no remap. `85`, where Windows-1252 has `…`, is a hollow box.
  So are the curly quotes and the dashes at `91-97`.
- Consequences: cut a caps label without an ellipsis, or write three full stops. Draw arrows as
  icons. Use the straight `'` in WON'T START.
- Every character of the design's caps strings (`A-Z 0-9 ' ( ) + , - . / : ?` and space) exists.

## Texture object (class `Texture`)

| Field | Type |
|---|---|
| properties | tagged list, ended by `None` |
| mip count | index |
| for each mip: end offset | u32, the **absolute file offset** just past the mip's data |
| for each mip: data size | index |
| for each mip: data | bytes |
| for each mip: width, height | 2 x i32 |
| for each mip: width bits, height bits | 2 x u8 |

The size comes after the data, so read the data first. Nothing follows the last mip.

- `Format` (byte property; missing means 0) seen here: 0 = P8, 3 = DXT1, 5 = RGBA8, 7 = DXT3,
  8 = DXT5. An RGBA8 texel is stored B, G, R, A.
- `Palette` (object property) names a `Palette` export: `None`, then an index count (256), then
  256 entries of 4 bytes, **R, G, B, A**. Compressed textures carry one too; ignore it.
- Every font page has exactly one mip.

### Coverage in the font pages
Take the alpha channel as coverage and supply the colour yourself.

| Fonts | Format | Colour | Alpha |
|---|---|---|---|
| `Rainbow6_*` | DXT5 | white everywhere | smooth coverage |
| `Rainbow22`-`Rainbow42` | P8 | the palette is grey, entry n = (n, n, n, n) | smooth coverage |

Do not multiply the second kind's colour by its alpha: colour and alpha are both the coverage, and
the edges would turn dark.

For the `Rainbow6_*` pages the mip's data starts 69 or 70 bytes into the export. It moves with the
length of the properties, so parse them; do not use a fixed offset.

## Menu art

### Where it is not
`R6MenuBG.Backgrounds.GenericMainMenu0` (512x512) and `GenericMainMenu1` (128x512) are RGBA8,
one mip, and **black in every texel**. The script paints them as the menu's ground, side by side.
Before that it calls the native `LoadRandomBackgroundImage` with a sub-folder name (empty for the
main menu, `Option` for the options). That the native copies a TGA into these two textures, and
picks at random when a folder has more than one, is inferred from the name and the files:
**unverified**.

### Where it is
All 16 files in `backgrounds/` have the same layout: an 18-byte TGA header (no id, no colour map,
type 2, uncompressed), 640x480, 24 bits, **B, G, R**, rows from the **bottom up** (descriptor 0),
921,600 bytes of pixels from offset 18, then a 26-byte footer. There is no alpha.

| File | Content |
|---|---|
| `Main_menu_01.tga` to `Main_menu_06.tga` | main menu: ground, logo band, logo, emblem, publisher logos |
| `Option/Option_BG.tga` | options: header stripes, map ground, soft panel frames |
| `CampNew/`, `CampResume/`, `CreateGame/`, `Credits/`, `ModSelector/`, `Multiplayer/`, `OtherMission/`, `PracticeMission/` (`<folder>_BG.tga`), `Training/Training.tga` | the same for the other screens |

Boxes in a 640x480 picture with row 0 at the top; right and bottom are exclusive.

| Part | Source | Box or rows |
|---|---|---|
| Screen border, baked in | all | the outer 3 px; crop to (3, 3, 637, 477), which leaves 634x474 |
| Logo | any `Main_menu_*` | about (326, 12, 610, 118) |
| Red band | any `Main_menu_*` | red rows 45 to 83, softer grey stripes above and below to about row 114, full width |
| Emblem with its crosshair | any `Main_menu_*` | about (5, 5, 341, 341), centre about (176, 172) |
| Picture inside the emblem | differs per file | x 61 to 290, y 61 to 280 |
| Header stripes | `Option/Option_BG.tga` | rows 0 to 47; white lines at rows 1, 15 and 47 |

- The six main menu files are the same outside the emblem, so one of them gives everything else.
  88 % of the pixels are identical in all six.
- Header rows 0 to 45 are identical in six of the ten sub-screen files.

### What it means for the reader and the window
- The reader needs a TGA function beside `read_texture`. A function that takes a
  package and an export cannot reach this art.
- The logo and the emblem are opaque, painted on their ground. Either show the band strip whole,
  with the logo in it, or cut a matte at run time by comparing with the ground.
- There is no clean ground: the main menu has the emblem and logos on it, and each sub-screen has
  panel frames. In `R6MenuBG.utx`, `SingleMenu.SingleLeft/Right` are a
  plain grid with no map, and `Backgrounds.GenericLoad0/1` are a note to map makers.
  `CampNew_BG.tga` is the nearest: it has thin frame lines only. Compared with the other nine
  sub-screen files over all 640x480 pixels, where "the same" means red, green and blue each within
  2 of 255: 78.1 % of its pixels are the same in the best single file (`CampResume_BG.tga`), and
  91.3 % in at least one of the nine. Filling its lines from the others was not tried.
- A mod folder can have its own `Backgrounds` folder; file and folder names there differ in case
  (`Main_Menu_01.tga`, `Main_menu_01.tga`), so match without case on Linux.
- If any of this is missing, use a plain ground without game art.
