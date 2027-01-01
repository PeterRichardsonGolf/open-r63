//! From the keyboard and the pads to an [`Act`]. What the act does is up to
//! [`State`](crate::state::State).

use rs3_launch::keys::pressed::input_of;
#[cfg(feature = "steam-controller")]
use rs3_launch::launcher::log;
use rs3_pad::mapper::PadState;
use rs3_pad::menu::PadMenu;
use slint::platform::Key;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{KeyCode, NamedKey, PhysicalKey};

use crate::keys_page::Pressed;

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
            (Key::F1, Act::Report),
            (Key::F2, Act::Secondary),
            (Key::F5, Act::Refresh),
            (Key::Delete, Act::Delete),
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

/// What an event of the window is to a function that waits for a key: what went down, and whether it is
/// only still held. `None`: it is of something else.
pub fn pressed(e: &WindowEvent) -> Option<(Pressed, bool)> {
    let (repeat, windows) = match e {
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
            let place = matches!(
                event.physical_key,
                PhysicalKey::Code(KeyCode::SuperLeft | KeyCode::SuperRight)
            );
            (event.repeat, place || event.logical_key == NamedKey::Super)
        }
        WindowEvent::MouseInput {
            state: ElementState::Pressed,
            ..
        }
        | WindowEvent::MouseWheel { .. } => (false, false),
        _ => return None,
    };
    let p = match input_of(e) {
        _ if windows => Pressed::Windows,
        Some(input) => Pressed::Input(input),
        // A wheel that only moves sideways, or not at all.
        None if matches!(e, WindowEvent::MouseWheel { .. }) => return None,
        None => Pressed::Unknown,
    };
    Some((p, repeat))
}

/// The key that ended the wait for one, until it comes up. The launcher hears of no other key meanwhile:
/// Ctrl with Q gives the function Ctrl, and does not quit.
#[derive(Default)]
pub struct Chosen(Option<PhysicalKey>);

impl Chosen {
    /// The wait ended with this event.
    pub fn ends(&mut self, e: &WindowEvent) {
        if let WindowEvent::KeyboardInput { event, .. } = e {
            self.0 = Some(event.physical_key);
        }
    }

    /// Whether the page must not hear of the event.
    pub fn takes(&mut self, e: &WindowEvent) -> bool {
        match e {
            WindowEvent::KeyboardInput { event, .. } => {
                self.takes_key(event.physical_key, event.state.is_pressed())
            }
            // It may come up in another window.
            WindowEvent::Focused(_) => {
                self.0 = None;
                false
            }
            _ => false,
        }
    }

    fn takes_key(&mut self, key: PhysicalKey, down: bool) -> bool {
        let takes = self.0.is_some() && down;
        if self.0 == Some(key) && !down {
            self.0 = None;
        }
        takes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_other_key_counts_until_the_chosen_one_comes_up() {
        let (ctrl, q) = (KeyCode::ControlLeft, KeyCode::KeyQ);
        let (ctrl, q) = (PhysicalKey::Code(ctrl), PhysicalKey::Code(q));
        let mut chosen = Chosen::default();
        assert!(!chosen.takes_key(q, true));
        chosen.0 = Some(ctrl);
        assert!(chosen.takes_key(ctrl, true), "it is still held");
        assert!(chosen.takes_key(q, true));
        assert!(
            !chosen.takes_key(q, false),
            "what comes up went down before"
        );
        assert!(chosen.takes_key(q, true));
        assert!(!chosen.takes_key(ctrl, false));
        assert!(!chosen.takes_key(q, true));
        chosen.0 = Some(ctrl);
        assert!(!chosen.takes(&WindowEvent::Focused(false)));
        assert!(!chosen.takes_key(q, true));
    }
}

/// A pad: a number that it keeps while it is connected, what it is and what it says. It says
/// nothing (`None`) while it is not listened to.
pub type Polled = (u32, PadNow, Option<PadState>);

/// Where the pads are read. Dropping it closes them.
pub trait PadReader {
    /// The pads that are connected now. While the window is not the `active` one, a pad that is
    /// also the desktop's mouse is left to it.
    fn poll(&mut self, active: bool) -> Vec<Polled>;
}

#[cfg(feature = "steam-controller")]
impl PadReader for rs3_pad::sdl::MenuPads {
    fn poll(&mut self, active: bool) -> Vec<Polled> {
        rs3_pad::sdl::MenuPads::poll(self, active)
    }
}

/// Opens the pads. Without them the launcher has the mouse and the keyboard.
#[cfg(feature = "steam-controller")]
pub fn open_pads() -> Option<Box<dyn PadReader>> {
    match rs3_pad::sdl::MenuPads::open() {
        Ok(pads) => Some(Box::new(pads)),
        Err(e) => {
            log::say(format_args!("[launcher] no pads: {e}"));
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
}

impl Pads {
    /// Takes what the pads say at `now` seconds. While the window is not the `active` one they
    /// mean nothing: the player may be using them in another program.
    pub fn hear(&mut self, now: f64, polled: &[Polled], active: bool) -> Vec<Heard> {
        let mut out = Vec::new();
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
            let Some(state) = state.as_ref().filter(|_| active) else {
                *menu = PadMenu::default();
                continue;
            };
            let acts = menu.update(now, state);
            if !acts.is_empty() && self.in_use.is_none_or(|(used, _)| used != *id) {
                self.in_use = Some((*id, *what));
                out.push(Heard::Used(*what));
            }
            out.extend(acts.into_iter().map(Heard::Act));
        }
        out
    }

    /// The pads were closed, for the game. None is in use until one is pressed again.
    pub fn closed(&mut self) {
        *self = Self::default();
    }
}
