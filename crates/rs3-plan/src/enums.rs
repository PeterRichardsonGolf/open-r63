//! The byte enums stored per waypoint (declared in `Object.uc`).

use serde::de::{self, Deserializer, Visitor};
use serde::{Serialize, Serializer};

macro_rules! byte_enum {
    ($(#[$m:meta])* $name:ident, $what:literal, [$(($val:literal, $s:literal $(, $alias:literal)*)),+ $(,)?]) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub struct $name(pub u8);

        impl $name {
            const NAMES: &'static [(u8, &'static str)] = &[$(($val, $s)),+];

            pub fn name(self) -> Option<&'static str> {
                Self::NAMES.iter().find(|(v, _)| *v == self.0).map(|(_, n)| *n)
            }

            pub fn from_name(s: &str) -> Option<Self> {
                let s = s.to_ascii_lowercase();
                $(if s == $s $(|| s == $alias)* { return Some($name($val)); })+
                None
            }

            pub fn known_names() -> String {
                Self::NAMES.iter().map(|(_, n)| *n).collect::<Vec<_>>().join(", ")
            }

            pub fn is_known(self) -> bool {
                self.name().is_some()
            }

            /// Parses a JSON value: a name, or a raw number.
            pub fn from_json(v: &serde_json::Value) -> Result<Self, String> {
                match v {
                    serde_json::Value::String(s) => Self::from_name(s)
                        .ok_or_else(|| format!("unknown {} {:?} (one of: {})", $what, s, Self::known_names())),
                    serde_json::Value::Number(n) => n
                        .as_u64()
                        .filter(|n| *n <= 255)
                        .map(|n| $name(n as u8))
                        .ok_or_else(|| format!("{} must be a name or a number 0..255", $what)),
                    _ => Err(format!("{} must be a string or number", $what)),
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                match self.name() {
                    Some(n) => s.serialize_str(n),
                    None => s.serialize_u8(self.0),
                }
            }
        }

        impl<'de> de::Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                struct V;
                impl Visitor<'_> for V {
                    type Value = $name;
                    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                        write!(f, "a {} name or number", $what)
                    }
                    fn visit_str<E: de::Error>(self, s: &str) -> Result<$name, E> {
                        $name::from_name(s).ok_or_else(|| E::custom(format!(
                            "unknown {} {:?} (one of: {})", $what, s, $name::known_names())))
                    }
                    fn visit_u64<E: de::Error>(self, n: u64) -> Result<$name, E> {
                        u8::try_from(n).map($name).map_err(E::custom)
                    }
                }
                d.deserialize_any(V)
            }
        }
    };
}

byte_enum!(
    /// `EMovementMode`: how the team moves to the next waypoint.
    MovementMode,
    "movement mode",
    [(0, "assault"), (1, "infiltrate"), (2, "recon")]
);

byte_enum!(
    /// `EMovementSpeed`.
    MovementSpeed,
    "movement speed",
    [(0, "blitz"), (1, "normal"), (2, "cautious")]
);

byte_enum!(
    /// `EPlanAction`: what the team does at the waypoint.
    PlanAction,
    "action",
    [
        (0, "none"),
        (1, "frag"),
        (2, "flash"),
        (3, "gas"),
        (4, "smoke"),
        (5, "snipe", "snipe_go_code"),
        (6, "breach"),
        (7, "open_door"),
    ]
);

byte_enum!(
    /// `EPlanActionType`: the kind of waypoint. The three go code kinds hold the team there
    /// until the player calls that go code.
    ActionType,
    "action type",
    [
        (0, "normal"),
        (1, "milestone"),
        (2, "go_code_a", "alpha"),
        (3, "go_code_b", "bravo"),
        (4, "go_code_c", "charlie"),
        (5, "delete"),
    ]
);

impl ActionType {
    /// The go code this waypoint waits for (`alpha`, `bravo` or `charlie`).
    pub fn go_code(self) -> Option<&'static str> {
        match self.0 {
            2 => Some("alpha"),
            3 => Some("bravo"),
            4 => Some("charlie"),
            _ => None,
        }
    }
}
