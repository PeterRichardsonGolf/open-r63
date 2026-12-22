//! From the keyboard and the pads to an [`Act`]. What the act does is up to
//! [`State`](crate::state::State).

use rs3_pad::mapper::PadState;
use rs3_pad::menu::PadMenu;
use slint::platform::Key;

pub use rs3_pad::menu::{Act, PadKind, PadNow};

/// What a key means. A key that is held (`repeat`) goes on moving the focus, but it presses
/// nothing: a dialog that comes up under a held Enter must not be answered by it.
pub fn act_of_key(text: &str, ctrl: bool, shift: bool, repeat: bool) -> Option<Act> {
    let is = |k: Key| text == slint::SharedString::from(k).as_str();
    let act = if ctrl {
        match text {
            "1" | "2" | "3" | "4" => Act::Tab(text.parse::<usize>().ok()? - 1),
            "q" | "Q" => Act::AskQuit,
            _ if is(Key::Backtab) || is(Key::Tab) && shift => Act::PrevTab,
            _ if is(Key::Tab) => Act::NextTab,
            _ => return None,
        }
    } else {
        [
            (Key::UpArrow, Act::Up),
            (Key::DownArrow, Act::Down),
            (Key::LeftArrow, Act::Left),
            (Key::RightArrow, Act::Right),
            (Key::Return, Act::Activate),
            (Key::Space, Act::Activate),
            (Key::Escape, Act::Back),
            (Key::F2, Act::Secondary),
            (Key::F5, Act::Refresh),
            (Key::Backtab, Act::PrevArea),
            (Key::Tab, if shift { Act::PrevArea } else { Act::NextArea }),
        ]
        .into_iter()
        .find_map(|(k, act)| is(k).then_some(act))?
    };
    let moves = matches!(
        act,
        Act::Up | Act::Down | Act::Left | Act::Right | Act::NextArea | Act::PrevArea
    );
    (moves || !repeat).then_some(act)
}

/// A pad: a number that it keeps while it is connected, what it is and what it says.
pub type Polled = (u32, PadNow, PadState);

/// Where the pads are read. Dropping it closes them.
pub trait PadReader {
    /// The pads that are connected now.
    fn poll(&mut self) -> Vec<Polled>;
}

#[cfg(feature = "steam-controller")]
impl PadReader for rs3_pad::sdl::MenuPads {
    fn poll(&mut self) -> Vec<Polled> {
        rs3_pad::sdl::MenuPads::poll(self)
    }
}

/// Opens the pads. Without them the launcher has the mouse and the keyboard.
#[cfg(feature = "steam-controller")]
pub fn open_pads() -> Option<Box<dyn PadReader>> {
    match rs3_pad::sdl::MenuPads::open() {
        Ok(pads) => Some(Box::new(pads)),
        Err(e) => {
            eprintln!("[launcher] no pads: {e}");
            None
        }
    }
}

/// This build reads no pads.
#[cfg(not(feature = "steam-controller"))]
pub fn open_pads() -> Option<Box<dyn PadReader>> {
    None
}

/// What there is to tell of the pads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    /// Another pad than before is in use.
    Used(PadNow),
    Act(Act),
    /// The pad in use is gone.
    Unplugged,
}

/// All pads together. The one in use is the one that was pressed last.
#[derive(Default)]
pub struct Pads {
    menus: Vec<(u32, PadMenu)>,
    in_use: Option<(u32, PadNow)>,
    /// The one that was in use when they were closed.
    before: Option<PadNow>,
}

impl Pads {
    /// Takes what the pads say at `now` seconds. While the window is not the `active` one they
    /// mean nothing: the player may be using them in another program.
    pub fn hear(&mut self, now: f64, polled: &[Polled], active: bool) -> Vec<Heard> {
        let mut out = Vec::new();
        if let Some(before) = self.before.take() {
            let same = polled.iter().find(|p| p.1 == before);
            self.in_use = same.map(|p| (p.0, p.1));
            if same.is_none() {
                out.push(Heard::Unplugged);
            }
        }
        if let Some((id, _)) = self.in_use
            && !polled.iter().any(|p| p.0 == id)
        {
            self.in_use = None;
            out.push(Heard::Unplugged);
        }
        self.menus.retain(|m| polled.iter().any(|p| p.0 == m.0));
        for (id, what, state) in polled {
            let at = self.menus.iter().position(|m| m.0 == *id);
            let at = at.unwrap_or_else(|| {
                self.menus.push((*id, PadMenu::default()));
                self.menus.len() - 1
            });
            let menu = &mut self.menus[at].1;
            if !active {
                *menu = PadMenu::default();
                continue;
            }
            let acts = menu.update(now, state);
            if !acts.is_empty() && self.in_use.is_none_or(|(used, _)| used != *id) {
                self.in_use = Some((*id, *what));
                out.push(Heard::Used(*what));
            }
            out.extend(acts.into_iter().map(Heard::Act));
        }
        out
    }

    /// The pads were closed, for the game.
    pub fn closed(&mut self) {
        self.menus.clear();
        self.before = self.in_use.take().map(|p| p.1).or(self.before);
    }
}
