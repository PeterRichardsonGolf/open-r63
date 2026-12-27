//! The command cascade's pure classes, logged once at install as `[SmartTarget] cascade-test ...`
//! (the layout class and the LB row builder) and `[SmartTarget] team-test ...` (the TEAM page rows) from
//! synthetic inputs. Game-gated.
//!
//! The layout self-test uses stand-in text widths (the real font is measured in the game's canvas,
//! Tasks 12-13): at 1080 the widest label of columns 1-3 is 141/296/109 px, at 480 76/139/59 px; the
//! other sizes scale the 1080 widths by the view height.

mod common;

use std::sync::OnceLock;

fn selftest() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_cascade", &why);
            return None;
        }
        Some(common::run_full("smart-cascade-selftest", include_str!("scripts/smart_cmd_selftest.txt"), false, (640, 480), &[], None))
    })
    .as_ref()
}

/// The text after `<tag> <key>: ` in the self-test's rows. The header's middle dot reaches the log as
/// one Latin-1 byte, so it is read back as `·` whatever the decoding made of it.
fn row_of(r: &common::Run, tag: &str, key: &str) -> String {
    let want = format!("{tag} {key}: ");
    r.lines(tag)
        .into_iter()
        .find_map(|l| l.split_once(&want).map(|(_, v)| v))
        .unwrap_or_else(|| panic!("no `{want}` row:\n{}", r.lines(tag).join("\n")))
        .trim_end()
        .replace(['\u{FFFD}', '\u{B7}'], "\u{B7}")
}

fn row(r: &common::Run, key: &str) -> String {
    row_of(r, "cascade-test", key)
}

/// `k=v` fields of a row.
fn fields(s: &str) -> Vec<(&str, &str)> {
    s.split_whitespace().filter_map(|f| f.split_once('=')).collect()
}

fn int(s: &str, k: &str) -> i64 {
    fields(s)
        .into_iter()
        .find(|(a, _)| *a == k)
        .unwrap_or_else(|| panic!("no `{k}` in `{s}`"))
        .1
        .parse()
        .unwrap_or_else(|e| panic!("`{k}` in `{s}`: {e}"))
}

fn flag(s: &str, k: &str) -> bool {
    fields(s).into_iter().find(|(a, _)| *a == k).unwrap_or_else(|| panic!("no `{k}` in `{s}`")).1 == "True"
}

#[test]
fn the_geometry_matches_the_numbers_file() {
    let Some(r) = selftest() else { return };
    assert_eq!(
        row(r, "geom 1920x1080"),
        "x0=32 y0=152 rows_top=195 pitch=40 box=26 w1=224 w2=390 w3=188 rail=52 x2=260 x3=654 band_y=686 right=918 gap=4 small=False"
    );
    assert_eq!(
        row(r, "geom 640x480"),
        "x0=14 y0=68 rows_top=87 pitch=18 box=14 w1=116 w2=183 w3=97 rail=25 x2=41 x3=203 band_y=307 right=300 gap=2 small=True"
    );
}

#[test]
fn the_team_page_geometry_matches() {
    let Some(r) = selftest() else { return };
    assert_eq!(row(r, "geom team 1920x1080"), "w1=433 x2=469 w2=361");
    assert_eq!(row(r, "geom team 640x480"), "w1=267 x2=41 w2=210");
}

#[test]
fn the_ink_rule_gives_white_on_red_only() {
    let Some(r) = selftest() else { return };
    let c = row(r, "contrast");
    for (k, want) in [("ink-red", 325), ("white-red", 592), ("ink-gold", 853), ("ink-green", 872)] {
        let got = int(&c, k);
        assert!((got - want).abs() <= 1, "{k}: {got} vs {want} in `{c}`");
    }
    assert_eq!(row(r, "ink"), "red=False gold=True green=True");
}

#[test]
fn a_submenu_moves_up_only_past_row_11() {
    let Some(r) = selftest() else { return };
    assert_eq!(row(r, "substart"), "5/9=3 3/5=3 4/3=4 6/7=5 9/4=8 6/3=6");
}

#[test]
fn the_caption_moves_above_when_it_would_hit_the_band() {
    let Some(r) = selftest() else { return };
    assert_eq!(row(r, "caption 1080"), "6/3=560 5/7=361");
    assert_eq!(row(r, "caption 480"), "6/3=251");
}

