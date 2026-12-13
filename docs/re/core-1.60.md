# Raven Shield 1.60: package format and native table (RE notes)

Sources:
- the Steam 1.60 install (build 412) in `game/`
- Iron Wrath and the Community Edition pack
- UELib (UELib)
- furrycat's `rsmkcompat.c`

All addresses are VAs in the Steam 1.60 DLLs. Everything below is backed by the test suite (`cargo test --workspace`) unless marked otherwise.

## Package header

| Offset | Field | Notes |
|---|---|---|
| 0 | magic `0x9E2A83C1` | |
| 4 | version `u16` | **100 or 118.** 14 base-game assets are v100, for example `textures/Color.utx` and `animations/R6Birds.ukx`. |
| 6 | licensee `u16` | Seen: 4, 7, 8 (v100) and 8–14 (v118). Scripts use 14, most assets 13. |
| 8 | package flags `u32` | |
| 12 | name count, name offset, export count, export offset, import count, import offset | 6 × `u32`. **Always seek:** offsets vary (64, 68, 76), and 36 Community Edition packages store their tables at the end of the file. |
| 36 | GUID | 16 bytes |
| 52 | generation count `u32` | Then N × (`export_count`, `name_count`). There is no NetObjectCount at v118; UELib adds it only from v322. |
| … | `saved_build u32` | **Only when licensee ≥ 11.** It holds the Raven Shield build the package was saved with: 412 for the 1.60 scripts, 245–394 for assets. The original loader refuses packages whose build is newer than its own, which is why mappers reset it to 294 (game 1.0) with furrycat's tool. Our engine records the value and never rejects on it. |

Table entries (v100 and v118 are identical):
- **Name:** FString, then flags `u32`.
- **Import:** class package (compact index), class name (compact), package (`i32` object ref), object name (compact).
- **Export:** class (compact), super (compact), package (`i32`), object name (compact), flags (`u32`), serial size (compact), then serial offset (compact) only if size > 0.

## Leading block of every export

1. **State frame,** present only if the export flags include `RF_HasStack` (`0x02000000`):
   - node (compact), state node (compact)
   - probe mask `u64`, latent action `u32`
   - code offset (compact), only if node ≠ 0
   
   This layout is confirmed by the data (every export in 3,075 packages parses) and by UELib's pre-v566/v691 path. It was not read out of `UObject::Serialize`.
2. **UClass exports** (null class): struct data follows, so there are no tags here.
3. **All other exports:** standard UE2 tagged properties, ending in `None`.
   - The info byte packs the type in bits 0–3, the size code in bits 4–6 (`1,2,4,12,16,u8,u16,u32`) and the array flag in bit 7.
   - A struct name follows for Struct.
   - The array index is 1, 2 or 4 bytes. For Bool, the value is the array bit.

**Raven Shield quirk:** the tag size of an *array of structs whose elements are tagged-property lists* undercounts the data by 1–4 bytes.
- Examples: `R6InteractiveObject.m_StateList` and its nested `RandomSkins`. It affects 363 base, 39 Iron Wrath and 741 Community Edition exports.
- The true layout is `count` (compact), then `count` × (tags … `None`).
- The cause was not traced in `R6Engine.dll`.
- `props.rs` keeps the declared size unless the rest of the tag list then fails to parse, and records the real size in `PropertyTag::actual_size`.
- M1's typed property reader, which knows the array's inner type, should replace this heuristic.

## Native registration

Each exec native is exported by its MSVC name `?execX@Class@@...`, and its member pointer lives in a `.data` slot. There are two registration shapes:

- **`Core.dll`** inlines `GRegisterNative`. Each registration stub loads the member pointer from
  its `.data` slot, checks the current `GNatives[N]` entry, writes `N` to `GNativeDuplicate` when
  that check reports a duplicate, and stores the pointer in `GNatives[N]` (4 bytes per entry).
  Example: the stub at 0x101553b7 registers slot 0x101943b4, which holds `UObject::execAbs`
  (0x1011f630), as N = 0xBA (186). `GNatives` is at 0x101caa70 and `GNativeDuplicate` at
  0x101cea70. Tokens use the same shape: `execLocalVariable` goes into entry 0 (stub at
  0x10151c65).
