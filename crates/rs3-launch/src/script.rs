//! Input scripts: window events by frame, plus screenshots, for scripted runs and tests.
//!
//! One command per line (`#` starts a comment):
//! - `<frame> move <x> <y>`: the mouse to client coordinates
//! - `<frame> click <x> <y>`: move there, left button down 2 frames later and up 2 after that
//! - `<frame> key <vk> down|up`: a key by Win32 virtual-key code (decimal or 0x hex)
//! - `<frame> console <text>`: type `<text>` into the game console and run it. From `frame`,
//!   one event per frame: `~` down/up (opens the console), Shift down/up, each character,
//!   Enter down/up, `~` down/up (closes it). `<text>` is the rest of the line up to any `#`.
//! - `<frame> map <Map> [observer] [game <type>] [plan <file>]`: start a single-player mission
//!   without the menus (as an observer with `observer`), from the main menu at or after `frame`
//!   (see [`crate::mapstart`]). `<type>` is a
//!   game class or a name (`hunt`, `mission`...; default: the plan's own); `<file>` (the rest of
//!   the line, spaces kept) is a path or is under a tree's `Save/Plan`. More than one `map` run
//!   one after the other: put a `leave` before each, and about 600 frames for the menus.
//! - `<frame> leave [step]`: leave the running mission the way the menus do
//!   (`R6Console.LeaveR6Game`; `step` is an `eLeaveGame`, default 5, the custom mission menu),
//!   with the cleanup the game does between missions.
//! - `<frame> shot <name>`: capture the back buffer after that frame
//! - `<frame> quit`: close the window
//!
//! Recordings (each session's `input.txt`) use raw lines, replayed exactly as recorded (client
//! coordinates, never scaled by the cursor gain):
//! - `# window <w>x<h>`: the host window size of the recorded run
//! - `<frame> hmove <x> <y>`, `<frame> delta <dx> <dy>`, `<frame> button <n> down|up`,
//!   `<frame> wheel <n>`, `<frame> char <code point>`, `<frame> focus 0|1`, `<frame> close`
//! - `<frame> key <vk> down|up <scan>`: a key with its recorded scan code

use win_api::window::HostEvent;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Script {
    /// Hand-written events (mouse targets in game-cursor coordinates).
    pub events: Vec<(u64, HostEvent)>,
    pub shots: Vec<(u64, String)>,
    /// Recorded events, replayed as they are.
    pub raw: Vec<(u64, HostEvent)>,
    /// The recorded run's host window size (`# window WxH`).
    pub window: Option<(u32, u32)>,
    /// The first `map` step: start a mission without the menus.
    pub map: Option<crate::mapstart::MapStep>,
    /// The `leave` and further `map` steps after it, in script order.
    pub chain: Vec<crate::mapstart::Chain>,
}

/// One recorded event as a script line (None for window-state events, which replay derives).
pub fn format_event(frame: u64, e: &HostEvent) -> Option<String> {
    let ud = |d: bool| if d { "down" } else { "up" };
    Some(match *e {
        HostEvent::Key { vk, scan, down } => format!("{frame} key {vk:#04x} {} {scan:#x}", ud(down)),
        HostEvent::Char(c) => format!("{frame} char {}", c as u32),
        HostEvent::MouseMove { x, y } => format!("{frame} hmove {x} {y}"),
        HostEvent::MouseDelta { dx, dy } => format!("{frame} delta {dx} {dy}"),
        HostEvent::MouseButton { button, down } => format!("{frame} button {button} {}", ud(down)),
        HostEvent::Wheel(n) => format!("{frame} wheel {n}"),
        HostEvent::Focus(on) => format!("{frame} focus {}", u8::from(on)),
        HostEvent::Close => format!("{frame} close"),
        HostEvent::Resize { .. } | HostEvent::Minimized(_) => return None,
    })
}

fn num(s: &str) -> Result<u64, String> {
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u64::from_str_radix(h, 16),
        None => s.parse(),
    }
    .map_err(|_| format!("not a number: {s:?}"))
}

