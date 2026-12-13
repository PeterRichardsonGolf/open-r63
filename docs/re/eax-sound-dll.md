# EAX in the 1.60 sound layer (EnhancedRS3 parity, group 3)

Notes for the EAX audio layer. Checked 2026-12-05 on
`game/system/SNDDSound3DDLL_ret.dll` (base 0x10000000; the `_VSR` build carries the same GUID set).

- The DLL carries the property-set GUIDs of EAX 1, 2 and 3 in `.rdata` (0x10042e30-0x10042e8f), but code
  references only the **EAX 3.0** pair: the listener set (0x10042e70, 5 references) and the buffer set
  (0x10042e80, 2 references). EAX 1 and 2 GUIDs are linked in and unused. No EAX 4/5 context GUID.
- Listener: property 1 (`ALLPARAMETERS`), data size 0x70 = 112 bytes = the EAX 3 listener block (28
  dwords), from a hidden "dummy listener" secondary buffer (`IKsPropertySet` queried from it). Three code
  paths set it: the current reverb, a transition (the DLL's own strings name `m_lCurrentEAXReverb`,
  `m_lTransitingEAXReverb` and an `m_EAXDisabledPreset`), and the "EAX off" preset. So the game cross-fades
  environments itself and sends whole blocks; we only render what it sends.
- Buffer: property 7 (EAX 3 `ROOM`, one `long` in millibels) per voice; the second reference is a
  `QuerySupport`-shaped call (the constant 1, a pointer and the GUID as its arguments). No
  obstruction, occlusion or exclusion property is referenced: the engine does occlusion itself
  through volume (`Actor.SoundOcclusion`, Engine/Actor.uc:133-138, 487).
- Gate: the DLL exports `SND_fn_bIsEAXCompatible` and `SND_fn_bEnableEAX`; its strings include a log
  message for a sound card without EAX support. The menu's EAX box
  (R6Menu/R6MenuOptionsSound.uc:82-138, 390-410) is greyed unless `R6GameOptions.EAXCompatible`; the
  choice is `R6GameOptions.EAX` (Engine/R6GameOptions.uc:58, 69), `EAX=False` in the stock
  `DefUser.ini` (line 672).
- Ours today: `IKsPropertySet` objects exist; `Set` records (GUID first dword, id, count, last data) for
  telemetry (`crates/dsound/src/objects.rs:742-761`, `dsound::eax_summary`); `Get` returns zeros;
  `QuerySupport` answers get and set for anything (objects.rs:777). Nothing is rendered.
- Not known yet (to read from a run's `eax_summary` with the box ticked): which environments and Room
  values the stock maps send, how often transitions arrive, and whether the DLL reads anything back with
  `Get` (it would see zeros today).
