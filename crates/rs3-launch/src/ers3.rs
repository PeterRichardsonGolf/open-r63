//! Glue for the EnhancedRS3 port's player settings (group 1): which mouse gain applies (look or menu cursor), and its
//! telemetry.

use serde_json::{Value, json};
use x86_jit::Machine;

/// The gain for a frame: the menu cursor's while a menu is up or unknown (the game starts in its
/// menus, and an unreadable signal must not move the menu cursor at the look speed), else look.
pub fn gain_for(menu_up: Option<bool>, look: f64, cursor: f64) -> f64 {
    if menu_up == Some(false) { look } else { cursor }
}

/// The two multipliers and what applies now (a machine extension).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Input {
    look: f64,
    cursor: f64,
    menu_up: Option<bool>,
    gain: f64,
}

/// Starts the gain at the menu cursor's (before the first menu read).
pub fn install_input(m: &mut Machine, look: f64, cursor: f64) {
    m.set_ext(Input { look, cursor, menu_up: None, gain: cursor });
    win_api::window::set_mouse_gain(m, cursor);
}

/// Picks the gain for this frame's menu state and hands it to the window when it changes.
pub fn input_frame(m: &mut Machine, menu_up: Option<bool>) {
    let Some(i) = m.ext::<Input>().copied() else { return };
    let gain = gain_for(menu_up, i.look, i.cursor);
    if let Some(st) = m.ext_mut::<Input>() {
        st.menu_up = menu_up;
        st.gain = gain;
    }
    if gain != i.gain {
        win_api::window::set_mouse_gain(m, gain);
    }
}

/// `live.json`'s `input`.
pub fn input_json(m: &Machine) -> Value {
    match m.ext::<Input>() {
        Some(i) => json!({
            "look_sensitivity": i.look, "cursor_sensitivity": i.cursor,
            "gain_now": i.gain, "menu_up": i.menu_up,
        }),
        None => json!({ "look_sensitivity": 1.0, "cursor_sensitivity": 1.0, "gain_now": 1.0, "menu_up": null }),
    }
}

/// The F10 panel's piece: `mouse x1.25/x0.5  eax env 7 1.49s 12 voices`.
pub fn status_line(m: &Machine) -> String {
    let (look, cursor) = m.ext::<Input>().map_or((1.0, 1.0), |i| (i.look, i.cursor));
    let e = dsound::eax_status(m);
    let eax = if e.enabled {
        format!("eax env {} {:.2}s {} voices", e.environment, e.decay_time, e.voices_sending)
    } else if e.offered {
        "eax offered, off in game".to_owned()
    } else {
        "eax off".to_owned()
    };
    format!("mouse x{look}/x{cursor}  {eax}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_uses_cursor_game_uses_look() {
        assert_eq!(gain_for(Some(true), 1.5, 0.5), 0.5);
        assert_eq!(gain_for(Some(false), 1.5, 0.5), 1.5);
    }

    #[test]
    fn unknown_counts_as_menu() {
        // The game starts in its menus, and a failed read must not move the menu cursor at the
        // look speed.
        assert_eq!(gain_for(None, 2.0, 0.75), 0.75);
    }
}
