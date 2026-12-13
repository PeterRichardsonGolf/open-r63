# The 1.60 HUD weapon and team panels

Read from 1.60 `R6Game.dll` and `Engine.dll`, the 1.60 class headers, and the
fonts in `textures/R6Font.utx`. Offsets are 1.60 build 412. Written to answer a play mark
(Embassy, Community Edition profile): a long weapon name wrapped onto the ammo count, a one-bar magazine
icon, and a team shown as four hollow red circles with `---`.

## Where it is drawn
- All three panels come from native `AR6HUD::execDrawNativeHUD` (R6Game.dll +0xceb0), called from
  `R6HUD.DrawHUD`. CE HUD subclasses (`OpticsHUD`, `OpenHUD`, `OpenRender`) still reach it through
  `super.DrawHUD`; none of them redraws these panels.
- The HUD works in an 800x600 virtual space. Each frame it sets the canvas stretch to
  `SizeX/800, SizeY/600` (`UCanvas::SetStretch`, Engine.dll +0x883f0, writes +0x94/+0x98). At
  1920x1080 that is 2.4 by 1.8.
- `AHUD` font slots: `m_FontRainbow6_14pt` +0x3ec, `_17pt` +0x3f0, `_22pt` +0x3f4, `_36pt` +0x3f8.
  `HUD.PostBeginPlay` loads them from `R6Font.Rainbow6_*pt`.
- `UCanvas` vtable slots used: +0x78 `_DrawString`, +0x7c `WrappedDrawString`,
  +0x80 `WrappedStrLenf`, +0x84 `WrappedPrintf`, +0x88 `SetClip`.

## Weapon name
- The text is the weapon's `m_WeaponShortName` (weapon +0x4a0). When `m_SelectedWeaponGadget`
  (weapon +0x4e0) is set, the HUD appends `" + "` and the gadget's `m_GadgetShortName`
  (gadget +0x3bc).
- It is drawn centred with `WrappedPrintf` in the 14pt font, inside a clip box 156 wide and 32
  high at (0, 557) in virtual units. The clip is set back to the full 800x600 afterwards.
- `SetClip` (Engine.dll +0x881d0) stores the box as given, in virtual units, and zeroes CurX/CurY.
- `WrappedPrint` (Engine.dll +0x8b180) adds up each glyph's `USize` from the font, plus the
  canvas `SpaceX`, all unscaled, and breaks at the last space once the sum passes `ClipX`.
  Following lines start one glyph height lower.
- The stretch scales only the drawn glyphs, so the wrap decision does not depend on the
  resolution. It depends only on the string, the 14pt font and the 156-unit box.
- `Rainbow6_14pt`: 4 pages of 64 glyphs, each 14 high. Widths of some names:

  | Text | Width (units) |
  |---|---|
  | `MK 18 + HHS-1` | 93 |
  | `HK416A5 + S + HAMR` | 134 |
  | `HK416A5 + S + Eotech` | 134 |
  | `HK416A5 + S + Eotech 2018` | 173 |

  The same string in `Rainbow6_12pt` is 151 wide.
- So `HK416A5 + S + Eotech 2018` breaks after `Eotech`. `2018` goes 14 units lower (y 571), which
  overlaps the ammo count (36pt at y 569, and the magazine count in 22pt at y 578). The stock game
  does this with any name over 156 units.
- EnhancedRS3's widescreen HUD (the CE pack ships it) does not change the wrap. It moves CurX
  and ClipX together to anchor the panel, and draws sharper glyphs from a larger Rainbow6 size
  only at draw time. The measurement still uses the 14pt widths against 156.
- The long name comes from CE's `optics20_d` "2018 legacy" optics. Their base class puts `S + ` in
  front of `GadgName` to make the gadget short name when the weapon is suppressed. `LegacyHolo`'s
  `GadgName` is `Eotech 2018`. The modern optics use short names (`HAMR`, `XPS3`, ...) and fit.

## Magazine icon (rate of fire)
- The icon next to the ammo count shows the rate of fire, not the magazine. It is drawn from
  `R6HUD.HUDElements` at U 500. Its height depends on `AR6Weapons::m_eRateOfFire` (weapon +0x521):
  0 (single) uses 24, 1 (three-round) uses 44, and 2 (full auto) uses 64.
- So a single bar means single fire. The CE HK416A5 and MK18 classes both default to
  `m_eRateOfFire=0`, so a bar stack means the player switched to full auto.
- Gadgets (`AR6Gadget` subclasses) skip the icon. Weapons with flag bit 0 at +0x3a0 draw only
  the count.

## Other-team panel
- `AR6HUD::DisplayOtherTeamInfo` (R6Game.dll +0xc340) draws up to two other teams, bottom right.
  The second one is 40 units higher. Which teams show depends on the player's team index:
  0 shows teams 1 and 2, 1 shows teams 0 and 2, and 2 shows teams 0 and 1.
- It draws one dot per member, `m_iMemberCount + m_iMembersLost` in all (team +0x3a4, +0x3c4).
  Each dot's V in `HUDElements` is 8 times the member's `m_iTeamHealth` entry, the entry capped at 2
  (team +0x3b4): green while healthy, then wounded, and the hollow red ring when incapacitated
  or dead.
- The status line is from `m_eTeamState` (team +0x39e). `TS_Retired` (21) prints `---`.
  `R6RainbowTeam` retires a team once it has no members left. So four red rings over `---` mean
  the whole team is down. That is game state, not a drawing fault.
