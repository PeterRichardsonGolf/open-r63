# How 1.60 Core.dll enters a script function (RE notes)

What the script profiler (`crates/rs3-launch/src/devenv/script_prof.rs`, hooks in
`crates/rs3-launch/src/hle/script_calls.rs`) relies on. From the Steam 1.60 `Core.dll` (build
412, image base `0x10100000`) and `Engine.dll` (base `0x10300000`), and checked
against the UT432 Core headers in the 1.60 C++ class headers. Addresses are VAs.

## The entry points

| Function | VA | Convention | What it does |
|---|---|---|---|
| `UObject::CallFunction(FFrame&, void* Result, UFunction*)` | `0x101228c0` | thiscall, virtual, callee pops 12 bytes | Every call from bytecode to a function (the virtual and final function opcodes). |
| `UObject::ProcessEvent(UFunction*, void* Parms, void* Result)` | `0x10122ab0` | thiscall, virtual, callee pops 12 bytes | Every call from native code into script: `eventXxx` wrappers, timers, console `CallFunctionByNameWithArguments`. |
| `AActor::ProcessEvent` | `0x10370c00` (Engine) | | Skips the call when the actor's level is being torn down or the garbage collector runs, otherwise tail-jumps to `UObject::ProcessEvent` through the import. |
| `UObject::ProcessInternal(FFrame&, void* Result)` | `0x1011bb00` | thiscall, callee pops 8 bytes | Runs a function's bytecode: the opcode loop through `GNatives`. `UFunction::Bind` stores it as the `Func` of every script function. |

How `CallFunction` branches on the `UFunction`:
1. `iNative` (the word at `+0x78`) is not zero: it calls `Func` (`+0x84`) on the caller's frame
   and returns.
2. `FUNC_Native` (bit `0x400` of `FunctionFlags`, `+0x74`): it asks the virtual at vtable
   `+0x1c` (`ProcessRemoteFunction`) first, then calls `Func`. A remote call (a client in a
   network game) isn't run here.
3. Otherwise, a script function: it zeroes a locals block of `PropertiesSize` (`+0x44`) bytes
   on the stack, builds a new frame on its own stack, evaluates the parameters from the
   caller's bytecode, and calls `ProcessInternal` directly (not through `Func`), then destroys
   the out-parameters.

`ProcessEvent` returns without running anything when:
- `GIsScriptable` is 0;
- the function's name is a probe event (name index 300 to 363) that the object's state frame
  doesn't enable;
- the object is pending kill (vtable `+0x30`);
- `iNative` is set;
- or a native function is sent remotely.

Otherwise it builds a frame, copies the parameters in, and calls `Func` (an indirect call through
the `UFunction`'s `+0x84` at `0x10122bfc`, with the `UFunction` in ESI). It then copies the
out-parameters back and destroys the parameters.

Bytecode that calls a native by its opcode (`iNative`, for example most math, `Trace` and
`Spawn`) goes straight through `GNatives` from `ProcessInternal`'s loop. It never reaches
`CallFunction`.

## `GScriptCycles`

`ProcessEvent` is the only writer.
- On the outermost entry (the nesting count `GScriptEntryTag` goes 0 to 1) it subtracts
  `rdtsc`.
- On the matching exit it adds `rdtsc` minus 34.
- So `GScriptCycles` is the time spent in native-entered script, outermost calls only, between
  the filters above and the end of the parameter cleanup.
- The main loop moves it into the `Game Script` stat at each frame's end and zeroes it (see
  `fstats-1.60.md`).
- Script run from latent state code (`UObject::ProcessState`, `AActor::ProcessState`) without a
  `ProcessEvent` isn't in it.

## `UFunction` fields used

| Field | Offset | Seen in |
|---|---|---|
| `UStruct::PropertiesSize` | `0x44` | The locals size `CallFunction` and `ProcessEvent` allocate. |
| `FunctionFlags` | `0x74` | Both test `0x400` (native). `ProcessInternal` tests `0x20`. |
| `iNative` | `0x78` (word) | Both branch on it. |
| `ParmsSize`, `ReturnValueOffset` | `0x7e`, `0x80` (words) | `ProcessEvent`'s parameter copies. |
| `Func` | `0x84` | The member-function pointer both call. |

A function's `Outer` (`0x18`) is its class, or a state whose `Outer` is the class. The class's
`Outer` is its package. A function object's class is the class named `Function`.

