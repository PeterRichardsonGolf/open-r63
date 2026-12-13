# SNDDSound3DDLL sub_1c810: not a software 3D mixer

Question: does `SNDDSound3DDLL_ret.dll` mix 3D voices in software because our `dsound` reports
no hardware 3D, so that `sub_1c810` (1.24 ms per frame on our game thread) would vanish if we reported hardware voices?

**Verdict: REFUTED.** `sub_1c810` is an ADPCM sample decoder, not a mixer. Nothing in it or its
caller reads DirectSound caps. Reporting hardware 3D would not remove it.

Labels: V = verified by reading the shipped code (static, nothing run); U = unverified.
RVAs are image offsets in `SNDDSound3DDLL_ret.dll` (image base 0x10000000, so RVA 0x1c810 is
address 0x1001c810). Which of the `_ret` / `_VSR` builds the run loads: U (the profile name only
says `SNDDSound3DDLL`; the `_ret` file was read).

## What sub_1c810 is

- V: one thiscall routine, RVA 0x1c810, about 5 KB, one stack argument. It works on a
  stream/resource object: a format record at `this+0x50` (channel count, sample count per block,
  codec kind, sample-width info), a source block at `this+0x78`, an output block at `this+0x70`,
  decoder state at `this+0x54`/`+0x64`/`+0x6c`.
- V: first it grows two scratch buffers (`this+0x70`, `this+0x78`, four bytes per sample) with the
  SND allocator from `SNDext_ret`. Its only two error strings are out-of-memory messages, one for
  each buffer.
- V: then it switches on the codec kind (six cases) and, per channel layout (mono, stereo, more
  than two channels), calls one of two decoder helpers picked at entry by a mono/stereo flag
  (RVAs 0x1c250/0x1c790 and 0x1c640/0x1c710). It packs the results into 16-bit stereo words.
- V: one case is an inline MMX loop with an adaptive step: table lookups, a step size clamped to
  0x10f..0xa00, a running predictor. That is an ADPCM decode.
- V: the DLL's error strings confirm ADPCM: they cover the channel counts ADPCM allows (1, 2, 4 and
  6), a 4-bit "separate" ADPCM variant as the only one for more than two channels, and an ADPCM file
  that is too old and must be recompressed.
- V: it contains no 3D maths, no pan or attenuation, no resampling of the 3D voice, and no call
  into any DirectSound interface. Its only calls are the allocator, the error printer and the two
  decoder helpers.

Class: a per-block compressed-to-PCM decoder (a "stream decoder"). It is a codec, not a mixer, not
a pan/attenuation step, and not a resampler.

## Who calls it

- V: exactly one caller, inside `fcn.1001b750` (RVA 0x1b750; the call is at RVA 0x1bf02, in the
  body that follows that function's size-315 head). `fcn.1001b750` is itself called once, at RVA
  0x1ba9e, from the code that also prints the ADPCM "too old" and channel-count errors. So the
  chain is: resource/stream setup or fill path, then ADPCM block decode.
- V: the condition is the resource's codec: it runs for ADPCM resources, on the channel/size
  paths above. It does not depend on a DirectSound result.
- U: whether the fill runs per streamed chunk (music, dialog) or at resource load for ADPCM
  effects. The "streaming" error strings and the `GetData` text suggest the stream-fill path.
  The caller above `fcn.1001ba9e` was not traced.
- U: on native, the decode runs on one of the DLL's own worker threads (it imports `CreateThread`,
  `timeSetEvent`, `WaitForMultipleObjects`), so it shows up off the game thread. Our runtime
  runs guest threads cooperatively inside the frame (`docs/devenv.md`, the `threads_ms` phase),
  and the profile joins them under the game thread. That would explain "native 0.00, ours 1.24"
  without any behavior difference. The compare note's own native number is the game thread only.

## Where the software-vs-hardware question actually lives

- V: the DLL imports only `DirectSoundCreate8` from DSOUND and `Ordinal_6` from EAX.DLL (called
  first in the init at RVA 0x197f0; U: that it is `EAXDirectSoundCreate8`-like, name not checked).
  After that it sets cooperative level `DSSCL_PRIORITY`, creates a primary buffer (flags 0x11,
  which is 3D-capable primary), queries the 3D listener, and creates secondary buffers
  (flags 0x80e8 on the stream buffer). All 3D pan/attenuation is left to DirectSound.
- V: the DLL uses the EAX property-set paths through `IKsPropertySet` (`Set` at vtable +0x10,
  `QuerySupport` at +0x14) and logs an "EAX not supported" error when that fails. It exports
  `SND_fn_vDisableHardwareAcceleration`, `SND_fn_ulGetNbHWVoiceSxd` and `SND_fn_bIsEAXCompatible`.
- U: no call to `IDirectSound::GetCaps` (vtable +0x10 on the DS object) was found in the init
  at 0x197f0. Only that init and the EAX paths were read; the rest of the DLL was not swept for
  a GetCaps call or a use of `ulGetNbHWVoice` beyond its wrapper (RVA 0x252d0 forwards to
  0x7ab0).
- V: so the DLL has no in-DLL software 3D mixer to fall back to. The hypothesis premise (a
  guest software mixer chosen by caps) is false for `sub_1c810`.

## What our dsound reports

- V: `crates/dsound/src/objects.rs`, `ds_get_caps`: reports continuous-rate plus all primary and
  secondary mono/stereo/8/16-bit flags, 64 for each of the max-buffer counts (offsets 20..40),
  min/max rate 100 and 100000, zero for the rest. It reports no `DSCAPS_CERTIFIED`, and the
  hardware free-memory and buffer fields stay zero beyond the 64s above.
- V: `CTRL3D` on a secondary buffer gives it an `IDirectSound3DBuffer8` (`objects.rs` QueryInterface
  path); the 3D and listener methods exist.
- U: whether the 64s sit at `dwMaxHwMixingAllBuffers`/`dwMaxHw3DAllBuffers` offsets as the
  DirectSound 8 struct defines them; the offsets were taken from the code, the struct layout
  from memory.
- U: DSOAL's exact answers were not read for this note (reference tree not opened; not needed
  for the verdict).

## What this means for the 1.24 ms

Nothing in dsound caps changes it. To move the cost, one of these (all U, none tried):

1. Replace `sub_1c810` with a host decoder (HLE the routine). It must produce bit-identical
   16-bit output, including the stereo packing and the state it leaves in the object
   (`this+0x20`, `+0x28`, `+0x04` of the decoder state), or later blocks drift.
2. Run the decode on another host thread: not possible while the guest thread is JIT-executed
   inside the frame loop, unless the whole stream thread is moved off.
3. Pre-decode ADPCM at resource load (changes timing, not output; riskier for streams).

Our host mixer is not involved either way: it receives the decoded PCM through the buffer
`Lock`/`Unlock` path the DLL uses.

## Equality check

Any change of option 1 or 3 must keep the audio hash equal (see
`docs/devenv.md`): same scene, same frames, audio hash before and after. A decoder that is
equal in the hash over the whole scene, plus a unit test over synthetic ADPCM blocks built by
us (no game bytes, no game hashes in git), is the bar.
