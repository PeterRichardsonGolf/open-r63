//! The pictures a TEST RUN shows: the card of the current test, the note box under it and the
//! summary at the end of a list. They are host panels drawn over the game's image, in the dev
//! overlay's 8x8 font, so they are never part of a screenshot or a mark.

use super::list::Corner;
use crate::Image;
use crate::devenv::overlay::draw_text;

/// One line per verdict, for the keyboard, and the key that hides the card while held.
pub const KEY_HINTS: [&str; 7] = ["NUM7 PASS", "NUM8 FAIL", "NUM9 NOTE", "NUM5 SKIP", "NUM6 AGAIN", "DEL BACK", "NUM. HIDE (HOLD)"];
/// One line per verdict, for the pad (View and Menu held).
pub const PAD_HINTS: [&str; 6] = ["VIEW+MENU: A PASS", "B FAIL", "X NOTE", "Y SKIP", "UP AGAIN", "LEFT BACK"];

/// The longest line of a card, in characters: longer titles and checks wrap.
pub const WRAP_COLS: usize = 40;
/// How much of a note the box shows, in characters (the end of it, while typing).
pub const NOTE_COLS: usize = 48;
/// How far a panel sits in from its corner's two edges, in host pixels.
pub const MARGIN: u32 = 16;

const BG: [u8; 4] = [0, 0, 0, 176];
const FG: [u8; 4] = [255, 255, 255, 255];
const DIM: [u8; 4] = [176, 176, 176, 255];
const DARK: [u8; 4] = [0, 0, 0, 255];
const WARN: [u8; 4] = [255, 112, 80, 255];
/// The bar down the left edge that marks a test panel as not being game HUD.
pub const ACCENT: [u8; 4] = [0, 200, 220, 255];

#[derive(Debug, Clone, PartialEq)]
pub struct CardText {
    /// `TEST 3 / 12`.
    pub head: String,
    pub feature: String,
    pub title: String,
    pub check: Vec<String>,
    pub hints: Vec<String>,
    pub state: CardState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CardState {
    /// The scene steps are still running.
    SettingUp,
    Ready,
    /// The test cannot run; the reason is shown.
    ListError(String),
}

/// `text` in lines of at most `cols` characters, broken at spaces where it can be.
pub(crate) fn wrap(text: &str, cols: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        loop {
            let used = line.chars().count();
            let gap = usize::from(used > 0);
            if used + gap + word.len() <= cols {
                if gap == 1 {
                    line.push(' ');
                }
                line.extend(word.iter());
                break;
            }
            if used > 0 {
                out.push(std::mem::take(&mut line));
                continue;
            }
            // A word longer than a line (a path): cut it.
            out.push(word.drain(..cols).collect());
        }
    }
    if !line.is_empty() || out.is_empty() {
        out.push(line);
    }
    out
}

fn rows(t: &CardText) -> Vec<(String, [u8; 4])> {
    let mut r = vec![(t.head.clone(), ACCENT), (t.feature.clone(), DIM)];
    r.extend(wrap(&t.title, WRAP_COLS).into_iter().map(|l| (l, FG)));
    r.push((String::new(), FG));
    match &t.state {
        CardState::SettingUp => r.push(("SETTING UP".to_string(), ACCENT)),
        CardState::ListError(why) => {
            r.push(("LIST ERROR".to_string(), WARN));
            r.extend(wrap(why, WRAP_COLS).into_iter().map(|l| (l, FG)));
        }
        CardState::Ready => {
            for c in &t.check {
                for (i, l) in wrap(c, WRAP_COLS - 2).into_iter().enumerate() {
                    r.push((format!("{}{l}", if i == 0 { "- " } else { "  " }), FG));
                }
            }
            if !t.hints.is_empty() {
                r.push((String::new(), FG));
                // Three hints to a row keeps the card short.
                r.extend(t.hints.chunks(3).map(|c| (c.join("  "), DIM)));
            }
        }
    }
    r
}

/// The text of the card, line by line, as [`card`] draws it.
pub fn card_lines(t: &CardText) -> Vec<String> {
    rows(t).into_iter().map(|(l, _)| l).collect()
}

fn panel(rows: &[(String, [u8; 4])], scale: u32) -> Image {
    let scale = scale.max(1);
    let cell = 8 * scale;
    let cols = rows.iter().map(|(l, _)| l.chars().count()).max().unwrap_or(0) as u32;
    let (w, h) = ((cols + 2) * cell, (rows.len() as u32 + 2) * cell);
    let mut rgba: Vec<u8> = BG.iter().copied().cycle().take((w * h * 4) as usize).collect();
    fill(&mut rgba, w, 0, 0, 4 * scale, h, ACCENT);
    for (row, (line, colour)) in rows.iter().enumerate() {
        draw_text(&mut rgba, w, cell, (row as u32 + 1) * cell, line, scale, *colour);
    }
    Image { w, h, rgba }
}