/// Column 3 overlaps column 2 at 480; the longest column-2 label under it ("BREACH CHARGE & CLEAR",
/// drawn from label x 66) must end left of column 3.
#[test]
fn the_480_hot_view_keeps_column_2_text_clear() {
    let Some(r) = selftest() else { return };
    assert_eq!(row(r, "clear 480 hot"), "right=190 x3=203 ok=True");
}

/// Review Focus 3: no column passes the crosshair keep-out, and small mode (rail + short forms) turns on
/// below 600 lines or whenever three full columns do not fit.
#[test]
fn no_column_passes_the_crosshair_at_any_resolution() {
    let Some(r) = selftest() else { return };
    for (size, small) in [("1920x1080", false), ("640x480", true), ("1280x720", false), ("1024x768", true), ("800x600", true), ("1440x1080", true)] {
        let g = &row(r, &format!("geom {size}"));
        let h: i64 = size.split_once('x').unwrap().1.parse().unwrap();
        let (x0, w1, w2, w3, x2, x3, gap, right) =
            (int(g, "x0"), int(g, "w1"), int(g, "w2"), int(g, "w3"), int(g, "x2"), int(g, "x3"), int(g, "gap"), int(g, "right"));
        assert!(x2 + w2 <= right, "{size}: column 2 passes the crosshair: {g}");
        assert!(x3 + w3 <= right, "{size}: column 3 passes the crosshair: {g}");
        let want = h < 600 || x0 + w1 + 2 * gap + w2 + w3 > right;
        assert_eq!(flag(g, "small"), want, "{size}: small mode rule: {g}");
        assert_eq!(flag(g, "small"), small, "{size}: {g}");
    }
}

/// `want` is a row with `…` for "anything between": every `n=...` item named must be in the row, in order.
fn assert_row_has(r: &common::Run, key: &str, want: &str) {
    assert_has(&row(r, key), key, want);
}

/// `got` equals `want`, or, when `want` has `…`, holds each of its other parts in order.
fn assert_has(got: &str, key: &str, want: &str) {
    if !want.contains('…') {
        assert_eq!(got, want, "{key}");
        return;
    }
    let mut at = 0;
    for part in want.split('…').map(str::trim).filter(|p| !p.is_empty()) {
        match got[at..].find(part) {
            Some(p) => at += p + part.len(),
            None => panic!("{key}: `{part}` not found in order in `{got}`"),
        }
    }
}


#[test]
fn the_closed_door_rows_have_fixed_numbers_and_grey_what_the_team_cannot_do() {
    let Some(r) = selftest() else { return };
    let want = [
        ("closed-door root", "0=Exit Menu 1=Stack Up 2=Open 3=Investigate>> 4=Covert>> 5=Hot>> 6=Grenade>> 7=Search>> 8=Deploy>>!Not yet available 9=Team>>"),
        ("closed-door 3", "1=Stack & Check 2=Peek 3=Check for Traps 4=Snake Cam!Not yet available 5=Pick Lock!Not yet available"),
        ("closed-door 4", "1=Open & Clear 2=Peek & Clear 3=Ease Open"),
        (
            "closed-door 5",
            "1=Open, Grenade & Clear>> 2=Breach Charge & Clear 3=Breach Charge, Flash & Clear 4=Breach Charge, Gas & Clear 5=Breach Charge 6=Shotgun & Clear 7=Shotgun, Flash & Clear 8=Breaching Round & Clear!Not yet available 9=Ram & Clear!Not yet available",
        ),
        ("closed-door 5.1", "1=Frag 2=Gas 3=Flash 4=Smoke 5=Incendiary!No incendiary carried"),
        ("closed-door 6", "1=Open & Grenade>> 2=On My Grenade"),
        ("closed-door-nogear 5", "… 2=Breach Charge & Clear!No breach charge carried … 6=Shotgun & Clear!No shotgun carried …"),
        ("closed-door-nogear 5.1", "1=Frag!No frag carried …"),
        ("closed-door-trap 3", "… 3=Defuse Trap …"),
        ("locked-door header", "RED \u{B7} CLOSED DOOR \u{B7} LOCKED"),
        ("small closed-door 5", "1=Grenade & Clear>> … 3=Breach Charge + Flash 4=Breach Charge + Gas …"),
        ("headerpath closed-door 5", "CLOSED DOOR \u{B7} HOT"),
        ("spoken closed-door 5.1.4", "Open, Grenade & Clear: Smoke Grenade"),
        ("code closed-door 5.2", "6000"),
        ("code closed-door 2", "1000"),
        ("default closed-door", "Stack & Check"),
        ("lastnum closed-door 5", "9"),
    ];
    for (k, v) in want {
        assert_row_has(r, k, v);
    }
}