/// PC/AT set-1 scan code of a virtual key (US layout), 0 when unknown.
fn scan_of(vk: u8) -> u16 {
    const LETTERS: [u16; 26] = [
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
    ];
    match vk {
        b'A'..=b'Z' => LETTERS[usize::from(vk - b'A')],
        b'1'..=b'9' => u16::from(vk - b'1') + 0x02,
        b'0' => 0x0B,
        0x08 => 0x0E, // backspace
        0x09 => 0x0F, // tab
        0x0D => 0x1C, // enter
        0x10 => 0x2A, // left shift
        0x1B => 0x01, // escape
        0xC0 => 0x29, // ` and ~
        0x20 => 0x39, // space
        0x25 => 0x14B,
        0x26 => 0x148,
        0x27 => 0x14D,
        0x28 => 0x150,
        _ => 0,
    }
}

/// The console key: `~` (`VK_OEM_3`), bound as `Tilde=Console` in the player's `user.ini`.
const VK_CONSOLE: u8 = 0xC0;
const VK_SHIFT: u8 = 0x10;
const VK_RETURN: u8 = 0x0D;

/// The events that type `text` into the game console and run it, one per frame from `frame`:
/// `~` down and up (opens it), Shift down and up, one character per frame, Enter down and up
/// (runs the line; the console stays open), then `~` down and up (closes it).
///
/// The Shift tap is needed: opening the console sets `bIgnoreKeys`, which drops typed
/// characters until the next key press, and a character alone carries no press. Shift is a
/// press that types nothing and that the open console swallows.
pub(crate) fn console_events(frame: u64, text: &str) -> Vec<(u64, HostEvent)> {
    let key = |vk: u8, down| HostEvent::Key {
        vk,
        scan: scan_of(vk),
        down,
    };
    let mut out = Vec::new();
    let mut f = frame;
    let tap = |out: &mut Vec<(u64, HostEvent)>, f: &mut u64, vk| {
        out.push((*f, key(vk, true)));
        out.push((*f + 1, key(vk, false)));
        *f += 2;
    };
    tap(&mut out, &mut f, VK_CONSOLE);
    tap(&mut out, &mut f, VK_SHIFT);
    for c in text.chars() {
        out.push((f, HostEvent::Char(c)));
        f += 1;
    }
    tap(&mut out, &mut f, VK_RETURN);
    tap(&mut out, &mut f, VK_CONSOLE);
    out
}

fn updown(w: Option<&str>) -> Result<bool, String> {
    match w {
        Some("down") => Ok(true),
        Some("up") => Ok(false),
        _ => Err("expected down or up".into()),
    }
}

