//! What a player does on the pad for each of our functions, in words, for the launcher's help.

use crate::layout::{
    GEAR_ROSE_ACTION, GUN_ROSE_ACTION, POINT_AIM_ACTION, REGROUP_ACTION, ROE_ACTION, ROSE_ACTION,
    ROSE_CANCEL_ACTION, SMART_COMMAND_ACTION, TEAM_ROSE_ACTION,
};

/// The functions of ours that have a button, with what the player does.
pub const GESTURES: [(&str, &str); 9] = [
    (TEAM_ROSE_ACTION, "Hold LB"),
    (GUN_ROSE_ACTION, "Hold X"),
    (GEAR_ROSE_ACTION, "Hold Y"),
    (ROSE_ACTION, "Hold RB"),
    (SMART_COMMAND_ACTION, "Tap LB"),
    (ROSE_CANCEL_ACTION, "B, in an open menu"),
    (POINT_AIM_ACTION, "Press the right stick, not while aiming"),
    (ROE_ACTION, "Tap D-pad up, not at a door"),
    (REGROUP_ACTION, "Tap LB twice"),
];

/// What the player does on the pad for `action`. `None`: no button does it.
pub fn gesture(action: &str) -> Option<&'static str> {
    GESTURES.iter().find(|(a, _)| a.eq_ignore_ascii_case(action)).map(|(_, g)| *g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Key;
    use crate::layout::{Btn, Layout};
    use crate::mapper::{Mapper, MapperCfg, PadState};
    use crate::Out;

    /// The keys that go down while each step (buttons, seconds) is held in turn.
    fn play(m: &mut Mapper, steps: &[(u32, f32)]) -> Vec<Key> {
        const DT: f32 = 1.0 / 60.0;
        let mut keys = Vec::new();
        for &(buttons, secs) in steps {
            for _ in 0..(secs / DT).round() as usize {
                for e in m.update(&PadState { buttons, ..PadState::default() }, DT) {
                    if let Out::Key { vk, down: true, .. } = e {
                        keys.push(Key::from_vk(vk).expect("a key of the table"));
                    }
                }
            }
        }
        keys
    }

    /// What the words say, on the pad.
    fn steps(words: &str) -> Vec<(u32, f32)> {
        let (tap, hold, rest) = (0.05, 0.6, 0.6);
        let open = (Btn::LShoulder.bit(), hold);
        match words {
            "Hold LB" => vec![(Btn::LShoulder.bit(), hold), (0, rest)],
            "Hold X" => vec![(Btn::West.bit(), hold), (0, rest)],
            "Hold Y" => vec![(Btn::North.bit(), hold), (0, rest)],
            "Hold RB" => vec![(Btn::RShoulder.bit(), hold), (0, rest)],
            "Tap LB" => vec![(Btn::LShoulder.bit(), tap), (0, rest)],
            "Tap LB twice" => vec![(Btn::LShoulder.bit(), tap), (0, 0.1), (Btn::LShoulder.bit(), tap), (0, rest)],
            "B, in an open menu" => vec![open, (open.0 | Btn::East.bit(), tap), (0, rest)],
            "Press the right stick, not while aiming" => vec![(Btn::RStick.bit(), tap), (0, rest)],
            "Tap D-pad up, not at a door" => vec![(Btn::DUp.bit(), tap), (0, rest)],
            other => panic!("no gesture for {other:?}"),
        }
    }

    /// Each function is on a key of its own, so the key says which function the pad asked for.
    #[test]
    fn each_gesture_sends_the_key_of_its_function() {
        let free = [
            Key::F1, Key::F2, Key::F3, Key::F5, Key::F6, Key::F7, Key::F8, Key::GreyPlus, Key::CapsLock,
        ];
        let mut text = String::from("[Engine.Input]\n");
        for ((action, _), key) in GESTURES.iter().zip(free) {
            text += &format!("{}={action}\n", key.ini_name());
        }
        let layout = Layout::default_rs3()
            .resolve(&crate::layout::input_section(&text))
            .with_mods(&text);
        for ((action, words), key) in GESTURES.iter().zip(free) {
            let mut m = Mapper::new(MapperCfg { layout: layout.clone(), ..MapperCfg::default() });
            let keys = play(&mut m, &steps(words));
            let ours: Vec<Key> = keys.into_iter().filter(|k| free.contains(k)).collect();
            // For the close button a menu has to be open first.
            let opened: &[Key] = if *action == ROSE_CANCEL_ACTION { &free[..1] } else { &[] };
            assert_eq!(ours, [opened, &[key]].concat(), "{action}: {words}");
        }
    }

    #[test]
    fn a_function_without_a_button_has_no_words() {
        assert_eq!(gesture("smartgunrose"), Some("Hold X"));
        assert_eq!(gesture("ToggleRadioSilence"), None);
    }
}
