# The Community Edition `R6DeathCam_DARE.dll`: what its hot code is

Static analysis of the pack's native mod (module size 0x67000, image base 0x10000000 in the file).
All offsets are RVAs. The name is misleading: no kill-cam logic sits in the hot path.

## What the module is

- It exports the DARE sound-engine API (`SND_fn_*`, `_SND_fn_*Sxd@N`: events, sound requests, banks,
  streams, EAX options, slow-motion factor) and imports a second DLL (`SNDext_ret`) for file, memory
  and async-stream services. The kill cam's slow motion comes in through `SND_fn_bSetSlowMotionFactor`.
  The engine is a **software mixer that feeds one streaming DirectSound buffer**.
- Imports of interest: `DirectSoundCreate8`, `timeSetEvent`, `CreateThread`, `GetMessageA`,
  `PostThreadMessageA`, `WaitForSingleObject`/`WaitForMultipleObjects`, `Sleep` (one use, in a
  wait-for-value helper), `QueryPerformanceCounter`.

## What runs every frame

1. A driver thread (thread proc at 0x19660) installs a **one-shot `timeSetEvent`, 10 ms delay**, and
   pumps a message loop. The timer callback (0x19710) takes the driver mutex, runs the per-voice
   request pass (0x177b0), then the buffer fill (0x19270), and **re-arms itself with another 10 ms
   one-shot**. So the cadence is at most 100 calls a second, and our frame-driven `fire_timers`
   gives at most one per frame and one per 10 ms.
2. The buffer fill asks the secondary buffer for its play cursor (`GetCurrentPosition`, vtable slot 4),
   works out how many bytes have been played since the last fill, rounds down to 1024, mixes exactly
   that much, and `Lock`s/copies/`Unlock`s it. **It produces audio in proportion to wall-clock time
   as the play cursor advances; there is no spin and no busy wait.** Our `dsound` play cursor follows
   the wall clock (`pump_now`), so the rate is the native rate.
3. The mix itself is per voice. The function at 0x1c810 picks one of two resampler variants through a
   function pointer pair, then runs, per group of samples, **hand-written MMX**: pitch/step clamps
   (0x10f..0xa00), a four-tap smoothing of the left/right gains, and the delay-line clamps (0x300 /
   0x3c0) of an inter-aural-delay (HRTF-style) path. Blocks 0x1ce71 and 0x1d257 are the same loop body
   for two channel layouts and hold ~58% of the DLL's samples in a slower machine's profile (3583 samples in
   total, 2.70% of the run).

## Verdict

Not wasted work and not a spin. It is real DSP at the real rate; it only looked expensive because
**every MMX integer instruction that is not a plain add/logic/shift was lowered to a call** (a pure
helper that loops over lanes with closures), and this loop body has about a dozen of them per
iteration (`pmullw`, `pmulhw`, `pmaddwd`, `paddsw`, `paddusw`, `psubsw`, `pcmpgtw`, `punpcklwd`,
`packssdw`).

## Fix

`crates/x86-jit/src/mmx.rs`: those ops now lower to inline Cranelift IR (vector lanes for the
saturating and multiply ops, compares and packs; shifts and masks for the unpacks). Every result bit is
still checked against the reference semantics by `tests/mmx_lowering.rs`. `RS3_MMX_VEC=0` returns to
the helper lowering. `pmulhuw` and `psadbw`/`pavg*`/`pmin*`/`pmax*` still use the helper:
Cranelift has no `umulhi` for 16-bit vector lanes on x86-64, and the rest are rare.