## No frame chain

The 1.60 `FFrame` is the UT432 one: the output-device vtable, then `Node`, `Object`, `Code` and
`Locals` (0x14 bytes). Both builders above fill exactly those five dwords. There is no
previous-frame link. Guest frames keep EBP chains, but the JIT holds guest registers in host
registers while it runs. So the innermost script function can't be read from guest memory when
the sampler's signal arrives.

## What the profiler hooks

Its two call-outs are installed only while the profiler is on. Each is checked against build 412's
bytes first, so a different build stays unhooked.
- **`CallFunction`'s entry** (its first 5 bytes: two frame-setup instructions, nothing PC-relative).
  It becomes a jump to a host function. The function counts the `UFunction` (the third argument),
  then runs a copy of those 5 bytes and jumps back to `+5`.
  - This counts script functions and natives without an opcode number. Natives called by opcode
    aren't counted.
- **`ProcessEvent`'s call of `Func`** at `+0x14c` (the 6-byte indirect call above). It becomes a
  jump to a host function that counts ESI, then makes the call itself.
  - Only events that run are counted, not the ones the filters drop.
- **Both entries replace the return address** with a host thunk. The thunk pops a host-side
  shadow stack and returns to the real address.
  - There is one shadow stack per guest thread (the OS layer's current thread id). The top of
    the running thread's stack is the innermost script function, and the 1 kHz CPU sampler
    reads it.
  - A guest exception (SEH) can unwind past a followed function, so its frame never sees its
    return. Two rules keep such a dead frame from catching a later return:
    - **On entry:** a new call drops every frame of its thread whose return slot is at or
      below the new one. A live caller's slot is always above its callee's, so those frames
      are dead. They're counted as `unwound`.
    - **On return:** every frame of the thread whose slot is below the stack pointer pops, and
      the shallowest of them is the one returning. The rest are dead and counted as
      `unwound`. Each thread's frames hold strictly falling slots, so this is exact.
  - **A return its own thread doesn't hold:**
    - A frame is taken from another thread's stack only if the return fits it exactly: the
      stack pointer after its return, which pops 12 or 8 bytes. That counts as a mismatch.
    - The profiler then logs one `warn` and turns off: the call-outs come out, and frames
      already running still return through the thunk to their real addresses.
    - The run goes on. A return that no stack holds at all would have lost its address. Only a
      jump to the thunk without a call-out's frame can do that, and that ends the run with an
      error.
  - The shadow stack holds at most 4096 frames per thread. Script recursion stops at 250
    (`ProcessInternal`'s check), so this is far above what a run needs.

## Checked in runs

- **Training > Basics** (debug build, 1320 frames): 225,894 calls, deepest shadow stack 29, no
  frame unwound, every pointer named. In the mission the sampled script time was 3.37
  ms/frame against `GScriptCycles`' 3.47.
- **Embassy with the Community Edition profile** (release build, 9602 frames): 14.0 million calls
  (1,538 a frame in the level), 1,737 functions, deepest 45, none unwound, none unnamed.
  Sampled script time was 4.69 ms/frame against `GScriptCycles`' 4.07. The sample also holds
  bytecode calls that no `ProcessEvent` encloses (latent state code calling functions), and it
  measures CPU time where `GScriptCycles` measures wall time.

## Cost

`tests/script_prof_cost.rs` (ignored, release): a guest loop of calls into a function with
`CallFunction`'s entry bytes took 3.4 ns a call without the call-outs and 29.7 ns with them, so
26.4 ns per script call (two host entries and a map increment).
- At Embassy's 1,538 calls a frame, that's about 0.04 ms a frame, about 0.3% of the box's 12-15 ms
  frames.
- An Embassy A/B of `cpu_p50` (profiler off against on, 3 rounds, then 3 more pinned) on the
  shared machine couldn't resolve it. Load from other jobs moved single runs by 3 to 20 ms
  either way. A slower-machine A/B would settle it.

## Gaps

- Latent state code (`ProcessState`) has no `UFunction` frame. Its time is "outside script" unless
  it calls a function.
- Natives called by opcode are timed as part of the calling script function. They aren't counted.
- The thread id comes from the OS layer's scheduler. A return seen under the wrong id is the
  mismatch case above: the profiler stops instead of guessing.
