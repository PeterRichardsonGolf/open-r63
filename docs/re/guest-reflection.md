# Guest reflection in 1.60 Core.dll (RE notes)

What the host reads to name objects and read script properties of the running game
(`crates/rs3-launch/src/devenv/guest_reflect.rs`). Everything is from the Steam 1.60 `Core.dll`
(build 412, image base `0x10000000`), checked against the 1.60 headers in
the 1.60 C++ class headers and the UT432 Core headers there. Addresses are VAs.

## Exports used

| Export | VA | What |
|---|---|---|
| `?GObjObjects@UObject@@0V?$TArray@PAVUObject@@@@A` | (data) | The object table: a `TArray` of object pointers (data, count, max). A freed object's slot is set to null. |
| `?GetEntry@FName@@SAPAUFNameEntry@@H@Z` | `0x10108ce0` | A tiny accessor that returns `FName::Names[index]` (the array's data pointer is at `0x102577f0`), with no bounds check. The reader recognises this build's accessor and reads the `Names` array directly, with a bounds check against its count; for any other code it calls the export instead. |

## Layout

| Struct | Field | Offset | How it was verified |
|---|---|---|---|
| `UObject` | vtable, `Index`, `HashNext`, `StateFrame`, `_Linker`, `_LinkerIndex` | 0x00-0x17 | Header; the script side declares these six dwords as `ObjectInternal[6]`. |
| `UObject` | `Outer` | 0x18 | `UStruct::Link` compares a child's dword at 0x18 with the struct it walks. |
| `UObject` | `ObjectFlags` | 0x1c | Header; the runtime check reads the script property `Object.ObjectFlags` and expects 0x1c. |
| `UObject` | `Name` (name index) | 0x20 | Header; `modstate.rs` has used it in runs; the runtime check reads the script property `Object.Name` and expects 0x20. |
| `UObject` | `Class` | 0x24 | `UBoolProperty::Link` and `UStruct::Link` read a field's class at 0x24 and walk its supers; runtime check `Object.Class`. |
| `UObject` | `DName` (1.60 addition) | 0x28 | Header; the object is 0x2c bytes. |
| `UField` | `SuperField` | 0x2c | The inlined `IsA` loops in `UBoolProperty::Link` and `UStruct::Link` step a class to its parent through 0x2c. |
| `UField` | `Next` | 0x30 | `UStruct::Link` steps its child chain through 0x30. |
| `UField` | `HashNext` | 0x34 | Header. |
| `UStruct` | `Children` | 0x40 | `UStruct::Link` starts its child walk at 0x40. |
| `UStruct` | `PropertiesSize` | 0x44 | `UStruct::Link` stores the rounded end of the last property there. |
| `UProperty` | `ArrayDim`, `ElementSize`, `PropertyFlags` | 0x38, 0x3c, 0x40 | `UStruct::Link` sizes a property as the product of 0x38 and 0x3c plus 0x4c; it tests the flags dword at 0x40. `UBoolProperty::Link` stores 4 at 0x3c. |
| `UProperty` | `Offset` | 0x4c | `UBoolProperty::Link` stores the aligned struct size, or the previous bool's offset, at 0x4c. |
| `UBoolProperty` | `BitMask` | 0x70 | `UBoolProperty::ExportTextItem` tests the value dword against the dword at 0x70; `UBoolProperty::Link` starts it at 1, or shifts the previous bool's mask left by one when it shares that dword. |
| `FNameEntry` | text (UTF-16, NUL-terminated) | 0x0c | After the index, flags and hash link; used by `modstate.rs` in runs. |

The header's UT432-era `UProperty` lists four unknown dwords (0x60-0x6f) before the subclass
fields; `BitMask` at 0x70 confirms that the 1.60 `UProperty` is 0x70 bytes.

Object flags used: `RF_Unreachable` 0x2 and `RF_Destroyed` 0x00800000 (UT432 `UnObjBas.h`). A
watched object is read only while its table slot still holds it, its class and name are
unchanged and neither flag is set.

An actor whose `Destroy` has run is not yet freed: `Destroy` sets the script bool
`Actor.bDeleteMe` (a bit field in the 1.60 headers), and the level frees the memory later. The
reader doesn't rely on `RF_Destroyed` being set at that point (unverified). For a class whose
supers include `Actor`, it resolves `bDeleteMe` like any other property and treats a set bit as
gone.

## Names are freed

The garbage collector frees names: `UObject::PurgeGarbage` (0x10139900) calls
`FName::DeleteEntry` (0x10136740), and a later name can take the freed index. So the reader
caches each name together with its entry pointer and the entry's first text dword. A cached
name is used only while `Names[index]` still points at that entry and the dword is unchanged.
The watcher also drops the cache, and its per-class facts, at every rescan.

## Property kinds

A property's type is the name of its class or the nearest of that class's supers:
`BoolProperty`, `ByteProperty`, `IntProperty`, `FloatProperty`, `NameProperty`,
`ObjectProperty` (also `ClassProperty`, a subclass), `StrProperty` (an `FString`: data,
count, max). Structs, arrays, maps and delegates are not read. For a fixed array, element 0 is
read.

## Runtime layout check

Before the first read, the reader checks the running game:
1. The object table is not empty and name 0 is `None`.
2. The class of any object's class is an object named `Class` whose own class is itself, and its
   supers through `SuperField` are `State`, `Struct`, `Field`, `Object`.
3. `Object`'s script properties `ObjectFlags`, `Name` and `Class` resolve, through `Children`, `Next`, the
   property's class and `Offset`, to 0x1c (an int), 0x20 (a name) and 0x24 (an object).

`Object` without children means Core's script isn't linked yet; the reader tries again later.
Any other failure is a mismatch: the feature turns off with one `warn` event.