impl Script {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut s = Script::default();
        for (i, raw) in text.lines().enumerate() {
            if let Some(size) = raw.trim().strip_prefix("# window ") {
                s.window = size
                    .trim()
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                continue;
            }
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let err = |e: String| format!("script line {}: {e}: {raw:?}", i + 1);
            let w: Vec<&str> = line.split_whitespace().collect();
            let frame = num(w[0]).map_err(err)?;
            let int = |k: usize| -> Result<i32, String> {
                w.get(k)
                    .ok_or_else(|| err("missing argument".into()))
                    .and_then(|v| v.parse().map_err(|_| err(format!("not a number: {v:?}"))))
            };
            match w.get(1).copied() {
                Some("move") => s.events.push((
                    frame,
                    HostEvent::MouseMove {
                        x: int(2)?,
                        y: int(3)?,
                    },
                )),
                Some("click") => {
                    s.events.push((
                        frame,
                        HostEvent::MouseMove {
                            x: int(2)?,
                            y: int(3)?,
                        },
                    ));
                    s.events.push((
                        frame + 2,
                        HostEvent::MouseButton {
                            button: 0,
                            down: true,
                        },
                    ));
                    s.events.push((
                        frame + 4,
                        HostEvent::MouseButton {
                            button: 0,
                            down: false,
                        },
                    ));
                }
                Some("key") => {
                    let vk =
                        num(w.get(2).ok_or_else(|| err("missing key".into()))?).map_err(err)?;
                    let vk = u8::try_from(vk).map_err(|_| err("virtual key above 255".into()))?;
                    let down = updown(w.get(3).copied()).map_err(err)?;
                    match w.get(4) {
                        Some(sc) => {
                            let scan = num(sc).map_err(err)?;
                            let scan = u16::try_from(scan)
                                .map_err(|_| err("scan code above 0xFFFF".into()))?;
                            s.raw.push((frame, HostEvent::Key { vk, scan, down }));
                        }
                        None => s.events.push((
                            frame,
                            HostEvent::Key {
                                vk,
                                scan: scan_of(vk),
                                down,
                            },
                        )),
                    }
                }
                Some("hmove") => s.raw.push((
                    frame,
                    HostEvent::MouseMove {
                        x: int(2)?,
                        y: int(3)?,
                    },
                )),
                Some("delta") => s.raw.push((
                    frame,
                    HostEvent::MouseDelta {
                        dx: int(2)?,
                        dy: int(3)?,
                    },
                )),
                Some("button") => {
                    let button = u8::try_from(int(2)?).map_err(|_| err("bad button".into()))?;
                    let down = updown(w.get(3).copied()).map_err(err)?;
                    s.raw.push((frame, HostEvent::MouseButton { button, down }));
                }
                Some("wheel") => s.raw.push((frame, HostEvent::Wheel(int(2)?))),
                Some("char") => {
                    let c = u32::try_from(int(2)?)
                        .ok()
                        .and_then(char::from_u32)
                        .ok_or_else(|| err("not a character".into()))?;
                    s.raw.push((frame, HostEvent::Char(c)));
                }
                Some("focus") => s.raw.push((frame, HostEvent::Focus(int(2)? != 0))),
                Some("close") => s.raw.push((frame, HostEvent::Close)),
                Some("shot") => {
                    let name = w.get(2).ok_or_else(|| err("missing name".into()))?;
                    s.shots.push((frame, (*name).to_owned()));
                }
                Some("console") => {
                    // The rest of the line after `<frame> console`, inner spaces kept.
                    let text = line[w[0].len()..].trim_start()["console".len()..].trim();
                    if text.is_empty() {
                        return Err(err("missing console text".into()));
                    }
                    s.events.extend(console_events(frame, text));
                }
                Some("map") => {
                    let args = line[w[0].len()..].trim_start()["map".len()..].trim();
                    let step = crate::mapstart::MapStep::parse(frame, args).map_err(err)?;
                    if s.map.is_none() {
                        s.map = Some(step);
                    } else {
                        s.chain.push(crate::mapstart::Chain::Map(step));
                    }
                }
                Some("leave") => {
                    let to = match w.get(2) {
                        Some(n) => u8::try_from(num(n).map_err(|e| err(e.to_string()))?)
                            .ok()
                            .filter(|&n| n <= 9)
                            .ok_or_else(|| err("a leave step is 0 to 9".into()))?,
                        None => 5,
                    };
                    s.chain.push(crate::mapstart::Chain::Leave { frame, to });
                }
                Some("quit") => s.events.push((frame, HostEvent::Close)),
                other => return Err(err(format!("unknown command {other:?}"))),
            }
        }
        s.events.sort_by_key(|(f, _)| *f);
        s.raw.sort_by_key(|(f, _)| *f);
        Ok(s)
    }

    /// The events as host input. Mouse targets are positions of the game's own cursor, which
    /// starts at `centre` (where the game warps the system cursor when it captures the mouse)
    /// and moves `gain` pixels per host pixel; they become the host positions that put the
    /// game's cursor there.
    pub fn host_events(&self, centre: (i32, i32), gain: f32) -> Vec<(u64, HostEvent)> {
        let host = |t: i32, c: i32| c + ((t - c) as f32 / gain).round() as i32;
        self.events
            .iter()
            .map(|&(f, e)| match e {
                HostEvent::MouseMove { x, y } => (
                    f,
                    HostEvent::MouseMove {
                        x: host(x, centre.0),
                        y: host(y, centre.1),
                    },
                ),
                e => (f, e),
            })
            .collect()
    }

    /// The last frame the script acts on.
    pub fn last_frame(&self) -> u64 {
        let e = self.events.iter().chain(&self.raw).map(|(f, _)| *f);
        e.chain(self.shots.iter().map(|(f, _)| *f))
            .chain(self.map.iter().map(|m| m.frame))
            .chain(self.chain.iter().map(|c| match c {
                crate::mapstart::Chain::Leave { frame, .. } => *frame,
                crate::mapstart::Chain::Map(m) => m.frame,
            }))
            .max()
            .unwrap_or(0)
    }
}
