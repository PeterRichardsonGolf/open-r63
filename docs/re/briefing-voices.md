# Briefing voices and the clean-up of the sound banks (1.60)

Why the voices of a campaign briefing were silent, or stopped after a word, with Community Edition's
gun sound mods. `DareAudio.dll` of build 412; the pack ships the same file.

## What the game does
- `R6MenuIntelWidget.ShowWindow` adds the mission's voice bank (`m_AudioBankName`, for example
  `Voices_MenuMiss1`) as `LBS_Gun`, asks for `FinalizeLoading`, marks the gun banks with
  `SetBankSound(BANK_UnloadGun)` and then plays the first voice in `SLOT_Speak`.
- `FinalizeLoading` (1604) is a call to `UDareAudioSubsystem::CleanUp` (RVA 0x61b0). For each bank:
  state 0 is loaded (and becomes 1), state 1 is left alone, and state 2 has its playing sounds stopped
  (`StopSoundPlaying`), is unloaded and leaves the list.
- `SetBankInfo` (RVA 0x5710) sets state 2: for `BANK_UnloadGun` on the banks of kind 3, for
  `BANK_UnloadAll` on every bank whose kind is not 0.
- So the voices are marked from the start. In the stock game nothing asks for a clean-up before the
  player leaves the page, and `AddSoundBank` takes the mark away when the page opens again.

## What the pack adds
- OpenRVS replaces the page. With `bUseMPModsInSinglePlayer=True` in `OpenRVS.ini` (as the pack ships it)
  its `ShowWindow` runs the stock one and then spawns the mods of `ServerActors`.
- The gun sound mods add their banks as they spawn and call `FinalizeLoading`. The voice that was
  started a moment before is stopped, and all voices of the briefing are unloaded: the buttons for the
  other speakers are silent too.
- Seen in a recorded sound trace: with the option on, none of the three voice buffers is ever played.
  With it off, the first one plays when the page opens and the second one when its button is clicked.
- Not checked: the original game with the pack. The code is the same, so it should do the same.

## Layout
| Where | What |
|---|---|
| `UDareAudioSubsystem` +0x34 | sounds that play: an array of pointers to {`USound`, actor, request, slot} |
| `UDareAudioSubsystem` +0x40 | banks: a map with pairs of 0x14 bytes, the bank's pointer at +0x10 |
| bank +0x0 / +0xc / +0x10 | name (a string) / state / kind (`ELoadBankSound`) |

## The fix
`crates/rs3-launch/src/voicebank.rs` hooks `CleanUp`. A marked bank of kind 3 with a sound playing in
`SLOT_Speak` counts as loaded for that one clean-up and is marked again after it. Leaving the page stops
the voice, so the next clean-up drops the bank as before. `RS3_VOICE_BANK=0` turns it off.
