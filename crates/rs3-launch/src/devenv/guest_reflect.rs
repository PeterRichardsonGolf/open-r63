//! The guest's UnrealScript reflection data, read from the host: the object table
//! (`UObject::GObjObjects`), the name table (`FName::Names`), classes and their property chains.
//! Read-only. Every layout fact here is from the 1.60 `Core.dll` (see
//! `docs/re/guest-reflection.md`) and is checked against the running game before use: a
//! mismatch disables the reader instead of reading garbage.

use std::cell::{Cell, RefCell};
use std::hash::BuildHasherDefault;
use std::collections::HashMap;

use x86_jit::Machine;

/// Field offsets in the 1.60 `Core.dll` objects (`docs/re/guest-reflection.md`).
pub mod layout {
    /// `UObject`: the object's slot in `GObjObjects`.
    pub const OBJ_INDEX: u32 = 0x04;
    /// `UObject::StateFrame`: the object's script execution stack (null when it has none).
    pub const OBJ_STATE_FRAME: u32 = 0x0c;
    /// `FStateFrame::StateNode`: the `UState` the object is in (`Node` is at 0).
    pub const FRAME_STATE_NODE: u32 = 0x04;
    /// `UObject::Outer` (a script property of `Object`, resolved at 0x18).
    pub const OBJ_OUTER: u32 = 0x18;
    /// `UObject::ObjectFlags` (`RF_*`).
    pub const OBJ_FLAGS: u32 = 0x1c;
    /// `UObject::Name`: an index into the name table.
    pub const OBJ_NAME: u32 = 0x20;
    /// `UObject::Class`.
    pub const OBJ_CLASS: u32 = 0x24;
    /// `UField::SuperField`: a class's parent class.
    pub const FIELD_SUPER: u32 = 0x2c;
    /// `UField::Next`: the next field in its struct's `Children` chain.
    pub const FIELD_NEXT: u32 = 0x30;
    /// `UStruct::Children`: the struct's own first field (functions, states, properties...).
    pub const STRUCT_CHILDREN: u32 = 0x40;
    /// `UStruct::PropertiesSize`: the size of an instance, and of a class's `Defaults`.
    pub const STRUCT_PROPS_SIZE: u32 = 0x44;
    /// `UClass::Defaults`, a `TArray<BYTE>` (data, count, max): the class defaults, laid out like
    /// an instance. `UClass::GetDefaultObject` (0x10108f20) returns the data at 0x4dc and
    /// checks the count at 0x4e0 against `GetPropertiesSize`.
    pub const CLASS_DEFAULTS: u32 = 0x4dc;
    /// `UProperty::Offset`: where the value sits in an instance.
    pub const PROP_OFFSET: u32 = 0x4c;
    /// `UBoolProperty::BitMask`: the bool's bit in the dword at `Offset`.
    pub const BOOL_BITMASK: u32 = 0x70;
    /// `FNameEntry`: the NUL-terminated UTF-16 text after the index, flags and hash link.
    pub const NAME_ENTRY_TEXT: u32 = 0x0c;
    /// `RF_Unreachable`: the garbage collector found no reference to it.
    pub const RF_UNREACHABLE: u32 = 0x0000_0002;
    /// `RF_Destroyed`: `Destroy` has run.
    pub const RF_DESTROYED: u32 = 0x0080_0000;
}

/// `Core.dll` exports.
pub const GOBJOBJECTS: &str = "?GObjObjects@UObject@@0V?$TArray@PAVUObject@@@@A";
pub const GET_ENTRY: &str = "?GetEntry@FName@@SAPAUFNameEntry@@H@Z";
/// Their RVAs in build 412's `Core.dll`, and that of `FName::Names` (the array `GetEntry`
/// indexes).
pub const GOBJOBJECTS_RVA: u32 = 0x15_d6ec;
pub const GET_ENTRY_RVA: u32 = 0x8ce0;
pub const NAMES_RVA: u32 = 0x15_77f0;

/// Upper bounds that keep a corrupt chain from looping.
const MAX_OBJECTS: u32 = 1 << 20;
const MAX_SUPERS: usize = 64;
const MAX_FIELDS: usize = 4096;
pub(super) const MAX_TEXT: u32 = 1024;

/// A property's type, from its property class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropKind {
    Bool,
    Byte,
    Int,
    Float,
    Name,
    /// Object and class references, shown as the object's name.
    Object,
    Str,
}

/// A resolved property: where its value is in an instance and how to read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prop {
    pub offset: u32,
    pub kind: PropKind,
    /// The bool's bit (0 for other kinds).
    pub bitmask: u32,
}

/// `X` of a class name `Default__X`, which means the defaults of class X.
pub(super) fn default_of(class: &str) -> Option<&str> {
    class.get(..9).filter(|p| p.eq_ignore_ascii_case("Default__")).map(|_| &class[9..]).filter(|n| !n.is_empty())
}

/// How names are looked up.
#[derive(Debug, Clone, Copy)]
enum Names {
    /// `FName::GetEntry` is the 1.60 one-liner that indexes `FName::Names`: read that array.
    Array(u32),
    /// Anything else: call the function.
    Call(u32),
}

/// Why the reader is not available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotReady {
    /// `Core.dll` is not loaded or its script classes are not linked yet: try again later.
    Later,
    /// The game's data is not laid out as this reader expects: give up (and say so once).
    Mismatch(String),
}

/// What the object table holds, by class (see [`Reflect::census`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Census {
    /// Slots in the table (live and empty).
    pub slots: u32,
    /// Slots holding an object.
    pub objects: u32,
    /// Objects the last collection marked unreachable and has not purged yet.
    pub unreachable: u32,
    /// Objects whose class derives from `Actor`.
    pub actors: u32,
    /// Objects per class name, most first (ties by name), cut to the `top` asked for.
    pub by_class: Vec<(String, u32)>,
    /// Every `Level` object as `Outer.Name` (`teamshadow_kh1.MyLevel`). More than two (the
    /// running map and the menu's `Entry`) means a map left over from an earlier mission.
    pub levels: Vec<String>,
}

/// A [`Reflect::census`] under way.
#[derive(Default)]
pub struct CensusWalk {
    next: u32,
    census: Census,
    classes: U32Map<CountedClass>,
}

struct CountedClass {
    name: String,
    actor: bool,
    count: u32,
}

impl CensusWalk {
    /// The result, with the `top` most frequent classes.
    pub fn finish(self, top: usize) -> Census {
        let mut by_name = HashMap::<String, u32>::new();
        for k in self.classes.into_values() {
            *by_name.entry(k.name).or_default() += k.count;
        }
        let mut c = self.census;
        c.levels.sort();
        c.by_class = by_name.into_iter().collect();
        c.by_class.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        c.by_class.truncate(top);
        c
    }
}

/// The reflection reader.
pub struct Reflect {
    objects: u32,
    names: Names,
    /// Name index to (entry, first text dword, text). The garbage collector frees names
    /// (`FName::DeleteEntry`) and their indices are reused, so a hit is used only while the
    /// table still points at the same entry and the entry's text still starts the same.
    cache: RefCell<HashMap<u32, (u32, u32, String)>>,
    /// (class, its name index, its super) to `Actor.bDeleteMe` when the class is an actor class.
    /// Kept across [`Reflect::forget`]: a class object reused for another class has another name.
    delete_me: RefCell<HashMap<(u32, u32, u32), Option<Prop>>>,
    /// Class object to (its name index, its super, its own name lowercased), for the scans:
    /// kept across [`Reflect::forget`], since each use checks the class still has that name and
    /// super (a freed class object reused for another class has another name).
    chains: RefCell<U32Map<(u32, u32, String)>>,
    /// Class object to the fields looked up in it so far ([`Reflect::find_property`] and
    /// [`Reflect::find_struct`]): a walk of a pawn's or a controller's field lists compares
    /// hundreds of names, and the session's telemetry asks for the same few fields of every pawn
    /// each second.
    fields: RefCell<U32Map<Fields>>,
    /// The garbage collections run when the three above were filled (see [`Reflect::fresh`]).
    collected: Cell<Option<u64>>,
    /// Names resolved so far ([`Reflect::name`] calls), for the tests.
    name_lookups: Cell<u64>,
    /// Passes over the object table ([`Reflect::objects_of_classes`]).
    #[cfg(test)]
    pub(crate) scans: Cell<u64>,
}

/// A scan of the object table under way (see [`Reflect::step`]).
pub struct Walk {
    /// The names asked for, lowercased, and those that ask for a class object itself.
    wanted: Vec<String>,
    defaults: Vec<(usize, String)>,
    class_class: u32,
    /// Class to the names it answers to.
    verdicts: U32Map<Vec<usize>>,
    /// The slot to look at next.
    next: u32,
    /// What was found so far: (which name, object, class).
    pub out: Vec<(usize, u32, u32)>,
}

/// What was looked up in one class object.
#[derive(Default)]
struct Fields {
    /// The class's name index, its super and its first field when these were read: they are used
    /// only while the class still has the same (a freed class object is reused for another class,
    /// and a class loaded again has other field objects).
    id: (u32, u32, u32),
    props: HashMap<String, Option<Prop>>,
    structs: HashMap<String, Option<u32>>,
}

/// A map keyed by guest address, with [`U32Hash`].
pub type U32Map<V> = HashMap<u32, V, BuildHasherDefault<U32Hash>>;

/// A hash for guest addresses as keys (the default SipHash was most of a scan's map cost).
#[derive(Default)]
pub struct U32Hash(u64);