#[test]
fn the_other_contexts_follow_the_spec_and_the_owner_rulings() {
    let Some(r) = selftest() else { return };
    let want = [
        ("open-door root", "0=Exit Menu 1=Close 2=Stack Up 4=Covert>> 5=Hot>> 6=Grenade>> 7=Search>> 9=Team>>"),
        ("open-door 4", "1=Clear 2=Peek & Clear"),
        ("code open-door 4.2", "6010"),
        ("window root", "0=Exit Menu 1=Open 9=Team>>"),
        ("ladder root", "… 1=Climb 9=Team>>"),
        ("hostage root", "… 1=Come With Me 9=Team>>"),
        ("terrorist root", "0=Exit Menu 1=Tag for Snipers 9=Team>>"),
        ("terrorist-dynops root", "… 1=Tag for Snipers 2=Comply 9=Team>>"),
        ("civilian-dynops root", "0=Exit Menu 1=Restrain 2=Comply 9=Team>>"),
        // Fix pass 2, M2: Comply greys when no key is bound to Dynamic Ops' Compliance or its rule is off.
        ("terrorist-dynops-nokey root", "… 1=Tag for Snipers 2=Comply!No key bound to Compliance 9=Team>>"),
        ("terrorist-dynops-off root", "… 1=Tag for Snipers 2=Comply!Compliance rule off 9=Team>>"),
        ("civilian root", "0=Exit Menu 9=Team>>"),
        ("civilian-ordinary root", "0=Exit Menu 1=Come With Me!Civilian: won't follow 9=Team>>"),
        ("civilian-ordinary header", "RED \u{B7} CIVILIAN"),
        ("surrendered root", "… 1=Secure 9=Team>>"),
        ("bomb root", "… 1=Disarm Bomb 9=Team>>"),
        ("device root", "… 1=Keypad 9=Team>>"),
        ("dynops root", "… 1=Plant Wall Charge 9=Team>>"),
        ("floor root", "0=Exit Menu 1=Team Move To 2=Cover Here 4=Move & Grenade>> 7=Search>> 9=Team>>"),
        ("floor-nogear root", "… 4=Move & Grenade>>!No grenade carried …"),
        ("member root", "0=Exit Menu 1=Select 2=Select His Team 9=Team>>"),
        ("none root", "0=Exit Menu 7=Search>> 9=Team>>"),
    ];
    for (k, v) in want {
        assert_row_has(r, k, v);
    }
}

#[test]
fn a_vanished_path_falls_back_to_its_longest_prefix() {
    let Some(r) = selftest() else { return };
    assert_eq!(row(r, "keep closed->open 5.2"), "5");
    // An empty value: the row ends right after its colon.
    let tag = "cascade-test keep closed->open 3.1:";
    let l = r.lines(tag);
    assert!(l.iter().any(|l| l.trim_end().ends_with(tag)), "no empty `{tag}` row: {l:?}");
}