fn fill(rgba: &mut [u8], w: u32, x: u32, y: u32, rw: u32, rh: u32, colour: [u8; 4]) {
    for py in y..y + rh {
        for px in x..(x + rw).min(w) {
            let i = ((py * w + px) * 4) as usize;
            if i + 4 <= rgba.len() {
                rgba[i..i + 4].copy_from_slice(&colour);
            }
        }
    }
}

/// The card: two glyph cells wider than its longest line and two taller than its line count.
pub fn card(t: &CardText, scale: u32) -> Image {
    panel(&rows(t), scale)
}

/// The column where tag `i` starts in the tag row, and its length (tags are two spaces apart).
pub fn tag_span(tags: &[&str], i: usize) -> (usize, usize) {
    let start: usize = tags[..i].iter().map(|t| t.chars().count() + 2).sum();
    (start, tags[i].chars().count())
}

/// The note box's text lines, as [`note_box`] draws them: the note with a cursor mark, the tag row
/// when there is one, and the keys. `fail`: the box is a FAIL's (on record already), so Escape
/// keeps the fail without a note; in a NOTE's box Escape cancels the note.
pub fn note_lines(text: &str, tags: Option<(&[&str], usize)>, fail: bool) -> Vec<String> {
    let chars: Vec<char> = text.chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
    let shown: String = if chars.len() > NOTE_COLS {
        format!("..{}", chars[chars.len() - (NOTE_COLS - 2)..].iter().collect::<String>())
    } else {
        chars.into_iter().collect()
    };
    let mut l = vec![format!("NOTE: {shown}_")];
    match tags {
        Some((tags, _)) => {
            l.push(tags.join("  "));
            l.push("LEFT/RIGHT CHOOSE  A SAVE".to_string());
        }
        None if fail => l.push("ENTER SAVE NOTE  ESC NO NOTE, FAIL KEPT".to_string()),
        None => l.push("ENTER SAVE  ESC CANCEL".to_string()),
    }
    l
}

/// The note box: one line of text with a cursor mark after it. With `tags` (the pad's one-press
/// notes and the selected one), a row of them with the selected tag drawn inverted.
pub fn note_box(text: &str, tags: Option<(&[&str], usize)>, fail: bool, scale: u32) -> Image {
    let scale = scale.max(1);
    let cell = 8 * scale;
    let lines = note_lines(text, tags, fail);
    let last = lines.len() - 1;
    let rows: Vec<(String, [u8; 4])> = lines.into_iter().enumerate().map(|(i, l)| (l, if i == last { DIM } else { FG })).collect();
    let mut img = panel(&rows, scale);
    if let Some((tags, sel)) = tags
        && sel < tags.len()
    {
        let (start, len) = tag_span(tags, sel);
        let (x, y) = ((start as u32 + 1) * cell, 2 * cell);
        fill(&mut img.rgba, img.w, x, y, len as u32 * cell, cell, FG);
        draw_text(&mut img.rgba, img.w, x, y, tags[sel], scale, DARK);
    }
    img
}

/// The summary's text lines, as [`summary`] draws them.
pub fn summary_lines(pass: u32, fail: u32, skip: u32, note: u32, results: &str) -> Vec<String> {
    let mut l = vec![
        "TEST RUN: LIST DONE".to_string(),
        String::new(),
        format!("PASS {pass}"),
        format!("FAIL {fail}"),
        format!("SKIP {skip}"),
        format!("NOTE {note}"),
        String::new(),
        "RESULTS:".to_string(),
    ];
    l.extend(wrap(results, WRAP_COLS));
    l.push(String::new());
    l.push("ANY KEY GOES ON".to_string());
    l
}

/// The end of a list: the counts and where the results file is.
pub fn summary(pass: u32, fail: u32, skip: u32, note: u32, results: &str, scale: u32) -> Image {
    let lines = summary_lines(pass, fail, skip, note, results);
    let rows: Vec<(String, [u8; 4])> =
        lines.into_iter().enumerate().map(|(i, l)| (l, if i == 0 { ACCENT } else { FG })).collect();
    panel(&rows, scale)
}

/// The panel scale for a host window: 2 on tall windows, else 1 (as the dev overlay).
pub fn scale_for(host: (u32, u32)) -> u32 {
    if host.1 >= 900 { 2 } else { 1 }
}

