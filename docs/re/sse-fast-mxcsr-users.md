# Who reads or writes MXCSR in the 1.60 build 412 DLLs

`RS3_SSE_FAST` (on by default) keeps the sticky exception flags (MXCSR bits 0 to 5) of inline SSE
arithmetic out of the guest's MXCSR. That is only safe if no game code branches on them. A first
byte scan said `stmxcsr` appears only in `msvcr71.dll`; a second scan over `game/system/*.dll`
(opcode `0F AE`, ModRM /3 and /2, memory forms) also hit three more files, and a
disassembly search for `stmxcsr` confirmed them:

| DLL | Sites | What the code does |
|---|---|---|
| `msvcr71.dll` | 13 `stmxcsr` to a stack slot (the CRT; the function names are inferred, not checked) | Reads the status word for the C runtime's own `_status87`/`_clearfp` and exception-mask checks. No `ldmxcsr`. The game's float math does not call these on its hot paths (the engine uses x87 `fnstcw` checks and its own `appRound`). |
| `SNDDSound3DDLL_VSR.dll`, `SNDDSound3DDLL_ret.dll` | 1 each, one function (`0x10039885` / `0x100258d5`) | A one-off SSE probe. It saves MXCSR, masks its low byte with all ones and loads it back, so MXCSR is written back unchanged. Inside the function's SEH frame it then divides zero by zero with packed SSE, waits for the FPU and returns. It tests that SSE executes and that its invalid-operation does not trap; it never looks at the flags. |
| `binkw32.dll` | 2 `stmxcsr` to a stack slot (`0x30009f30`, `0x30009f6c`) | The compiler's floating-point environment check: it tests whether all the exception masks (0x1F80, the control bits) are set, then compares the x87 control word with 0x7F or 0x27F. It selects a code path from the control bits; the sticky flags are not read. |

`ldmxcsr` appears only in the two sound DLLs' probe above (the disassembly search finds no `ldmxcsr` in
`binkw32.dll`; the byte scan's one hit there is a false match). So the claim "no game logic reads
the sticky flags" holds, but "only the CRT uses `stmxcsr`" was wrong. The control bits matter in
`binkw32` (it must see 0x1F80) and the guest's MXCSR starts at 0x1F80, so it takes its fast path
as it does natively.

Mods' native DLLs (`R6ModernMenus`, `R6HitMarker`, ... ) were not scanned here.

The other half of the guarantee is the *host* thread: the inline forms run on the host's MXCSR, so
their result bits are the guest's only while the host thread is at 0x1F80. The translator pins it
on every guest entry (`x86_jit::pin_host_mxcsr`); `live.json` `jit.mxcsr_repairs` counts the times
it had to (0 expected). Tests: `crates/x86-jit/tests/sse_fast_hw.rs`.