/// Each LB row of the coverage matrix is built by the row builder at its path.
#[test]
fn every_lb_fixture_row_is_built() {
    let Some(r) = selftest() else { return };
    let text = include_str!("fixtures/command_cascade_inventory.tsv");
    let mut bad = Vec::new();
    for l in text.lines().skip(1) {
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() < 5 || c[1] != "LB" {
            continue;
        }
        let root = &c[3][..1];
        let key = format!("tree {} {root}", c[2]);
        let want = format!("{}={}", c[3], c[4]);
        let tag = format!("cascade-test {key}: ");
        let tree = r.lines(&tag).first().and_then(|l| l.split_once(&tag)).map(|(_, v)| v.trim_end().to_string()).unwrap_or_default();
        if !tree.split('|').any(|e| e == want) {
            bad.push(format!("{} {key}: `{want}` not in `{tree}`", c[0]));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn team(r: &common::Run, key: &str) -> String {
    row_of(r, "team-test", key)
}

fn assert_team_has(r: &common::Run, key: &str, want: &str) {
    assert_has(&team(r, key), key, want);
}

/// The player leads Red (slot 0), every team ticked, ROE Assault / Infiltrate / Recon.
#[test]
fn the_team_page_rows_greys_targets_and_chips() {
    let Some(r) = selftest() else { return };
    let want = [
        (
            "bank root",
            "0=Exit Menu 1=Search[-> GREEN + GOLD] 2=Search Carefully[-> GREEN + GOLD] 3=Stop Search!Not searching 4=Regroup / Fall In[-> RED] 5=Hold[-> ALL] 6=ROE / Speed>> 7=Go Code>> 8=Switch to Team>> 9=Snipers>>",
        ),
        ("bank chips 7001", "RED ASLT=greyed:You lead Red GREEN INF=ticked GOLD RCN=ticked ALL=ticked"),
        ("only-player root", "… 1=Search!You lead Red … 4=Regroup / Fall In[-> RED] …"),
        ("gold-dead root", "… 1=Search[-> GREEN] …"),
        ("gold-dead chips 7005", "… GOLD RCN=greyed:Dead …"),
        ("switched root", "… 1=Search[-> RED + GOLD] …"),
        ("sel chips 7001", "RED ASLT=greyed:Selection active … SEL 3=ticked"),
        ("sel root", "… 1=Search[-> SEL 3] …"),
        ("none-ticked root", "… 1=Search!No team ticked …"),
        ("all-holding-ai root", "… 5=Resume Plan[-> GREEN + GOLD] …"),
        ("mixed-holding root", "… 5=Resume[-> ALL] …"),
        (
            "bank 6",
            "1=Assault[-> ALL] 2=Infiltrate[-> ALL] 3=Recon[-> ALL] 5=Blitz[-> ALL] 6=Normal[-> ALL] 7=Cautious[-> ALL] 9=Radio Silence!ECT not loaded",
        ),
        ("bank tags 6", "1=RED 2=GREEN 3=GOLD 6=RED,GREEN,GOLD"),
        ("lastnum bank 6", "9"),
        // Fix pass 2, M1: ECT's Radio Silence, a toggle for every team; on, it carries the three tags.
        ("ect-radio-off 6", "1=Assault[-> ALL] 2=Infiltrate[-> ALL] 3=Recon[-> ALL] 5=Blitz[-> ALL] 6=Normal[-> ALL] 7=Cautious[-> ALL] 9=Radio Silence"),
        ("ect-radio-on tags 6", "1=RED 2=GREEN 3=GOLD 6=RED,GREEN,GOLD 9=RED,GREEN,GOLD"),
        // Fix pass 2, I2: Select Ticked Teams (the TEAM page only: LB 9 orders the commanded team).
        ("bank 8", "1=Red!You lead Red 2=Green 3=Gold 5=Select Ticked Teams"),
        ("none-ticked 8", "… 5=Select Ticked Teams!No team ticked"),
        ("only-player 8", "… 5=Select Ticked Teams!You lead Red"),
        ("gold-dead-only 8", "… 5=Select Ticked Teams!Dead"),
        ("sel 8", "… 5=Select Ticked Teams!Selection active"),
        ("lb-team 8", "1=Red!You lead Red 2=Green 3=Gold"),
        ("toggle", "7,0=6 6,3=7 7,3=0 5,1=7 0,4=0"),
        ("lb-team root", "… 1=Search!You lead Red …"),
        // a searching team stays on Assault (Search's rule); the ROE page says so.
        ("searching 6", "1=Assault[-> ALL] 2=Infiltrate[-> RED] 3=Recon[-> RED] …"),
        (
            "searching chips 7011",
            "RED ASLT=ticked GREEN SRCH=greyed:Searching: Assault GOLD SRCH=greyed:Searching: Assault ALL=ticked",
        ),
        ("searching-only 6", "… 2=Infiltrate!Searching: Assault 3=Recon!Searching: Assault …"),
    ];
    for (k, v) in want {
        assert_team_has(r, k, v);
    }
    assert_eq!(team(r, "lb-then-rb root"), team(r, "bank root"), "no mode leaks from LB 9 into the TEAM page");
    let tree = row(r, "tree closed-door 9");
    assert!(tree.split('|').any(|e| e == "9.6.3=Recon"), "LB 9 is the TEAM page's column: {tree}");
}

/// Each RB row of the coverage matrix is a line of the TEAM page at its path.
#[test]
fn every_rb_fixture_row_is_built() {
    let Some(r) = selftest() else { return };
    let tree = team(r, "tree");
    let mut bad = Vec::new();
    for l in include_str!("fixtures/command_cascade_inventory.tsv").lines().skip(1) {
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() < 5 || c[1] != "RB" {
            continue;
        }
        let want = format!("{}={}", c[3], c[4]);
        if !tree.split('|').any(|e| e == want) {
            bad.push(format!("{}: `{want}`", c[0]));
        }
    }
    assert!(bad.is_empty(), "not on the TEAM page `{tree}`:\n{}", bad.join("\n"));
}