impl std::hash::Hasher for U32Hash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }
    fn write_u32(&mut self, v: u32) {
        self.0 = (self.0 ^ u64::from(v)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

impl Reflect {
    /// Resolves `GObjObjects` and `FName::GetEntry` in `Core.dll` and checks the layout.
    pub fn new(m: &mut Machine) -> Option<Reflect> {
        Self::probe(m).ok()
    }

    /// As [`Reflect::new`], saying why it is not available. Only over build 412's `Core.dll`
    /// (its header, its exports at their RVAs, and `GetEntry` decoded to the array lookup);
    /// any other `Core.dll` turns the reader off ([`NotReady::Mismatch`]).
    pub fn probe(m: &mut Machine) -> Result<Reflect, NotReady> {
        let core = m.module_handle(Some("core.dll")).ok_or(NotReady::Later)?;
        let off = |why: &str| Err(NotReady::Mismatch(format!("{why}: reflection off")));
        let Some(names) = names_on_412(m, core) else {
            return off("Core.dll is not 1.60 build 412 (header or FName::GetEntry)");
        };
        let objects = core + GOBJOBJECTS_RVA;
        if m.get_proc_address(core, GOBJOBJECTS) != Some(objects)
            || m.get_proc_address(core, GET_ENTRY) != Some(core + GET_ENTRY_RVA)
        {
            return off("Core.dll's GObjObjects or FName::GetEntry is not where build 412 has it");
        }
        Self::with_names(m, objects, Names::Array(names))
    }

    /// The reader over an object table at `objects` and a `GetEntry` at `get_entry`, checked:
    /// the name array is read directly when `get_entry` decodes to the array lookup, else the
    /// function is called. For synthetic tables (tests); the game goes through [`Reflect::probe`].
    pub fn probe_at(m: &mut Machine, objects: u32, get_entry: u32) -> Result<Reflect, NotReady> {
        let names = match names_array(m, get_entry) {
            Some(array) => Names::Array(array),
            None => Names::Call(get_entry),
        };
        Self::with_names(m, objects, names)
    }

    fn with_names(m: &mut Machine, objects: u32, names: Names) -> Result<Reflect, NotReady> {
        let r = Reflect {
            objects,
            names,
            cache: RefCell::default(),
            delete_me: RefCell::default(),
            chains: RefCell::default(),
            fields: RefCell::default(),
            collected: Cell::new(None),
            name_lookups: Cell::new(0),
            #[cfg(test)]
            scans: Cell::new(0),
        };
        r.check(m)?;
        Ok(r)
    }

    /// The layout check: the name table starts with `None`; the class of a class is `Class`,
    /// whose own class is itself and whose supers run `State`, `Struct`, `Field`, `Object`; and
    /// `Object`'s script properties `Name` and `Class` sit where `UObject` keeps them.
    fn check(&self, m: &mut Machine) -> Result<(), NotReady> {
        let bad = |why: &str| Err(NotReady::Mismatch(why.to_string()));
        if self.object_count(m) == 0 {
            return Err(NotReady::Later);
        }
        match self.name(m, 0) {
            Some(n) if n == "None" => {}
            Some(n) => return bad(&format!("name 0 is {n:?}, not None")),
            None => return Err(NotReady::Later),
        }
        // Any object's class's class is `Class`.
        let (data, count) = self.table(m).ok_or(NotReady::Later)?;
        let first = (0..count)
            .filter_map(|i| self.u32(m, data.wrapping_add(4 * i)).filter(|&o| o != 0))
            .next()
            .ok_or(NotReady::Later)?;
        let class_class = self
            .u32(m, first.wrapping_add(layout::OBJ_CLASS))
            .and_then(|c| self.u32(m, c.wrapping_add(layout::OBJ_CLASS)))
            .filter(|&c| c != 0);
        let Some(class_class) = class_class else {
            return bad("an object's class has no class");
        };
        if self.u32(m, class_class.wrapping_add(layout::OBJ_CLASS)) != Some(class_class)
            || self.object_name(m, class_class).as_deref() != Some("Class")
        {
            return bad("the class of a class is not Class");
        }
        let chain: Vec<String> =
            self.supers(m, class_class).into_iter().map(|c| self.object_name(m, c).unwrap_or_default()).collect();
        if chain != ["Class", "State", "Struct", "Field", "Object"] {
            return bad(&format!("Class's supers are {chain:?}"));
        }
        let object = *self.supers(m, class_class).last().unwrap();
        if self.u32(m, object.wrapping_add(layout::STRUCT_CHILDREN)).is_none_or(|c| c == 0) {
            // Core.u's script is not linked yet.
            return Err(NotReady::Later);
        }
        let prop = |offset, kind| Some(Prop { offset, kind, bitmask: 0 });
        for (field, want) in [
            ("ObjectFlags", prop(layout::OBJ_FLAGS, PropKind::Int)),
            ("Name", prop(layout::OBJ_NAME, PropKind::Name)),
            ("Class", prop(layout::OBJ_CLASS, PropKind::Object)),
        ] {
            let have = self.find_property(m, object, field);
            if have != want {
                return bad(&format!("Object.{field} is {have:?}, not {want:?}"));
            }
        }
        Ok(())
    }

    fn u32(&self, m: &Machine, addr: u32) -> Option<u32> {
        m.mem().read_u32(addr).ok()
    }

    /// The object table's data and count.
    fn table(&self, m: &Machine) -> Option<(u32, u32)> {
        let data = self.u32(m, self.objects).filter(|&d| d != 0)?;
        let count = self.u32(m, self.objects.wrapping_add(4))?.min(MAX_OBJECTS);
        Some((data, count))
    }

    /// `class` and its supers, nearest first.
    fn supers(&self, m: &Machine, class: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut c = class;
        while c != 0 && out.len() < MAX_SUPERS && !out.contains(&c) {
            out.push(c);
            c = self.u32(m, c.wrapping_add(layout::FIELD_SUPER)).unwrap_or(0);
        }
        out
    }

    /// The text of name `index`.
    pub fn name(&self, m: &mut Machine, name_index: u32) -> Option<String> {
        self.fresh(m);
        self.name_lookups.set(self.name_lookups.get() + 1);
        let entry = match self.names {
            Names::Array(array) => {
                let data = self.u32(m, array).filter(|&d| d != 0)?;
                if name_index >= self.u32(m, array.wrapping_add(4))? {
                    return None;
                }
                self.u32(m, data.checked_add(name_index.checked_mul(4)?)?)?
            }
            // The table's size is not known here: only sane indices are looked up.
            Names::Call(f) if name_index < MAX_OBJECTS => m.call(f, &[name_index]).ok()?,
            Names::Call(_) => return None,
        };
        if entry == 0 {
            return None;
        }
        let at = entry.wrapping_add(layout::NAME_ENTRY_TEXT);
        let head = self.u32(m, at)?;
        if let Some((e, h, text)) = self.cache.borrow().get(&name_index)
            && (*e, *h) == (entry, head)
        {
            return Some(text.clone());
        }
        let text = read_text(m, at)?;
        self.cache.borrow_mut().insert(name_index, (entry, head, text.clone()));
        Some(text)
    }

    /// The object's name.
    pub fn object_name(&self, m: &mut Machine, obj: u32) -> Option<String> {
        let index = self.u32(m, obj.checked_add(layout::OBJ_NAME)?)?;
        self.name(m, index)
    }

    /// Live objects whose class is `class_name` or a subclass of it, with their class.
    pub fn objects_of_class(&self, m: &mut Machine, class_name: &str) -> Vec<(u32, u32)> {
        self.objects_of_classes(m, &[class_name]).into_iter().map(|(_, o, c)| (o, c)).collect()
    }

    /// Names resolved so far (each [`Reflect::name`] call).
    pub fn name_lookups(&self) -> u64 {
        self.name_lookups.get()
    }

    /// Drops all that is known of classes when the garbage was collected since: the memory of a
    /// class that went may hold another, even one that looks like it.
    fn fresh(&self, m: &Machine) {
        let now = crate::staticbatch::counted(m);
        if self.collected.replace(now) != now {
            self.drop_classes();
        }
    }

    fn drop_classes(&self) {
        self.cache.borrow_mut().clear();
        self.delete_me.borrow_mut().clear();
        self.chains.borrow_mut().clear();
        self.fields.borrow_mut().clear();
    }

    /// `class`'s own name lowercased, from the chain cache when the class object still has the
    /// name and super it had (`super_out` gets its super either way).
    fn class_own_name(&self, m: &mut Machine, class: u32, super_out: &mut u32) -> Option<String> {
        self.fresh(m);
        let name_index = self.u32(m, class.wrapping_add(layout::OBJ_NAME))?;
        let sup = self.u32(m, class.wrapping_add(layout::FIELD_SUPER)).unwrap_or(0);
        *super_out = sup;
        if let Some((n, s, text)) = self.chains.borrow().get(&class)
            && (*n, *s) == (name_index, sup)
        {
            return Some(text.clone());
        }
        let text = self.name(m, name_index)?.to_ascii_lowercase();
        self.chains.borrow_mut().insert(class, (name_index, sup, text.clone()));
        Some(text)
    }

    /// Which of `wanted` (lowercased) `class` or one of its supers is called.
    fn class_matches(&self, m: &mut Machine, class: u32, wanted: &[String]) -> Vec<usize> {
        let mut hits = Vec::new();
        let mut c = class;
        let mut seen = 0;
        while c != 0 && seen < MAX_SUPERS {
            let mut sup = 0;
            if let Some(name) = self.class_own_name(m, c, &mut sup) {
                for (k, w) in wanted.iter().enumerate() {
                    if *w == name && !hits.contains(&k) {
                        hits.push(k);
                    }
                }
            }
            if sup == c {
                break;
            }
            c = sup;
            seen += 1;
        }
        hits.sort_unstable();
        hits
    }

    /// One scan for several class names: (which name, object, class) for each live object of the
    /// class or a subclass. A name `Default__X` gives the class object X itself (not its
    /// subclasses), whose values are in its [`Reflect::class_defaults`].
    pub fn objects_of_classes(&self, m: &mut Machine, class_names: &[&str]) -> Vec<(usize, u32, u32)> {
        let mut walk = self.walk(class_names);
        self.step(m, &mut walk, u32::MAX);
        walk.out
    }

    /// The scan of [`Reflect::objects_of_classes`], to be done in parts with [`Reflect::step`].
    pub fn walk(&self, class_names: &[&str]) -> Walk {
        #[cfg(test)]
        self.scans.set(self.scans.get() + 1);
        let wanted: Vec<String> = class_names.iter().map(|n| n.to_ascii_lowercase()).collect();
        let defaults =
            wanted.iter().enumerate().filter_map(|(k, n)| Some((k, default_of(n)?.to_owned()))).collect();
        Walk { wanted, defaults, class_class: 0, verdicts: U32Map::default(), next: 0, out: Vec::new() }
    }

    /// Looks at the next `slots` slots of the object table; whether that was the last of them.
    ///
    /// Between two parts the game runs: what an earlier part found may be gone, and a class freed
    /// since may have another in its place. The caller checks what it uses (as after a scan of any
    /// age), and the next scan starts afresh.
    pub fn step(&self, m: &mut Machine, walk: &mut Walk, slots: u32) -> bool {
        let Some((data, count)) = self.table(m) else { return true };
        let from = walk.next.min(count);
        let to = from.saturating_add(slots).min(count);
        walk.next = to;
        // The part in one read (the table is one allocation); entry by entry if that fails.
        let mut table = vec![0u8; 4 * (to - from) as usize];
        let whole = m.mem().read_bytes(data.wrapping_add(4 * from), &mut table).is_ok();
        for i in from..to {
            let entry = if whole {
                let k = 4 * (i - from) as usize;
                Some(u32::from_le_bytes([table[k], table[k + 1], table[k + 2], table[k + 3]]))
            } else {
                self.u32(m, data.wrapping_add(4 * i))
            };
            let Some(obj) = entry.filter(|&o| o != 0) else { continue };
            let Some(class) = self.u32(m, obj.wrapping_add(layout::OBJ_CLASS)).filter(|&c| c != 0) else { continue };
            if let std::collections::hash_map::Entry::Vacant(e) = walk.verdicts.entry(class) {
                e.insert(self.class_matches(m, class, &walk.wanted));
                // The class of class objects, looked at only for `defaults`.
                if !walk.defaults.is_empty() && self.class_own_name(m, class, &mut 0).as_deref() == Some("class") {
                    walk.class_class = class;
                }
            }
            if class == walk.class_class
                && let Some(name) = self.class_own_name(m, obj, &mut 0)
                && let Some(&(k, _)) = walk.defaults.iter().find(|(_, n)| *n == name)
                && self.is_alive(m, obj, class)
            {
                walk.out.push((k, obj, class));
            }
            let hits = &walk.verdicts[&class];
            if hits.is_empty() || !self.is_alive(m, obj, class) {
                continue;
            }
            walk.out.extend(hits.iter().map(|&k| (k, obj, class)));
        }
        to == count
    }

    /// `obj`'s `ObjectFlags`.
    pub fn flags(&self, m: &Machine, obj: u32) -> Option<u32> {
        self.u32(m, obj.wrapping_add(layout::OBJ_FLAGS))
    }

    /// The whole object table counted by class: one pass over the table, no per-object calls,
    /// so it costs a few ms per 100k objects.
    pub fn census(&self, m: &mut Machine, top: usize) -> Census {
        let mut walk = CensusWalk::default();
        self.census_step(m, &mut walk, u32::MAX);
        walk.finish(top)
    }

    /// Counts the next `slots` slots of the table; true when the end is reached.
    pub fn census_step(&self, m: &mut Machine, walk: &mut CensusWalk, slots: u32) -> bool {
        let Some((data, count)) = self.table(m) else { return true };
        let c = &mut walk.census;
        c.slots = count;
        let end = walk.next.saturating_add(slots).min(count);
        for i in walk.next..end {
            let Some(obj) = self.u32(m, data.wrapping_add(4 * i)).filter(|&o| o != 0) else { continue };
            c.objects += 1;
            if self.u32(m, obj.wrapping_add(layout::OBJ_FLAGS)).is_some_and(|f| f & layout::RF_UNREACHABLE != 0) {
                c.unreachable += 1;
            }
            let Some(class) = self.u32(m, obj.wrapping_add(layout::OBJ_CLASS)).filter(|&k| k != 0) else { continue };
            let k = walk.classes.entry(class).or_insert_with(|| CountedClass {
                name: self.object_name(m, class).unwrap_or_else(|| format!("?{class:#x}")),
                actor: self.supers(m, class).into_iter().any(|k| self.object_name(m, k).as_deref() == Some("Actor")),
                count: 0,
            });
            k.count += 1;
            c.actors += u32::from(k.actor);
            if k.name == "Level" {
                let own = self.object_name(m, obj).unwrap_or_default();
                let outer = self.u32(m, obj.wrapping_add(layout::OBJ_OUTER)).filter(|&o| o != 0).and_then(|o| self.object_name(m, o));
                c.levels.push(format!("{}.{own}", outer.unwrap_or_else(|| "?".into())));
            }
        }
        walk.next = end;
        end >= count
    }

    /// Every class object that is `class_names[k]` or derives from it: (k, class object).
    pub fn classes_derived_from(&self, m: &mut Machine, class_names: &[&str]) -> Vec<(usize, u32)> {
        let Some((data, count)) = self.table(m) else { return Vec::new() };
        let wanted: Vec<String> = class_names.iter().map(|n| n.to_ascii_lowercase()).collect();
        let mut is_class_class = U32Map::<bool>::default();
        let mut out = Vec::new();
        for i in 0..count {
            let Some(obj) = self.u32(m, data.wrapping_add(4 * i)).filter(|&o| o != 0) else { continue };
            let Some(cc) = self.u32(m, obj.wrapping_add(layout::OBJ_CLASS)).filter(|&c| c != 0) else { continue };
            let yes = *is_class_class
                .entry(cc)
                .or_insert_with(|| self.class_own_name(m, cc, &mut 0).as_deref() == Some("class"));
            if !yes || !self.is_alive(m, obj, cc) {
                continue;
            }
            out.extend(self.class_matches(m, obj, &wanted).into_iter().map(|k| (k, obj)));
        }
        out
    }

    /// The data of `class`'s `Defaults` array (the class defaults, laid out like an instance;
    /// `X.default.prop` in script reads and writes here). Class defaults are not objects in the
    /// table. Read only while the array's count is the class's `PropertiesSize`.
    pub fn class_defaults(&self, m: &mut Machine, class: u32) -> Option<u32> {
        let size = self.u32(m, class.wrapping_add(layout::STRUCT_PROPS_SIZE)).filter(|&s| s != 0)?;
        let data = self.u32(m, class.wrapping_add(layout::CLASS_DEFAULTS)).filter(|&d| d != 0)?;
        (self.u32(m, class.wrapping_add(layout::CLASS_DEFAULTS + 4))? == size).then_some(data)
    }

    /// What `walk` finds of `class`'s field `prop`, kept in `kind`'s map of [`Fields`].
    fn known<T: Copy>(
        &self,
        m: &mut Machine,
        class: u32,
        prop: &str,
        kind: fn(&mut Fields) -> &mut HashMap<String, Option<T>>,
        walk: impl FnOnce(&Self, &mut Machine) -> Option<T>,
    ) -> Option<T> {
        self.fresh(m);
        let read = |off: u32| self.u32(m, class.wrapping_add(off));
        let (Some(name), Some(sup), Some(first)) =
            (read(layout::OBJ_NAME), read(layout::FIELD_SUPER), read(layout::STRUCT_CHILDREN))
        else {
            return walk(self, m);
        };
        let id = (name, sup, first);
        {
            let mut all = self.fields.borrow_mut();
            let have = all.entry(class).or_default();
            if have.id != id {
                *have = Fields { id, ..Fields::default() };
            }
            if let Some(&found) = kind(have).get(prop) {
                return found;
            }
        }
        let found = walk(self, m);
        if let Some(have) = self.fields.borrow_mut().get_mut(&class) {
            kind(have).insert(prop.to_owned(), found);
        }
        found
    }

    /// The property `prop` of `class` or one of its supers, when its type is supported.
    pub fn find_property(&self, m: &mut Machine, class: u32, prop: &str) -> Option<Prop> {
        self.known(m, class, prop, |f| &mut f.props, |r, m| r.walk_property(m, class, prop))
    }

    fn walk_property(&self, m: &mut Machine, class: u32, prop: &str) -> Option<Prop> {
        for s in self.supers(m, class) {
            let mut f = self.u32(m, s.wrapping_add(layout::STRUCT_CHILDREN)).unwrap_or(0);
            let mut seen = 0;
            while f != 0 && seen < MAX_FIELDS {
                seen += 1;
                if self.object_name(m, f).is_some_and(|n| n.eq_ignore_ascii_case(prop)) {
                    if let Some(kind) = self.kind(m, f) {
                        let offset = self.u32(m, f.wrapping_add(layout::PROP_OFFSET))?;
                        let bitmask = match kind {
                            PropKind::Bool => self.u32(m, f.wrapping_add(layout::BOOL_BITMASK)).filter(|&b| b != 0)?,
                            _ => 0,
                        };
                        return Some(Prop { offset, kind, bitmask });
                    }
                    // A property of another type (a struct, an array), or not a property:
                    // not readable, and a super's field of the same name would be hidden.
                    return None;
                }
                f = self.u32(m, f.wrapping_add(layout::FIELD_NEXT)).unwrap_or(0);
            }
        }
        None
    }

    /// The offset of the struct property `prop` (a `Vector`, say) of `class` or one of its
    /// supers; [`Reflect::find_property`] does not read structs.
    pub fn find_struct(&self, m: &mut Machine, class: u32, prop: &str) -> Option<u32> {
        self.known(m, class, prop, |f| &mut f.structs, |r, m| r.walk_struct(m, class, prop))
    }

    fn walk_struct(&self, m: &mut Machine, class: u32, prop: &str) -> Option<u32> {
        for s in self.supers(m, class) {
            let mut f = self.u32(m, s.wrapping_add(layout::STRUCT_CHILDREN)).unwrap_or(0);
            let mut seen = 0;
            while f != 0 && seen < MAX_FIELDS {
                seen += 1;
                if self.object_name(m, f).is_some_and(|n| n.eq_ignore_ascii_case(prop)) {
                    let fc = self.u32(m, f.wrapping_add(layout::OBJ_CLASS))?;
                    let is_struct = self
                        .supers(m, fc)
                        .into_iter()
                        .any(|c| self.object_name(m, c).as_deref() == Some("StructProperty"));
                    return if is_struct { self.u32(m, f.wrapping_add(layout::PROP_OFFSET)) } else { None };
                }
                f = self.u32(m, f.wrapping_add(layout::FIELD_NEXT)).unwrap_or(0);
            }
        }
        None
    }

    /// The offset of the dynamic array property `prop` (an `array<class>`, say) of `class` or one
    /// of its supers; [`Reflect::find_property`] does not read arrays.
    pub fn find_array(&self, m: &mut Machine, class: u32, prop: &str) -> Option<u32> {
        for s in self.supers(m, class) {
            let mut f = self.u32(m, s.wrapping_add(layout::STRUCT_CHILDREN)).unwrap_or(0);
            let mut seen = 0;
            while f != 0 && seen < MAX_FIELDS {
                seen += 1;
                if self.object_name(m, f).is_some_and(|n| n.eq_ignore_ascii_case(prop)) {
                    let fc = self.u32(m, f.wrapping_add(layout::OBJ_CLASS))?;
                    let is_array = self
                        .supers(m, fc)
                        .into_iter()
                        .any(|c| self.object_name(m, c).as_deref() == Some("ArrayProperty"));
                    return if is_array { self.u32(m, f.wrapping_add(layout::PROP_OFFSET)) } else { None };
                }
                f = self.u32(m, f.wrapping_add(layout::FIELD_NEXT)).unwrap_or(0);
            }
        }
        None
    }

    /// The words of the `TArray` (data, count, max) at `at`, for an array of 4-byte elements
    /// (object and class references). None for a count past `limit` or unreadable memory.
    pub fn read_words(&self, m: &Machine, at: u32, limit: u32) -> Option<Vec<u32>> {
        let (data, num) = (self.u32(m, at)?, self.u32(m, at.wrapping_add(4))?);
        if num > limit || (num > 0 && data == 0) {
            return None;
        }
        (0..num).map(|i| self.u32(m, data.wrapping_add(4 * i))).collect()
    }

    /// Three floats at `offset` of `obj` (a `Vector`).
    pub fn read_vec3(&self, m: &Machine, obj: u32, offset: u32) -> Option<[f32; 3]> {
        let at = obj.checked_add(offset)?;
        let f = |k: u32| self.u32(m, at.wrapping_add(4 * k)).map(f32::from_bits);
        Some([f(0)?, f(1)?, f(2)?])
    }

    /// Three ints at `offset` of `obj` (a `Rotator`: pitch, yaw, roll; 65536 to the turn).
    pub fn read_rot(&self, m: &Machine, obj: u32, offset: u32) -> Option<[i32; 3]> {
        let at = obj.checked_add(offset)?;
        let f = |k: u32| self.u32(m, at.wrapping_add(4 * k)).map(|v| v as i32);
        Some([f(0)?, f(1)?, f(2)?])
    }

    /// The object an object property of `obj` points at (`None` for a null reference or a
    /// property that is not an object).
    pub fn read_ref(&self, m: &Machine, obj: u32, p: &Prop) -> Option<u32> {
        if p.kind != PropKind::Object {
            return None;
        }
        self.u32(m, obj.checked_add(p.offset)?).filter(|&o| o != 0)
    }

    /// A float property of `obj`.
    pub fn read_f32(&self, m: &Machine, obj: u32, p: &Prop) -> Option<f32> {
        if p.kind != PropKind::Float {
            return None;
        }
        self.u32(m, obj.checked_add(p.offset)?).map(f32::from_bits)
    }

    /// Whether the class object `class` is `name` or derives from it (any case).
    pub fn class_is(&self, m: &mut Machine, class: u32, name: &str) -> bool {
        self.supers(m, class).into_iter().any(|c| self.object_name(m, c).is_some_and(|n| n.eq_ignore_ascii_case(name)))
    }

    /// The class object of `obj`.
    pub fn class_of(&self, m: &Machine, obj: u32) -> Option<u32> {
        self.u32(m, obj.checked_add(layout::OBJ_CLASS)?).filter(|&c| c != 0)
    }

    /// The name of the script class of `obj`.
    pub fn class_name(&self, m: &mut Machine, obj: u32) -> Option<String> {
        let class = self.u32(m, obj.checked_add(layout::OBJ_CLASS)?)?;
        self.object_name(m, class)
    }

    /// The name of the state `obj` is in (`GetStateName`): its state frame's `StateNode`, or
    /// the class's name when the frame holds the class itself (the empty state).
    pub fn state_name(&self, m: &mut Machine, obj: u32) -> Option<String> {
        let frame = self.u32(m, obj.checked_add(layout::OBJ_STATE_FRAME)?).filter(|&f| f != 0)?;
        let node = self.u32(m, frame.checked_add(layout::FRAME_STATE_NODE)?).filter(|&n| n != 0)?;
        self.object_name(m, node)
    }

    /// The script function `name` of `class` or one of its supers (the most derived one): a
    /// field whose class is `Function`.
    pub fn find_function(&self, m: &mut Machine, class: u32, name: &str) -> Option<u32> {
        for s in self.supers(m, class) {
            let mut f = self.u32(m, s.wrapping_add(layout::STRUCT_CHILDREN)).unwrap_or(0);
            let mut seen = 0;
            while f != 0 && seen < MAX_FIELDS {
                seen += 1;
                if self.object_name(m, f).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                    let fc = self.u32(m, f.wrapping_add(layout::OBJ_CLASS))?;
                    if self.object_name(m, fc).as_deref() == Some("Function") {
                        return Some(f);
                    }
                }
                f = self.u32(m, f.wrapping_add(layout::FIELD_NEXT)).unwrap_or(0);
            }
        }
        None
    }

    /// The kind of the field `f`, from its class (or that class's supers: `ClassProperty`
    /// reads as an object).
    fn kind(&self, m: &mut Machine, f: u32) -> Option<PropKind> {
        let class = self.u32(m, f.wrapping_add(layout::OBJ_CLASS))?;
        for c in self.supers(m, class) {
            let kind = match self.object_name(m, c)?.as_str() {
                "BoolProperty" => PropKind::Bool,
                "ByteProperty" => PropKind::Byte,
                "IntProperty" => PropKind::Int,
                "FloatProperty" => PropKind::Float,
                "NameProperty" => PropKind::Name,
                "ObjectProperty" => PropKind::Object,
                "StrProperty" => PropKind::Str,
                "Property" | "Field" | "Object" => return None,
                _ => continue,
            };
            return Some(kind);
        }
        None
    }

    /// The value of `p` in `obj`, as text (`True`/`False`, numbers, names, `None`).
    pub fn read(&self, m: &mut Machine, obj: u32, p: &Prop) -> Option<String> {
        let at = obj.checked_add(p.offset)?;
        Some(match p.kind {
            PropKind::Bool => if self.u32(m, at)? & p.bitmask != 0 { "True" } else { "False" }.into(),
            PropKind::Byte => m.mem().read_u8(at).ok()?.to_string(),
            PropKind::Int => (self.u32(m, at)? as i32).to_string(),
            PropKind::Float => f32::from_bits(self.u32(m, at)?).to_string(),
            PropKind::Name => {
                let index = self.u32(m, at)?;
                self.name(m, index)?
            }
            PropKind::Object => match self.u32(m, at)? {
                0 => "None".into(),
                o => self.object_name(m, o).unwrap_or_else(|| format!("{o:#x}")),
            },
            PropKind::Str => match (self.u32(m, at)?, self.u32(m, at.wrapping_add(4))?) {
                (0, _) | (_, 0) => String::new(),
                (data, _) => read_text(m, data)?,
            },
        })
    }

    /// Whether `obj` is still the live object of `class` it was when found: its table slot
    /// still holds it, its class is unchanged and it is neither destroyed nor unreachable.
    pub fn is_live(&self, m: &Machine, obj: u32, class: u32) -> bool {
        let Some((data, count)) = self.table(m) else { return false };
        let read = |off: u32| self.u32(m, obj.wrapping_add(off));
        let (Some(index), Some(flags), Some(c)) =
            (read(layout::OBJ_INDEX), read(layout::OBJ_FLAGS), read(layout::OBJ_CLASS))
        else {
            return false;
        };
        index < count
            && self.u32(m, data.wrapping_add(4 * index)) == Some(obj)
            && c == class
            && flags & (layout::RF_DESTROYED | layout::RF_UNREACHABLE) == 0
    }

    /// `Outer.Name (Class)` of an object in the object table (destroyed or unreachable ones are
    /// marked), `None` for anything that is not one: for crash reports, where any value may be
    /// a stale or garbage pointer.
    pub fn describe(&self, m: &mut Machine, obj: u32) -> Option<String> {
        let (data, count) = self.table(m)?;
        let index = self.u32(m, obj.checked_add(layout::OBJ_INDEX)?)?;
        if index >= count || self.u32(m, data.wrapping_add(4 * index)) != Some(obj) {
            return None;
        }
        let name = self.object_name(m, obj)?;
        let outer = self.u32(m, obj.wrapping_add(layout::OBJ_OUTER)).filter(|&o| o != 0);
        let outer = outer.and_then(|o| self.object_name(m, o)).map_or(String::new(), |o| format!("{o}."));
        let class = self.class_name(m, obj).unwrap_or_default();
        let flags = self.u32(m, obj.wrapping_add(layout::OBJ_FLAGS)).unwrap_or(0);
        let state = if flags & (layout::RF_DESTROYED | layout::RF_UNREACHABLE) != 0 { " [destroyed]" } else { "" };
        Some(format!("{outer}{name} ({class}){state}"))
    }

    /// [`Reflect::is_live`], and for an actor also not destroyed: `Destroy` sets
    /// `Actor.bDeleteMe` and the level frees the memory later.
    pub fn is_alive(&self, m: &mut Machine, obj: u32, class: u32) -> bool {
        if !self.is_live(m, obj, class) {
            return false;
        }
        match self.delete_me(m, class) {
            Some(p) => self.u32(m, obj.wrapping_add(p.offset)).is_some_and(|v| v & p.bitmask == 0),
            None => true,
        }
    }

    /// `Actor.bDeleteMe` of an actor class; `None` for other classes.
    fn delete_me(&self, m: &mut Machine, class: u32) -> Option<Prop> {
        self.fresh(m);
        let key = (
            class,
            self.u32(m, class.wrapping_add(layout::OBJ_NAME))?,
            self.u32(m, class.wrapping_add(layout::FIELD_SUPER)).unwrap_or(0),
        );
        if let Some(p) = self.delete_me.borrow().get(&key) {
            return *p;
        }
        let is_actor = self.supers(m, class).into_iter().any(|c| self.object_name(m, c).as_deref() == Some("Actor"));
        let p = if is_actor {
            self.find_property(m, class, "bDeleteMe").filter(|p| p.kind == PropKind::Bool)
        } else {
            None
        };
        self.delete_me.borrow_mut().insert(key, p);
        p
    }

    /// Drops the cached name texts (call at a rescan: a garbage collection may have freed and
    /// reused them), and the fields a class was found not to have (it may have been read while it
    /// was still loading). The class facts stay while the collections are counted (then
    /// [`Reflect::fresh`] drops them); without that count everything goes.
    pub fn forget(&self) {
        self.cache.borrow_mut().clear();
        if self.collected.get().is_none() {
            return self.drop_classes();
        }
        for f in self.fields.borrow_mut().values_mut() {
            f.props.retain(|_, p| p.is_some());
            f.structs.retain(|_, p| p.is_some());
        }
    }

    /// The number of slots in the object table (a drop means a garbage collection, often a
    /// level change).
    pub fn object_count(&self, m: &Machine) -> u32 {
        self.table(m).map_or(0, |(_, n)| n)
    }
}

/// The address of the name array when the code at `get_entry` is 1.60's `FName::GetEntry`
/// one-liner, checked decoded: it loads the index argument and the array's base, and returns the
/// entry at that index.
pub fn names_array(m: &Machine, get_entry: u32) -> Option<u32> {
    use iced_x86::{Code, Register};
    let i = crate::hle::identity::instructions(m, get_entry, 4)?;
    let shaped = crate::hle::identity::shape::load(&i[0], Register::EAX, Register::ESP, 4)
        && i[1].code() == Code::Mov_r32_rm32
        && i[1].op0_register() == Register::ECX
        && i[1].memory_base() == Register::None
        && i[1].memory_index() == Register::None
        && i[2].code() == Code::Mov_r32_rm32
        && i[2].op0_register() == Register::EAX
        && i[2].memory_base() == Register::ECX
        && i[2].memory_index() == Register::EAX
        && i[2].memory_index_scale() == 4
        && i[2].memory_displacement32() == 0
        && i[3].code() == Code::Retnd;
    shaped.then(|| i[1].memory_displacement32())
}

/// `FName::Names`' address when `Core.dll` at `core` is build 412's (its header) and its
/// `GetEntry` (at its build 412 RVA) decodes to the lookup of that array (at its RVA). None for
/// any other `Core.dll`.
pub fn names_on_412(m: &Machine, core: u32) -> Option<u32> {
    if !crate::hle::identity::image_is_412(m, core, "Core.dll") {
        return None;
    }
    names_array(m, core + GET_ENTRY_RVA).filter(|&a| a == core + NAMES_RVA)
}

/// NUL-terminated UTF-16 at `addr`, at most [`MAX_TEXT`] units (garbage never runs on).
fn read_text(m: &Machine, addr: u32) -> Option<String> {
    let mut units = Vec::new();
    for i in 0..MAX_TEXT {
        match m.mem().read_u16(addr.checked_add(2 * i)?).ok()? {
            0 => return Some(String::from_utf16_lossy(&units)),
            u => units.push(u),
        }
    }
    None
}

/// A synthetic guest laid out like 1.60 `Core.dll`'s data, for tests here and in `watch`.
#[cfg(test)]
pub(crate) mod world {
    use guest_mem::{GuestMemory, Prot};
    use x86_jit::Machine;

    use super::layout::*;

    pub const CODE: u32 = 0x3000_0000;
    pub const DATA: u32 = 0x3100_0000;
    /// `GObjObjects` (data, count, max) and `FName::Names` (data, count, max).
    pub const OBJECTS: u32 = DATA;
    pub const NAMES: u32 = DATA + 0x10;
    const SIZE: u32 = 0x10_0000;

    /// The instances and classes a test touches.
    pub struct World {
        pub m: Machine,
        /// `FName::GetEntry` (the 1.60 array read) and a variant that must be called.
        pub get_entry: u32,
        pub get_entry_call: u32,
        pub base: u32,
        pub derived: u32,
        /// An instance of `Derived` and one of `Base`.
        pub a: u32,
        pub b: u32,
        /// `Actor` (with `bDeleteMe`, mask 2 at 0x58, next to `bHidden`, and `iHealth` at 0x5c)
        /// and an instance of it.
        pub actor_class: u32,
        pub actor: u32,
        /// The property classes `BoolProperty`, `ByteProperty` and `ObjectProperty`.
        pub bool_prop: u32,
        pub byte_prop: u32,
        pub obj_prop: u32,
        /// The property class `ArrayProperty`.
        pub array_prop: u32,
        heap: u32,
        names: Vec<String>,
        objects: Vec<u32>,
    }

    impl World {
        fn alloc(&mut self, size: u32) -> u32 {
            let p = self.heap;
            self.heap += size.next_multiple_of(16);
            p
        }

        /// `size` bytes of scratch guest memory.
        pub fn give_defaults_scratch(&mut self, size: u32) -> u32 {
            self.alloc(size)
        }

        pub fn name(&mut self, s: &str) -> u32 {
            if let Some(i) = self.names.iter().position(|n| n == s) {
                return i as u32;
            }
            let i = self.names.len() as u32;
            let entry = self.alloc(NAME_ENTRY_TEXT + 2 * (s.len() as u32 + 1));
            self.m.mem_mut().write_u32(entry, i).unwrap();
            for (k, u) in s.encode_utf16().enumerate() {
                self.m.mem_mut().write_u16(entry + NAME_ENTRY_TEXT + 2 * k as u32, u).unwrap();
            }
            let table = self.m.mem().read_u32(NAMES).unwrap();
            self.m.mem_mut().write_u32(table + 4 * i, entry).unwrap();
            self.m.mem_mut().write_u32(NAMES + 4, i + 1).unwrap();
            self.names.push(s.into());
            i
        }

        /// A new object in the table.
        pub fn object(&mut self, name: &str, class: u32) -> u32 {
            self.object_sized(name, class, 0x80)
        }

        fn object_sized(&mut self, name: &str, class: u32, size: u32) -> u32 {
            let o = self.alloc(size);
            let n = self.name(name);
            let index = self.objects.len() as u32;
            let mem = self.m.mem_mut();
            mem.write_u32(o + OBJ_INDEX, index).unwrap();
            mem.write_u32(o + OBJ_NAME, n).unwrap();
            mem.write_u32(o + OBJ_CLASS, class).unwrap();
            let table = mem.read_u32(OBJECTS).unwrap();
            mem.write_u32(table + 4 * index, o).unwrap();
            mem.write_u32(OBJECTS + 4, index + 1).unwrap();
            self.objects.push(o);
            o
        }

        /// A new class object (its class is `Class`, filled in by `new`).
        pub fn class(&mut self, name: &str, sup: u32) -> u32 {
            // A class object is big: its `Defaults` array sits at 0x4dc.
            let c = self.object_sized(name, 0, 0x500);
            self.m.mem_mut().write_u32(c + FIELD_SUPER, sup).unwrap();
            c
        }

        /// A property of `kind_class` named `name` at `offset`, appended to `owner`'s chain.
        pub fn prop(&mut self, owner: u32, name: &str, kind_class: u32, offset: u32, mask: u32) -> u32 {
            let p = self.object(name, kind_class);
            let mem = self.m.mem_mut();
            mem.write_u32(p + PROP_OFFSET, offset).unwrap();
            mem.write_u32(p + BOOL_BITMASK, mask).unwrap();
            let mut link = owner + STRUCT_CHILDREN;
            while mem.read_u32(link).unwrap() != 0 {
                link = mem.read_u32(link).unwrap() + FIELD_NEXT;
            }
            mem.write_u32(link, p).unwrap();
            p
        }

        /// Gives `class` a `Defaults` array of `size` bytes (and `PropertiesSize`): the array is
        /// as in the real class object. Returns the array's data.
        pub fn give_defaults(&mut self, class: u32, size: u32) -> u32 {
            let data = self.alloc(size);
            self.set(class + STRUCT_PROPS_SIZE, size);
            self.set(class + CLASS_DEFAULTS, data);
            self.set(class + CLASS_DEFAULTS + 4, size);
            self.set(class + CLASS_DEFAULTS + 8, size);
            data
        }

        pub fn set(&mut self, addr: u32, v: u32) {
            self.m.mem_mut().write_u32(addr, v).unwrap();
        }

        pub fn new() -> World {
            let mut mem = GuestMemory::new().unwrap();
            mem.map(CODE, 0x1000, Prot::RWX).unwrap();
            mem.map(DATA, SIZE, Prot::RW).unwrap();
            mem.write_u32(OBJECTS, DATA + 0x1000).unwrap();
            mem.write_u32(NAMES, DATA + 0x4000).unwrap();
            // A lookup of the same shape: the index argument, the array's base, the indexed entry.
            let get_entry = |nop: bool, at: u32| {
                use iced_x86::code_asm::*;
                let mut a = CodeAssembler::new(32).unwrap();
                if nop {
                    a.nop().unwrap();
                }
                a.mov(eax, dword_ptr(esp + 4)).unwrap();
                a.mov(ecx, dword_ptr(NAMES)).unwrap();
                a.mov(eax, dword_ptr(ecx + eax * 4)).unwrap();
                a.ret().unwrap();
                a.assemble(u64::from(at)).unwrap()
            };
            mem.write_bytes(CODE, &get_entry(false, CODE)).unwrap();
            // The same behind a nop: not 1.60's one-liner, so it is called.
            mem.write_bytes(CODE + 0x100, &get_entry(true, CODE + 0x100)).unwrap();
            let mut w = World {
                m: Machine::new(mem).unwrap(),
                get_entry: CODE,
                get_entry_call: CODE + 0x100,
                base: 0,
                derived: 0,
                a: 0,
                b: 0,
                actor_class: 0,
                actor: 0,
                bool_prop: 0,
                byte_prop: 0,
                obj_prop: 0,
                array_prop: 0,
                heap: DATA + 0x8000,
                names: Vec::new(),
                objects: Vec::new(),
            };
            // Collections are counted, as in the game.
            crate::staticbatch::set_counted(&mut w.m, Some(0));
            w.name("None");
            // Core's own classes, as the layout check walks them.
            let object = w.class("Object", 0);
            let field = w.class("Field", object);
            let strukt = w.class("Struct", field);
            let state = w.class("State", strukt);
            let class = w.class("Class", state);
            let property = w.class("Property", field);
            let int = w.class("IntProperty", property);
            let boolp = w.class("BoolProperty", property);
            let float = w.class("FloatProperty", property);
            let byte = w.class("ByteProperty", property);
            let namep = w.class("NameProperty", property);
            let objp = w.class("ObjectProperty", property);
            let classp = w.class("ClassProperty", objp);
            let strp = w.class("StrProperty", property);
            let structp = w.class("StructProperty", property);
            let arrayp = w.class("ArrayProperty", property);
            for &o in &w.objects.clone() {
                w.set(o + OBJ_CLASS, class);
            }
            w.prop(object, "Outer", objp, 0x18, 0);
            w.prop(object, "ObjectFlags", int, OBJ_FLAGS, 0);
            w.prop(object, "Name", namep, OBJ_NAME, 0);
            w.prop(object, "Class", classp, OBJ_CLASS, 0);
            // A script class and a subclass, as a mod's would be.
            w.base = w.class("Base", object);
            w.derived = w.class("Derived", w.base);
            let (base, derived) = (w.base, w.derived);
            w.set(base + OBJ_CLASS, class);
            w.set(derived + OBJ_CLASS, class);
            w.prop(base, "iCount", int, 0x2c, 0);
            w.prop(base, "bOther", boolp, 0x30, 1);
            w.prop(base, "bOn", boolp, 0x30, 4);
            w.prop(base, "fSpeed", float, 0x34, 0);
            w.prop(base, "eMode", byte, 0x38, 0);
            w.prop(base, "Location", structp, 0x3c, 0);
            w.prop(derived, "Target", objp, 0x48, 0);
            w.prop(derived, "Tag", namep, 0x4c, 0);
            w.prop(derived, "Label", strp, 0x50, 0);
            w.a = w.object("Derived0", derived);
            w.b = w.object("Base0", base);
            w.actor_class = w.class("Actor", object);
            let actor = w.actor_class;
            w.set(actor + OBJ_CLASS, class);
            w.prop(actor, "bHidden", boolp, 0x58, 1);
            w.prop(actor, "bDeleteMe", boolp, 0x58, 2);
            w.prop(actor, "iHealth", int, 0x5c, 0);
            w.actor = w.object("Actor0", actor);
            (w.bool_prop, w.byte_prop, w.obj_prop, w.array_prop) = (boolp, byte, objp, arrayp);
            w
        }

        /// Points name `index` at a new entry holding `s` (the old one freed, its index reused).
        pub fn replace_name(&mut self, index: u32, s: &str) {
            let entry = self.alloc(NAME_ENTRY_TEXT + 2 * (s.len() as u32 + 1));
            self.m.mem_mut().write_u32(entry, index).unwrap();
            for (k, u) in s.encode_utf16().enumerate() {
                self.m.mem_mut().write_u16(entry + NAME_ENTRY_TEXT + 2 * k as u32, u).unwrap();
            }
            let table = self.m.mem().read_u32(NAMES).unwrap();
            self.m.mem_mut().write_u32(table + 4 * index, entry).unwrap();
            self.names[index as usize] = s.into();
        }

        /// Writes `s` as the `FString` at `addr` (data, count with the NUL, max).
        pub fn set_str(&mut self, addr: u32, s: &str) {
            let units: Vec<u16> = s.encode_utf16().chain([0]).collect();
            let data = self.alloc(2 * units.len() as u32);
            for (k, u) in units.iter().enumerate() {
                self.m.mem_mut().write_u16(data + 2 * k as u32, *u).unwrap();
            }
            self.set(addr, data);
            self.set(addr + 4, units.len() as u32);
            self.set(addr + 8, units.len() as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::world::World;
    use super::*;

    fn reflect(w: &mut World) -> Reflect {
        let ge = w.get_entry;
        Reflect::probe_at(&mut w.m, world::OBJECTS, ge).expect("the layout checks out")
    }

    #[test]
    fn names_read_from_the_table_and_by_call() {
        let mut w = World::new();
        let r = reflect(&mut w);
        assert_eq!(r.name(&mut w.m, 0).as_deref(), Some("None"));
        let i = w.name("bInZoom");
        assert_eq!(r.name(&mut w.m, i).as_deref(), Some("bInZoom"));
        assert_eq!(r.name(&mut w.m, 100_000), None, "past the table");
        let ge = w.get_entry_call;
        let called = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        assert_eq!(called.name(&mut w.m, i).as_deref(), Some("bInZoom"));
        let a = w.a;
        assert_eq!(r.object_name(&mut w.m, a).as_deref(), Some("Derived0"));
    }

    #[test]
    fn a_reused_name_index_reads_the_new_text() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let ge = w.get_entry_call;
        let called = Reflect::probe_at(&mut w.m, world::OBJECTS, ge).unwrap();
        let i = w.name("Derived1");
        assert_eq!(r.name(&mut w.m, i).as_deref(), Some("Derived1"));
        assert_eq!(called.name(&mut w.m, i).as_deref(), Some("Derived1"));
        // A garbage collection freed the name and a new one took its index.
        w.replace_name(i, "Pawn7");
        assert_eq!(r.name(&mut w.m, i).as_deref(), Some("Pawn7"));
        assert_eq!(called.name(&mut w.m, i).as_deref(), Some("Pawn7"));
        // ... and in the same memory.
        let entry = w.m.mem().read_u32(w.m.mem().read_u32(world::NAMES).unwrap() + 4 * i).unwrap();
        w.m.mem_mut().write_u16(entry + layout::NAME_ENTRY_TEXT, u16::from(b'Q')).unwrap();
        assert_eq!(r.name(&mut w.m, i).as_deref(), Some("Qawn7"));
        assert_eq!(called.name(&mut w.m, i).as_deref(), Some("Qawn7"));
    }

    #[test]
    fn a_destroyed_actor_is_not_live() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (actor, class) = (w.actor, w.actor_class);
        assert_eq!(r.objects_of_class(&mut w.m, "Actor"), vec![(actor, class)]);
        assert!(r.is_alive(&mut w.m, actor, class));
        // `bHidden` shares the dword: only `bDeleteMe`'s bit counts.
        w.set(actor + 0x58, 1);
        assert!(r.is_alive(&mut w.m, actor, class));
        // `Destroy` ran: the memory is still there until the level cleans up.
        w.set(actor + 0x58, 2);
        assert!(!r.is_alive(&mut w.m, actor, class));
        assert!(r.objects_of_class(&mut w.m, "Actor").is_empty());
        // Not an actor: no such flag.
        let (a, derived) = (w.a, w.derived);
        w.set(a + 0x58, 2);
        assert!(r.is_alive(&mut w.m, a, derived));
    }

    #[test]
    fn describe_names_table_objects_and_refuses_anything_else() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let a = w.a;
        let d = r.describe(&mut w.m, a).expect("a table object");
        assert!(d.contains("Derived0"), "{d}");
        assert!(d.ends_with("(Derived)"), "{d}");
        // A pointer into the middle of an object, a small number and unmapped memory.
        assert_eq!(r.describe(&mut w.m, a + 4), None);
        assert_eq!(r.describe(&mut w.m, 0xde9), None);
        assert_eq!(r.describe(&mut w.m, 0xF000_0000), None);
    }

    #[test]
    fn find_property_walks_supers() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let d = w.derived;
        assert_eq!(
            r.find_property(&mut w.m, d, "iCount"),
            Some(Prop { offset: 0x2c, kind: PropKind::Int, bitmask: 0 }),
            "declared on the super"
        );
        assert_eq!(
            r.find_property(&mut w.m, d, "target"),
            Some(Prop { offset: 0x48, kind: PropKind::Object, bitmask: 0 }),
            "script names ignore case"
        );
        assert_eq!(r.find_property(&mut w.m, d, "Name").map(|p| p.kind), Some(PropKind::Name), "Object's");
        let b = w.base;
        assert_eq!(r.find_property(&mut w.m, b, "Target"), None, "only the subclass has it");
        assert_eq!(r.find_property(&mut w.m, d, "Location"), None, "structs are not read");
        assert_eq!(r.find_property(&mut w.m, d, "Missing"), None);
    }

    #[test]
    fn a_property_found_once_is_found_again_without_a_name_lookup() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (b, d) = (w.base, w.derived);
        let all = |r: &Reflect, w: &mut World| {
            (
                r.find_property(&mut w.m, d, "iCount"),
                r.find_property(&mut w.m, d, "Missing"),
                r.find_struct(&mut w.m, d, "Location"),
                r.find_struct(&mut w.m, d, "Missing"),
                // The same name as another kind, and in another class: answers of their own.
                r.find_struct(&mut w.m, d, "iCount"),
                r.find_property(&mut w.m, d, "Location"),
                r.find_property(&mut w.m, b, "Target"),
                r.find_property(&mut w.m, d, "Target").map(|p| p.offset),
            )
        };
        let first = all(&r, &mut w);
        assert_eq!(first.0, Some(Prop { offset: 0x2c, kind: PropKind::Int, bitmask: 0 }));
        assert_eq!((first.1, first.2, first.3), (None, Some(0x3c), None));
        assert_eq!((first.4, first.5, first.6, first.7), (None, None, None, Some(0x48)));
        let before = r.name_lookups();
        assert_eq!(all(&r, &mut w), first);
        assert_eq!(r.name_lookups() - before, 0, "the class's fields were walked again");
        // What was found stays over a rescan.
        r.forget();
        let before = r.name_lookups();
        assert_eq!(r.find_property(&mut w.m, d, "iCount"), first.0);
        assert_eq!(r.find_struct(&mut w.m, d, "Location"), first.2);
        assert_eq!(r.name_lookups() - before, 0, "a rescan lost what the class has");
    }

    #[test]
    fn a_property_is_looked_up_anew_when_the_class_is_another_one() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let d = w.derived;
        assert_eq!(r.find_property(&mut w.m, d, "Target").map(|p| p.offset), Some(0x48));
        assert_eq!(r.find_struct(&mut w.m, d, "Location"), Some(0x3c));
        // The class object freed and used again for a class of another name and other fields.
        let other = w.name("Other");
        w.set(d + layout::OBJ_NAME, other);
        w.set(d + layout::STRUCT_CHILDREN, 0);
        w.set(d + layout::FIELD_SUPER, 0);
        assert_eq!(r.find_property(&mut w.m, d, "Target"), None);
        assert_eq!(r.find_struct(&mut w.m, d, "Location"), None);
    }

    #[test]
    fn nothing_known_of_a_class_outlives_a_collection() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (a, d, base) = (w.a, w.derived, w.base);
        assert_eq!(r.find_property(&mut w.m, d, "iCount").map(|p| p.offset), Some(0x2c));
        assert_eq!(r.objects_of_class(&mut w.m, "Base").len(), 2);
        // Freed, and another class like it in the same place: only a field it has from its super
        // sits elsewhere.
        let mut f = w.m.mem().read_u32(base + layout::STRUCT_CHILDREN).unwrap();
        while w.m.mem().read_u32(f + layout::PROP_OFFSET).unwrap() != 0x2c {
            f = w.m.mem().read_u32(f + layout::FIELD_NEXT).unwrap();
        }
        w.set(f + layout::PROP_OFFSET, 0x70);
        assert_eq!(r.find_property(&mut w.m, d, "iCount").map(|p| p.offset), Some(0x2c), "kept in play");
        let before = r.name_lookups();
        let index = w.m.mem().read_u32(d + layout::OBJ_NAME).unwrap();
        r.name(&mut w.m, index);
        assert!(!r.cache.borrow().is_empty());
        crate::staticbatch::set_counted(&mut w.m, Some(1));
        r.name(&mut w.m, index);
        assert_eq!(r.cache.borrow().len(), 1, "a name asked for by itself drops the old ones too");
        assert_eq!(r.find_property(&mut w.m, d, "iCount").map(|p| p.offset), Some(0x70));
        assert!(r.objects_of_class(&mut w.m, "Base").iter().any(|x| x.0 == a));
        assert!(r.name_lookups() > before, "the names as well");
        // Where nobody counts the collections, each rescan drops it all.
        let mut w = World::new();
        crate::staticbatch::set_counted(&mut w.m, None);
        let r = reflect(&mut w);
        r.find_property(&mut w.m, w.derived, "iCount");
        r.objects_of_class(&mut w.m, "Base");
        let empty = || [r.fields.borrow().is_empty(), r.chains.borrow().is_empty(), r.delete_me.borrow().is_empty()];
        assert_eq!(empty(), [false; 3]);
        r.forget();
        assert_eq!(empty(), [true; 3]);
    }

    #[test]
    fn a_property_missed_before_is_found_after_the_class_changed_or_a_rescan() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (d, int) = (w.derived, w.class("IntProperty", 0));
        assert_eq!(r.find_property(&mut w.m, d, "iLate"), None);
        w.prop(d, "iLate", int, 0x60, 0);
        r.forget();
        assert_eq!(r.find_property(&mut w.m, d, "iLate").map(|p| p.offset), Some(0x60), "after a rescan");
        // Loaded again at the same place: its first field is another one.
        let old = w.m.mem().read_u32(d + layout::STRUCT_CHILDREN).unwrap();
        w.set(d + layout::STRUCT_CHILDREN, 0);
        w.prop(d, "iLate", int, 0x64, 0);
        assert_ne!(w.m.mem().read_u32(d + layout::STRUCT_CHILDREN).unwrap(), old);
        assert_eq!(r.find_property(&mut w.m, d, "iLate").map(|p| p.offset), Some(0x64), "loaded again");
    }

    #[test]
    fn find_function_walks_supers_and_skips_properties() {
        let mut w = World::new();
        let function = w.class("Function", 0);
        let int = w.class("IntProperty", 0);
        let (b, d) = (w.base, w.derived);
        let f = w.prop(b, "LeaveForGame", function, 0, 0);
        w.prop(d, "Reset", int, 0x60, 0);
        let r = reflect(&mut w);
        assert_eq!(r.find_function(&mut w.m, d, "leaveforgame"), Some(f), "declared on the super");
        assert_eq!(r.find_function(&mut w.m, d, "Reset"), None, "a property, not a function");
        assert_eq!(r.find_function(&mut w.m, d, "Missing"), None);
    }

    #[test]
    fn bool_reads_through_bitmask() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (a, d) = (w.a, w.derived);
        let on = r.find_property(&mut w.m, d, "bOn").unwrap();
        assert_eq!(on.bitmask, 4);
        w.set(a + 0x30, 0b0100);
        assert_eq!(r.read(&mut w.m, a, &on).as_deref(), Some("True"));
        w.set(a + 0x30, 0b1011);
        assert_eq!(r.read(&mut w.m, a, &on).as_deref(), Some("False"), "the other bits are other bools");
        let other = r.find_property(&mut w.m, d, "bOther").unwrap();
        assert_eq!(r.read(&mut w.m, a, &other).as_deref(), Some("True"));
    }

    #[test]
    fn every_kind_reads_as_text() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (a, b, d) = (w.a, w.b, w.derived);
        let tag = w.name("Sight2");
        w.set(a + 0x2c, (-3i32) as u32);
        w.set(a + 0x34, 1.5f32.to_bits());
        w.set(a + 0x38, 0xffff_ff07);
        w.set(a + 0x48, b);
        w.set(a + 0x4c, tag);
        w.set_str(a + 0x50, "red dot");
        let mut get = |p: &str| {
            let prop = r.find_property(&mut w.m, d, p).unwrap();
            r.read(&mut w.m, a, &prop).unwrap()
        };
        assert_eq!(get("iCount"), "-3");
        assert_eq!(get("fSpeed"), "1.5");
        assert_eq!(get("eMode"), "7", "a byte reads one byte");
        assert_eq!(get("Target"), "Base0");
        assert_eq!(get("Tag"), "Sight2");
        assert_eq!(get("Label"), "red dot");
        w.set(a + 0x48, 0);
        w.set(a + 0x50, 0);
        w.set(a + 0x54, 0);
        let mut get = |p: &str| {
            let prop = r.find_property(&mut w.m, d, p).unwrap();
            r.read(&mut w.m, a, &prop).unwrap()
        };
        assert_eq!(get("Target"), "None");
        assert_eq!(get("Label"), "");
    }

    #[test]
    fn census_counts_by_class_and_lists_levels() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let object = w.class("Object2", 0);
        let level_class = w.class("Level", object);
        let (actor_class, derived) = (w.actor_class, w.derived);
        let class_class = w.m.mem().read_u32(actor_class + layout::OBJ_CLASS).unwrap();
        w.set(object + layout::OBJ_CLASS, class_class);
        w.set(level_class + layout::OBJ_CLASS, class_class);
        let pkg = w.object("teamshadow_kh1", derived);
        let lvl = w.object("MyLevel", level_class);
        w.set(lvl + layout::OBJ_OUTER, pkg);
        let a2 = w.object("Actor1", actor_class);
        w.set(a2 + layout::OBJ_FLAGS, layout::RF_UNREACHABLE);
        let c = r.census(&mut w.m, 3);
        assert_eq!(c.levels, vec!["teamshadow_kh1.MyLevel".to_string()]);
        assert_eq!(c.actors, 2, "Actor0 and Actor1");
        assert_eq!(c.unreachable, 1);
        assert!(c.by_class.len() <= 3);
        assert!(c.by_class.windows(2).all(|p| p[0].1 >= p[1].1));
        let full = r.census(&mut w.m, usize::MAX);
        assert_eq!(full.by_class.iter().find(|(n, _)| n == "Actor").map(|x| x.1), Some(2));
        assert_eq!(full.by_class.iter().map(|x| x.1).sum::<u32>(), full.objects);
        // In parts: the same.
        let (mut walk, mut steps) = (CensusWalk::default(), 1);
        while !r.census_step(&mut w.m, &mut walk, 2) {
            steps += 1;
        }
        assert_eq!(walk.finish(usize::MAX), full);
        assert_eq!(steps, full.slots.div_ceil(2));
    }

    #[test]
    fn objects_of_class_includes_subclasses() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (a, b, base, derived) = (w.a, w.b, w.base, w.derived);
        let mut found = r.objects_of_class(&mut w.m, "base");
        found.sort();
        let mut want = vec![(a, derived), (b, base)];
        want.sort();
        assert_eq!(found, want);
        assert_eq!(r.objects_of_class(&mut w.m, "Derived"), vec![(a, derived)]);
        assert!(r.objects_of_class(&mut w.m, "Nothing").is_empty());
    }

    /// The object-table scans run from telemetry several times a second at worst (stuck
    /// operators, the possession probe); each used to look up every class's super-chain names
    /// again (our Safe House profile: 9 ms a scan). The chains stay cached across `forget`,
    /// checked against each class's own name and super, so an unchanged level looks up no name.
    #[test]
    fn a_second_scan_of_unchanged_classes_looks_up_no_names() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (a, derived) = (w.a, w.derived);
        assert_eq!(r.objects_of_class(&mut w.m, "Derived"), vec![(a, derived)]);
        let first = r.name_lookups();
        assert!(first > 0);
        r.forget();
        assert_eq!(r.objects_of_class(&mut w.m, "Derived"), vec![(a, derived)]);
        assert_eq!(r.name_lookups(), first, "the unchanged classes were looked up again");
        // The class object now holds another class (freed and reused): it is looked at afresh.
        let other = w.name("Other");
        w.set(derived + layout::OBJ_NAME, other);
        assert!(r.objects_of_class(&mut w.m, "Derived").is_empty());
        assert_eq!(r.objects_of_class(&mut w.m, "Other"), vec![(a, derived)]);
    }

    #[test]
    fn a_scan_in_parts_finds_what_one_pass_finds() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let names = ["Base", "Actor", "Default__Derived", "Missing"];
        let whole = r.objects_of_classes(&mut w.m, &names);
        assert!(whole.len() >= 4, "{whole:?}");
        for slots in [1, 3, 7, 1000] {
            let mut walk = r.walk(&names);
            let mut parts = 1;
            while !r.step(&mut w.m, &mut walk, slots) {
                parts += 1;
            }
            assert_eq!(walk.out, whole, "{slots} at a time");
            assert_eq!(parts, r.object_count(&w.m).div_ceil(slots), "{slots} at a time");
        }
        // The table got shorter between two parts (a collection): the scan ends.
        let mut walk = r.walk(&names);
        let count = r.object_count(&w.m);
        assert!(!r.step(&mut w.m, &mut walk, count - 1));
        w.set(world::OBJECTS + 4, 5);
        assert!(r.step(&mut w.m, &mut walk, 1));
    }

    #[test]
    fn a_second_look_for_derived_classes_looks_up_no_names() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let first = r.classes_derived_from(&mut w.m, &["Base", "derived", "Missing"]);
        assert_eq!(first, [(0, w.base), (0, w.derived), (1, w.derived)], "in table order, each name's in its order");
        r.forget();
        let before = r.name_lookups();
        assert_eq!(r.classes_derived_from(&mut w.m, &["Base", "derived", "Missing"]), first);
        assert_eq!(r.name_lookups() - before, 0, "unchanged classes were looked up again");
    }

    #[test]
    fn a_default_name_finds_the_class_object_itself() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (a, base, derived) = (w.a, w.base, w.derived);
        let class_class = r.class_of(&w.m, base).unwrap();
        let found = r.objects_of_classes(&mut w.m, &["Derived", "default__Base", "Default__Missing"]);
        assert_eq!(found.len(), 2, "not the subclass: {found:?}");
        assert!(found.contains(&(0, a, derived)) && found.contains(&(1, base, class_class)), "{found:?}");
    }

    #[test]
    fn stale_object_is_skipped() {
        let mut w = World::new();
        let r = reflect(&mut w);
        let (a, b, base, derived) = (w.a, w.b, w.base, w.derived);
        assert!(r.is_live(&w.m, a, derived));
        // The memory now holds another object: its class pointer changed.
        w.set(a + layout::OBJ_CLASS, base);
        assert!(!r.is_live(&w.m, a, derived));
        w.set(a + layout::OBJ_CLASS, derived);
        w.set(a + layout::OBJ_FLAGS, layout::RF_DESTROYED);
        assert!(!r.is_live(&w.m, a, derived), "destroyed");
        assert_eq!(r.objects_of_class(&mut w.m, "Derived"), vec![], "destroyed objects are not found");
        // Freed: its slot in the table is empty.
        let index = w.m.mem().read_u32(b + layout::OBJ_INDEX).unwrap();
        let table = w.m.mem().read_u32(world::OBJECTS).unwrap();
        w.set(table + 4 * index, 0);
        assert!(!r.is_live(&w.m, b, base));
    }

    #[test]
    fn a_layout_mismatch_is_refused() {
        let mut w = World::new();
        // The name table's first entry is not `None`.
        let entry = w.m.mem().read_u32(w.m.mem().read_u32(world::NAMES).unwrap()).unwrap();
        w.m.mem_mut().write_u16(entry + layout::NAME_ENTRY_TEXT, u16::from(b'X')).unwrap();
        let ge = w.get_entry;
        assert!(matches!(Reflect::probe_at(&mut w.m, world::OBJECTS, ge), Err(NotReady::Mismatch(_))));
        // `Object.Name` not where the reader expects it.
        let mut w = World::new();
        let r = reflect(&mut w);
        let object = r.objects_of_class(&mut w.m, "Class").into_iter().find(|&(c, _)| {
            r.object_name(&mut w.m, c).as_deref() == Some("Object")
        });
        let (object, _) = object.unwrap();
        let mut name_prop = w.m.mem().read_u32(object + layout::STRUCT_CHILDREN).unwrap();
        while r.object_name(&mut w.m, name_prop).as_deref() != Some("Name") {
            name_prop = w.m.mem().read_u32(name_prop + layout::FIELD_NEXT).unwrap();
        }
        w.set(name_prop + layout::PROP_OFFSET, 0x30);
        let ge = w.get_entry;
        assert!(matches!(Reflect::probe_at(&mut w.m, world::OBJECTS, ge), Err(NotReady::Mismatch(_))));
    }

    #[test]
    fn an_empty_table_is_not_ready_yet() {
        let mut w = World::new();
        w.set(world::OBJECTS + 4, 0);
        let ge = w.get_entry;
        assert_eq!(Reflect::probe_at(&mut w.m, world::OBJECTS, ge).err(), Some(NotReady::Later));
    }
}
