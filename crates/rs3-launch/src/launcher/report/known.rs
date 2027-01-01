//! What goes in of the files that this program writes as JSON: numbers, and the strings of fields
//! that are listed here. A string of any other field is taken out, whatever is in it.

use serde_json::{Map, Value};

use super::clean::{Private, REMOVED_WORD};

/// Fields with a word of the program or of the game's scripts in them: a state, a class, an object,
/// a reason.
const WORDS: [&str; 141] = [
    "act_kind", "action", "audio", "backend", "base", "base_class", "build", "by", "careful", "cb", "chain", "change",
    "class", "climbing", "controller", "controller_class", "cpuid", "ctrl_state", "current", "did", "display_mode",
    "dll", "door_locked", "doors_crossed", "doors_slowest", "driven_by", "ended", "enemy", "event", "exec", "exempt",
    "file", "first_hit_class", "first_los", "first_shot", "from", "function", "generic_eips", "health_after",
    "health_before", "hit_part", "how", "id", "jit_chain", "key", "kind", "ladder", "lead", "leader_state", "levels",
    "map", "members", "menu_size", "missing", "mode", "mode_name", "move_target", "name", "new", "next", "obj", "old",
    "opener", "order", "outcome", "pace", "pawn", "pawn_class", "pawn_state", "phase", "physics_name", "posture",
    "potential_action", "problem", "prop", "ramp", "rainbow", "rainbow_roe", "reason", "registered", "render_size",
    "renderer", "roe", "rose", "rose_mode", "route", "scope", "side", "size", "slowest", "source", "speed_name", "src",
    "stance", "start_mod", "state", "step", "switches", "tap_kind", "target", "terrorist", "test", "then", "time", "to",
    "top_thunks", "trace", "trigger", "tsc", "under", "verdict", "victim", "view_target", "viewer", "wanted", "weapon",
    "weapon_state", "where", "zulu", "x87_fuse", "pad_device", "gyro", "mouse_aim_snap", "squad_orders",
    "hud_max_aspect", "sight", "starts", "label", "screen", "adapter", "format", "present_mode", "version", "thread",
    "module", "instigator", "killer", "actor", "level", "sound", "zone",
];

/// Fields with a sentence of the program in them. They are cleaned like the text of a log.
const TEXTS: [&str; 17] = [
    "card", "class_line", "detail", "driver", "error", "errors", "exec_fallback", "exec_reason", "layers", "msg",
    "notice", "pad", "threads", "warn", "what", "why", "history",
];

/// The longest string that goes in.
const LONGEST: usize = 4000;

/// The document without the strings that are not known. What is personal is still in it: the marks
/// of the cleaning are put in on the way.
pub(super) fn known(v: &Value, private: &Private) -> Value {
    let kind = v.get("kind").and_then(Value::as_str).unwrap_or_default();
    walk(v, &Place { kind, ..Place::default() }, private)
}

#[derive(Clone, Copy, Default)]
struct Place<'a> {
    /// Of the event.
    kind: &'a str,
    /// The field that the value belongs to; that of the list for what is in a list.
    field: &'a str,
    /// Below `settings`: what the program read there, which is a word of its own.
    settings: bool,
    /// Below `values`: what the player asked to watch in the game. A text there can be anything.
    watched: bool,
}

fn walk(v: &Value, at: &Place, private: &Private) -> Value {
    match v {
        Value::String(s) => string(s, at, private),
        Value::Array(all) if at.field == "args" => {
            let all: Vec<&str> = all.iter().map(|a| a.as_str().unwrap_or_default()).collect();
            super::clean::arguments(&all).into()
        }
        Value::Array(all) => all.iter().map(|v| walk(v, at, private)).collect(),
        Value::Object(all) => {
            let mut out = Map::new();
            for (k, v) in all {
                let watched = at.watched || k == "values" || at.kind == "watch" && k == "value";
                out.insert(key(k, private), walk(v, &Place { field: k, settings: at.settings || k == "settings", watched, ..*at }, private));
            }
            Value::Object(out)
        }
        Value::Number(n) if private.mark(&n.to_string()) != n.to_string() => REMOVED_WORD.into(),
        v => v.clone(),
    }
}

fn string(s: &str, at: &Place, private: &Private) -> Value {
    let plain = s.is_empty() || s.len() < 25 && s.parse::<f64>().is_ok() || ["True", "False", "None"].contains(&s);
    if plain && private.mark(s) == s {
        return s.into();
    }
    let of_kind = matches!((at.kind, at.field), ("ect_path", "line"));
    let word = |c: char| c.is_ascii_alphanumeric() || " _.:,;/\\+-#()[]!?@$*=<>".contains(c);
    let short = at.settings && s.len() < 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || " _.:-".contains(c));
    let known = !at.watched
        && s.len() <= LONGEST
        && (short || of_kind || TEXTS.contains(&at.field) || WORDS.contains(&at.field) && s.len() <= 400 && s.chars().all(word));
    if known { private.mark_field(at.field, s).into() } else { REMOVED_WORD.into() }
}

/// The name of a field: a word of the program, or of an object of the game.
fn key(k: &str, private: &Private) -> String {
    let word = |c: char| c.is_ascii_alphanumeric() || " _.:-+#()[]!?@$*".contains(c);
    if k.len() <= 200 && k.chars().all(word) { private.mark(k) } else { REMOVED_WORD.into() }
}