/// Where a panel of `size` goes in a `host` window: [`MARGIN`] pixels in from the corner's two
/// edges, and never off the window's top or left.
pub fn place(corner: Corner, host: (u32, u32), size: (u32, u32)) -> (u32, u32) {
    let far = |host: u32, size: u32| host.saturating_sub(size + MARGIN);
    let near = |host: u32, size: u32| MARGIN.min(host.saturating_sub(size));
    match corner {
        Corner::TopRight => (far(host.0, size.0), near(host.1, size.1)),
        Corner::TopLeft => (near(host.0, size.0), near(host.1, size.1)),
        Corner::BottomLeft => (near(host.0, size.0), far(host.1, size.1)),
        Corner::BottomRight => (far(host.0, size.0), far(host.1, size.1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(state: CardState) -> CardText {
        CardText {
            head: "TEST 3 / 12".into(),
            feature: "Falling door".into(),
            title: "Front door falls away from you".into(),
            check: vec!["The door lands flat inside the bank".into(), "Nothing clips through the floor".into()],
            hints: KEY_HINTS.iter().map(|s| s.to_string()).collect(),
            state,
        }
    }

    fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.w + x) * 4) as usize;
        img.rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn the_card_is_two_cells_wider_and_taller_than_its_text() {
        for state in [CardState::Ready, CardState::SettingUp, CardState::ListError("no such map".into())] {
            let t = text(state);
            let lines = card_lines(&t);
            let cols = lines.iter().map(|l| l.chars().count()).max().unwrap() as u32;
            for scale in [1, 2] {
                let img = card(&t, scale);
                assert_eq!((img.w, img.h), ((cols + 2) * 8 * scale, (lines.len() as u32 + 2) * 8 * scale));
                assert_eq!(img.rgba.len() as u32, img.w * img.h * 4);
                assert_eq!(px(&img, 0, img.h / 2), ACCENT, "the bar that marks a test panel");
                assert_eq!(px(&img, img.w - 1, img.h - 1), BG);
            }
        }
    }

    #[test]
    fn a_ready_card_shows_the_test_and_the_keys() {
        let lines = card_lines(&text(CardState::Ready));
        for want in ["TEST 3 / 12", "Falling door", "Front door falls away from you", "- The door lands flat inside the bank", "- Nothing clips through the floor"] {
            assert!(lines.iter().any(|l| l == want), "{want}: {lines:?}");
        }
        assert!(lines.contains(&"NUM7 PASS  NUM8 FAIL  NUM9 NOTE".to_string()), "{lines:?}");
        assert!(lines.contains(&"NUM5 SKIP  NUM6 AGAIN  DEL BACK".to_string()), "{lines:?}");
        assert!(lines.contains(&"NUM. HIDE (HOLD)".to_string()), "the hide key is on the card: {lines:?}");
        let mut pad = text(CardState::Ready);
        pad.hints = PAD_HINTS.iter().map(|s| s.to_string()).collect();
        assert!(card_lines(&pad).contains(&"VIEW+MENU: A PASS  B FAIL  X NOTE".to_string()));
    }

    #[test]
    fn setting_up_shows_no_checks_and_no_keys() {
        let lines = card_lines(&text(CardState::SettingUp));
        assert!(lines.contains(&"SETTING UP".to_string()));
        assert!(lines.contains(&"Front door falls away from you".to_string()));
        assert!(!lines.iter().any(|l| l.contains("PASS") || l.contains("lands flat")), "{lines:?}");
    }

    #[test]
    fn a_list_error_shows_its_reason() {
        let lines = card_lines(&text(CardState::ListError("no such map: Bnak".into())));
        assert!(lines.contains(&"LIST ERROR".to_string()) && lines.contains(&"no such map: Bnak".to_string()), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("PASS")));
    }

    #[test]
    fn long_text_wraps_and_odd_text_draws() {
        let mut t = text(CardState::Ready);
        t.title = "A title that is far too long to fit on one line of the card in any window".into();
        t.check = vec!["x".repeat(60), "porte à côté 扉".into()];
        let lines = card_lines(&t);
        assert!(lines.iter().all(|l| l.chars().count() <= WRAP_COLS), "{lines:?}");
        assert_eq!(lines.iter().filter(|l| l.contains('x')).map(|l| l.matches('x').count()).sum::<usize>(), 60, "nothing is cut off");
        let img = card(&t, 2);
        assert!(img.w <= (WRAP_COLS as u32 + 2) * 16);
        assert_eq!(wrap("", 10), vec![String::new()]);
        assert_eq!(wrap("ab cd ef", 5), vec!["ab cd".to_string(), "ef".to_string()]);
    }

    #[test]
    fn place_keeps_a_panel_inside_the_window() {
        assert_eq!(place(Corner::TopRight, (1920, 1080), (608, 320)), (1920 - 608 - 16, 16));
        assert_eq!(place(Corner::TopLeft, (1920, 1080), (608, 320)), (16, 16));
        assert_eq!(place(Corner::BottomLeft, (1920, 1080), (608, 320)), (16, 1080 - 320 - 16));
        assert_eq!(place(Corner::BottomRight, (1920, 1080), (608, 320)), (1920 - 608 - 16, 1080 - 320 - 16));
        for host in [(640u32, 480u32), (1920, 1080)] {
            for corner in [Corner::TopRight, Corner::TopLeft, Corner::BottomLeft, Corner::BottomRight] {
                for size in [(304u32, 160u32), (608, 320), (host.0 - 8, host.1 - 8), (host.0, host.1)] {
                    let (x, y) = place(corner, host, size);
                    assert!(x + size.0 <= host.0 && y + size.1 <= host.1, "{corner:?} {host:?} {size:?} -> {x},{y}");
                }
            }
        }
        // A panel larger than the window starts at its top-left, where the text begins.
        assert_eq!(place(Corner::BottomRight, (640, 480), (700, 500)), (0, 0));
    }

    #[test]
    fn the_note_box_shows_a_cursor_after_the_text() {
        assert_eq!(note_lines("door clips", None, false)[0], "NOTE: door clips_");
        assert_eq!(note_lines("", None, true)[0], "NOTE: _");
        assert_eq!(note_lines("a\nb", None, false)[0], "NOTE: a b_");
        let long = "y".repeat(100);
        let first = &note_lines(&long, None, false)[0];
        assert!(first.starts_with("NOTE: ..y") && first.ends_with("y_") && first.chars().count() == 6 + NOTE_COLS + 1, "{first}");
        let (a, b) = (note_box("door", None, false, 1), note_box("the left leaf clips through the floor", None, false, 1));
        assert!(b.w > a.w, "the box grows with the text");
        assert_eq!(a.h, 4 * 8);
    }

    /// The keys line says what Escape does: a FAIL is on record already, so Escape keeps it
    /// without a note; a NOTE's Escape cancels the note.
    #[test]
    fn the_note_box_says_what_escape_does() {
        assert_eq!(note_lines("x", None, true).last().map(String::as_str), Some("ENTER SAVE NOTE  ESC NO NOTE, FAIL KEPT"));
        assert_eq!(note_lines("x", None, false).last().map(String::as_str), Some("ENTER SAVE  ESC CANCEL"));
        assert!(note_lines("x", None, true).iter().all(|l| l.chars().count() <= WRAP_COLS));
    }

    #[test]
    fn the_selected_tag_is_drawn_inverted() {
        let tags = ["LOOKS WRONG", "WRONG NUMBER", "CRASH / FREEZE", "SOUND", "NO NOTE"];
        assert_eq!(tag_span(&tags, 0), (0, 11));
        assert_eq!(tag_span(&tags, 1), (13, 12));
        let img = note_box("", Some((&tags, 1)), true, 1);
        assert_eq!(img.h, 5 * 8);
        // The last pixel row of a glyph cell is empty in this font: it shows the cell's background.
        let cell_bg = |i: usize| {
            let (start, _) = tag_span(&tags, i);
            px(&img, (start as u32 + 1) * 8 + 7, 2 * 8 + 7)
        };
        assert_eq!(cell_bg(1), FG, "the selected tag");
        assert_eq!(cell_bg(0), BG);
        assert_eq!(cell_bg(2), BG);
        assert_ne!(note_box("", Some((&tags, 3)), true, 1).rgba, img.rgba);
    }

    #[test]
    fn the_summary_shows_the_counts_and_the_results_file() {
        let path = "/a/long/player/folder/test-runs/results/door-fall.jsonl";
        let lines = summary_lines(7, 2, 1, 3, path);
        for want in ["PASS 7", "FAIL 2", "SKIP 1", "NOTE 3"] {
            assert!(lines.contains(&want.to_string()), "{lines:?}");
        }
        assert_eq!(lines.iter().filter(|l| l.starts_with('/') || l.ends_with(".jsonl")).cloned().collect::<String>(), path);
        let img = summary(7, 2, 1, 3, path, 2);
        assert_eq!(img.h, (lines.len() as u32 + 2) * 16);
        assert_eq!((scale_for((640, 480)), scale_for((1920, 1080))), (1, 2));
    }
}