- **Every other DLL** calls the imported `GRegisterNative` with two arguments, the index `N` and
  the slot. Example: Engine.dll's stub at 0x1051f970 registers slot 0x105f8a18
  (`AActor::execTrace`) as N = 0x115 (277), through the import cell at 0x105296f8.

`rs3 natives` (crate `rs3-re`) recovers both shapes. The output is in `data/natives-1.60.csv` (`dll,class,function,index,rva`). An empty index means the native is bound by name.

| DLL | Exec exports | Indexed | Name-bound |
|---|---|---|---|
| Core | 280 | 233 | 47 |
| Engine | 360 | 228 | 132 |
| R6Engine | 90 | 90 | 0 |
| R6Game | 24 | 24 | 0 |
| R6GameService | 39 | 38 | 1 |
| IpDrv | 26 | 1 | 25 |
| R6Abstract | 5 | 4 | 1 |
| R6Weapons | 2 | 2 | 0 |
| Editor | 14 | 0 | 14 |
| Fire, D3DDrv, WinDrv, Window | 0 | – | – |

No index is registered twice across DLLs.

**Script declarations vs DLL registrations:**
- All 161 indexed natives declared in the 1.60 `Core/Object.uc` (UELib decompile) are registered at the same index in 1.60 `Core.dll` (`game_cross_check_script`; also checked against `data/natives-1.60.csv`).
- R6GameService exports 39 exec natives in 1.60, and the 1.60 script declares 39 `native` functions in that package.
- `UObject::execReturn` is not exported by the 1.60 `Core.dll`.

## Bytecode token table (`GNatives[0x00..0x5F]`, from `Core.dll`)

The values match UE2's `EExprToken`, plus 0x40–0x45 (dynamic arrays, debug info, delegates).

| | | | |
|---|---|---|---|
| 0x00 LocalVariable | 0x01 InstanceVariable | 0x02 DefaultVariable | 0x05 Switch |
| 0x06 Jump | 0x07 JumpIfNot | 0x08 Stop | 0x09 Assert |
| 0x0A Case | 0x0B Nothing | 0x0D GotoLabel | 0x0E EatString |
| 0x0F Let | 0x10 DynArrayElement | 0x11 New | 0x12 ClassContext |
| 0x13 MetaCast | 0x14 LetBool | 0x16 EndFunctionParms | 0x17 Self |
| 0x19 Context | 0x1A ArrayElement | 0x1B VirtualFunction | 0x1C FinalFunction |
| 0x1D IntConst | 0x1E FloatConst | 0x1F StringConst | 0x20 ObjectConst |
| 0x21 NameConst | 0x22 RotationConst | 0x23 VectorConst | 0x24 ByteConst |
| 0x25 IntZero | 0x26 IntOne | 0x27 True | 0x28 False |
| 0x29 NativeParm | 0x2A NoObject | 0x2C IntConstByte | 0x2D BoolVariable |
| 0x2E DynamicCast | 0x2F Iterator | 0x32 StructCmpEq | 0x33 StructCmpNe |
| 0x34 UnicodeStringConst | 0x36 StructMember | 0x37 DynArrayLength | 0x38 GlobalFunction |
| 0x39 PrimitiveCast | 0x40 DynArrayInsert | 0x41 DynArrayRemove | 0x42 DebugInfo |
| 0x43 DelegateFunction | 0x44 DelegateProperty | 0x45 LetDelegate | |

These indices have no registered handler, so they are handled inside the interpreter or unused, as in UE2: 0x03, 0x04 (Return), 0x0C (LabelTable), 0x15, 0x18, 0x2B, 0x30, 0x31, 0x35, 0x3A–0x3F, and 0x46–0x5F. Confirm against `UObject::ProcessInternal` in M3.
