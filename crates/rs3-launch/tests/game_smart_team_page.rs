//! The RB TEAM page and the LB cascade's door routes on both install paths: in single player the
//! go-rose key (`=`, `SmartGoRose`; the pad's RB hold and left-pad touch) opens the TEAM page, a toggle; F1-F4
//! and Left/Right + Enter tick the chips; digits fire lines for the ticked teams; F7 and `=` switch pages; the
//! stock Zulu key stays the stock Zulu with the page up. Every scene runs stock (the launcher root) and through
//! the OpenRVS install path with ECT (`RS3_OVERHAUL_DATA`). Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("Equals", "SmartGoRose"),
    ("F7", "SmartTeamRose"),
    ("F2", "CmdBreachSetup_EX"),
    ("J", "CmdKitCharge_EX"),
    ("NumPad7", "CmdTeamProbe_EX"),
    ("F11", "CmdTeamKillSoon_EX"),
    ("F12", "CmdTeamZuluArm_EX"),
    ("O", "SelectTeam2_EX"),
];

fn run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, ect: bool) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        common::fixed_fps(12);
        if !ect {
            return Some(common::run_with(name, script, false, (640, 480), BINDS));
        }
        let Some((layers, kw)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set (a data folder with an overhaul profile and ect-fix)");
            return None;
        };
        Some(common::run_mod(name, &common::shifted(script, 1500), BINDS, layers, &kw))
    })
    .as_ref()
}

fn keys(ect: bool) -> Option<&'static common::Run> {
    static STOCK: OnceLock<Option<common::Run>> = OnceLock::new();
    static ECT: OnceLock<Option<common::Run>> = OnceLock::new();
    if ect {
        run(&ECT, "team-page-keys-ect", include_str!("scripts/team_page_keys.txt"), true)
    } else {
        run(&STOCK, "team-page-keys", include_str!("scripts/team_page_keys.txt"), false)
    }
}

fn lb(ect: bool) -> Option<&'static common::Run> {
    static STOCK: OnceLock<Option<common::Run>> = OnceLock::new();
    static ECT: OnceLock<Option<common::Run>> = OnceLock::new();
    if ect {
        run(&ECT, "team-page-lb-ect", include_str!("scripts/team_page_lb.txt"), true)
    } else {
        run(&STOCK, "team-page-lb", include_str!("scripts/team_page_lb.txt"), false)
    }
}

/// The TEAM page opens when the player's own team has no other member.
#[test]
fn the_team_page_opens_for_a_team_of_one() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = run(&RUN, "team-page-one", include_str!("scripts/team_page_one.txt"), false) else { return };
    let l = lines(r);
    let probe = l.iter().rfind(|x| x.contains("[TeamTest] probe")).unwrap_or_else(|| panic!("no probe:\n{}", l.join("\n")));
    assert!(probe.contains("player=2"), "the player does not lead Gold: {probe}");
    let killed = l.iter().find(|x| x.contains("[TeamTest] kill slot=2 killed=")).unwrap_or_else(|| panic!("no kill line:\n{}", l.join("\n")));
    assert!(!killed.contains("killed=0"), "{killed}");
    assert!(!l.iter().any(|x| x.contains("refused: cannot issue team orders")), "{}", l.join("\n"));
    assert_eq!(l.iter().filter(|x| x.contains("team open")).count(), 1, "{}", l.join("\n"));
}

fn lines(r: &common::Run) -> Vec<&str> {
    r.log
        .lines()
        .filter(|l| l.contains("[Cmd]") || l.contains("[TeamTest]") || l.contains("[Search] search_start") || l.contains("[Breach] order") || l.contains("group:"))
        .collect()
}

/// `want` in order, each found after the previous one. A trailing space in `want` also matches the end of a
/// line (`ticks= ` is an empty tick list, last on its line).
fn in_order(r: &common::Run, want: &[&str]) {
    let l = lines(r);
    let mut at = 0;
    for w in want {
        match l[at..].iter().position(|x| format!("{} ", x.trim_end()).contains(w)) {
            Some(p) => at += p + 1,
            None => panic!("`{w}` not found after line {at}:\n{}", l.join("\n")),
        }
    }
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    Some(line[i..].split(' ').next().unwrap_or("").trim())
}

/// Probe `n`'s field `k` (the k-th of ten) for slots 0-2.
fn probe(r: &common::Run, n: usize, k: usize) -> [i64; 3] {
    let tag = format!("[TeamTest] probe n={n} ");
    let l = r.lines(&tag).first().map(|l| l.to_string()).unwrap_or_else(|| panic!("no `{tag}`:\n{}", lines(r).join("\n")));
    let mut out = [0; 3];
    for (ti, o) in out.iter_mut().enumerate() {
        *o = field(&l, &ti.to_string()).unwrap().split(',').nth(k).unwrap().parse().unwrap();
    }
    out
}

fn lb_5_2(ect: bool) {
    let Some(r) = lb(ect) else { return };
    in_order(r, &["list open ctx=closed-door", "list fire line=5.2 label=Breach Charge & Clear", "[Breach] order"]);
    assert!(r.lines("[Breach] order").iter().any(|l| l.contains("method=BreachClear")), "{}", lines(r).join("\n"));
}

fn lb_3_1(ect: bool) {
    let Some(r) = lb(ect) else { return };
    in_order(r, &["list open ctx=closed-door", "list sub 3 Investigate", "list fire line=3.1 label=Stack & Check", "order=Stack & Check"]);
}

#[test]
fn lb_5_2_fires_breach_charge_and_clear() {
    lb_5_2(false);
}

#[test]
fn ect_lb_5_2_fires_breach_charge_and_clear() {
    lb_5_2(true);
}

#[test]
fn lb_3_1_fires_stack_and_check() {
    lb_3_1(false);
}

#[test]
fn ect_lb_3_1_fires_stack_and_check() {
    lb_3_1(true);
}

fn gold_search(ect: bool) {
    let Some(r) = keys(ect) else { return };
    in_order(r, &["team open ticks=0,1,2 sel=0", "team tick chip=3 ticks= ", "team tick chip=2 ticks=2", "team fire code=7001 label=Search teams=2 "]);
    let start = r.lines("[Search] search_start").first().map(|l| l.to_string()).unwrap_or_default();
    assert_eq!(field(&start, "scope"), Some("3"), "{start}");
}

#[test]
fn rb_with_gold_alone_ticked_searches_only_gold() {
    gold_search(false);
}

#[test]
fn ect_rb_with_gold_alone_ticked_searches_only_gold() {
    gold_search(true);
}

fn recon(ect: bool) {
    let Some(r) = keys(ect) else { return };
    in_order(r, &["team open ticks=2 ", "list sub 6 ROE / Speed", "team fire code=7012 label=Recon teams=2 ", "list back", "list close escape"]);
    assert_eq!(probe(r, 1, 2)[2], 2, "Gold on Recon");
}

#[test]
fn rb_6_3_sets_recon_on_the_ticked_teams_only() {
    recon(false);
}

#[test]
fn ect_rb_6_3_sets_recon_on_the_ticked_teams_only() {
    recon(true);
}

#[test]
fn rb_7_4_releases_only_the_ticked_teams_waiting_on_zulu() {
    let Some(r) = keys(false) else { return };
    in_order(r, &["team zulu source=menu teams=2 "]);
    assert_eq!(probe(r, 2, 5), [1, 1, 0], "zulu_wait");
}

#[test]
fn rb_9_1_sets_hold_fire_per_team() {
    let Some(r) = keys(false) else { return };
    in_order(r, &["team fire code=7051 label=Free Fire teams=0,1,2 ", "team fire code=7050 label=Hold Fire teams=2 "]);
    assert_eq!(probe(r, 3, 4), [0, 0, 1], "snip_hold");
}

/// I7: the same keys drive the page on both install paths, with the same lines.
fn keys_scene(ect: bool) {
    let Some(r) = keys(ect) else { return };
    in_order(
        r,
        &[
            "team tick chip=3 ticks= ",
            "team tick chip=2 ticks=2",
            "team fire code=7001",
            "list back",
            "list close escape",
            "team tick chip=2 ticks= ",
            "team tick chip=1 ticks=1",
            "team tick chip=3 ticks=0,1,2",
            "team queued code=7001 teams=1,2",
        ],
    );
}

#[test]
fn keys_drive_the_team_page_on_both_install_paths() {
    keys_scene(false);
    keys_scene(true);
}

#[test]
fn the_zulu_key_with_the_page_up_is_the_stock_zulu() {
    let Some(r) = keys(false) else { return };
    let l = lines(r);
    let z = l.iter().position(|x| x.contains("team zulu source=stock") && x.contains("fired=2")).unwrap_or_else(|| panic!("{}", l.join("\n")));
    let open = l[..z].iter().rposition(|x| x.contains("team open")).unwrap();
    assert!(!l[open..z].iter().any(|x| x.contains("list close")), "the page closed before the Zulu:\n{}", l[open..=z].join("\n"));
    let close = l[z..].iter().position(|x| x.contains("list close")).unwrap();
    assert!(l[z + close].contains("list close escape"), "the Zulu closed the page: {}", l[z + close]);
    assert_eq!(probe(r, 4, 5), [0, 0, 0], "zulu_wait after the stock Zulu");
}

/// Review Focus 2: F7 with the TEAM page up switches to the cascade, `=` back; the ticks survive; never two
/// opens without a close between them.
#[test]
fn the_other_pages_key_switches_pages_and_the_ticks_survive() {
    let Some(r) = keys(false) else { return };
    in_order(r, &["team tick chip=0 ticks=1,2", "list close switch", "list open ctx=", "list close switch", "team open ticks=1,2 ", "list close key"]);
    let l = lines(r);
    let mut up = false;
    for x in &l {
        if x.contains("list open") || x.contains("team open") {
            assert!(!up, "two pages open at once:\n{}", l.join("\n"));
            up = true;
        } else if x.contains("list close") || x.contains("team fire") || x.contains("team queued") {
            up = false;
        }
    }
}

#[test]
fn a_team_switch_under_the_page_regreys_search() {
    let Some(r) = keys(false) else { return };
    in_order(r, &["team relabel", "player=1", "team fire code=7001 label=Search teams=0,2 "]);
}

#[test]
fn a_ticked_team_dying_under_the_page_regreys_and_never_receives_the_order() {
    let Some(r) = keys(false) else { return };
    in_order(r, &["[TeamTest] kill slot=2", "team relabel", "team fire code=7001 label=Search teams=1 "]);
    let l = lines(r);
    let kill = l.iter().position(|x| x.contains("[TeamTest] kill slot=2")).unwrap();
    assert!(!l[kill..].iter().any(|x| x.contains("team order team=2")), "Gold got an order after its death");
}

/// I11: while operators are selected the SEL chip wins (5 Hold holds them, not the ticked teams); unticking
/// it (Enter on the focused SEL chip) clears the selection, and the ticks apply again.
#[test]
fn the_sel_chip_shows_wins_and_clears() {
    let Some(r) = keys(false) else { return };
    let l = lines(r);
    let open = l.iter().find(|x| x.contains("team open") && !x.contains("sel=0")).unwrap_or_else(|| panic!("no SEL open:\n{}", l.join("\n")));
    assert!(field(open, "sel").is_some_and(|n| n != "0"), "{open}");
    in_order(r, &["code=7005", "group:", "team tick chip=4", "team fire code=7001 label=Search teams=1,2 "]);
    assert!(r.log.contains("cleared"), "the selection was not cleared");
}

#[test]
fn in_single_player_equals_never_opens_the_go_rose() {
    let Some(r) = keys(false) else { return };
    assert!(!r.lines("installed SmartTarget.SmartTargetGoRose").is_empty(), "the go rose is still installed (multiplayer)");
    assert!(!r.log.contains("[SmartTarget] go rose opened") && r.lines("go rose:").iter().all(|l| l.contains("single player uses the TEAM page")));
    for n in 1..=5 {
        let tag = format!("[TeamTest] probe n={n} ");
        let p = r.lines(&tag).first().map(|l| l.to_string()).unwrap();
        let mask: u32 = field(&p, "mask").unwrap().parse().unwrap();
        assert_eq!(mask & 1, 0, "the go rose's bit: {p}");
    }
    assert!(r.lines("[Cmd] team open").len() >= 5);
}

#[test]
fn the_go_rose_is_kept_for_multiplayer() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Classes");
    let go = std::fs::read_to_string(p.join("SmartTargetGoRose.uc")).expect("the go rose stays");
    let can = go.split("function bool CanOpen()").nth(1).expect("CanOpen");
    assert!(can[..can.find("\n}\n").unwrap()].contains("NM_Standalone"), "CanOpen refuses single player");
    let inst = std::fs::read_to_string(p.join("SmartTargetInstaller.uc")).unwrap();
    assert!(inst.contains("InstallOne(PC, \"SmartTarget.SmartTargetGoRose\")"), "the installer still installs it");
}

// ---------------------------------------------------------------------------------------------
// The TEAM page's look: the chip bar in the game's team colours, the neutral focus bar, the
// ROE / Speed caption above its column. 1920x1080 on the GPU.
// ---------------------------------------------------------------------------------------------

fn draw_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("team-page-draw", &why);
            return None;
        }
        Some(common::run_full("team-page-draw", include_str!("scripts/team_page_draw.txt"), true, (640, 480), BINDS, Some((1920, 1080))))
    })
    .as_ref()
}

fn px(img: &d3d8::Image, x: u32, y: u32) -> [i32; 3] {
    let i = ((y * img.w + x) * 4) as usize;
    [i32::from(img.rgba[i]), i32::from(img.rgba[i + 1]), i32::from(img.rgba[i + 2])]
}

fn shot(r: &common::Run, n: &str) -> d3d8::Image {
    r.shots.iter().find(|(s, _)| s == n).unwrap_or_else(|| panic!("no `{n}` shot")).1.clone()
}

fn near(a: [i32; 3], b: [i32; 3], d: i32) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= d)
}

/// The chips: slot 0 RED `#C41F09`, 1 GREEN `#3CC83C`, 2 GOLD `#D8A508` (R6GameColors.TeamHUDColor), each
/// ticked chip filled with it.
#[test]
fn the_chips_match_the_game_colours() {
    let Some(r) = draw_run() else { return };
    for (i, rgb) in [(0, "196,31,9"), (1, "60,200,60"), (2, "216,165,8")] {
        assert!(r.log.contains(&format!("[Cmd] team chip {i} rgb={rgb}")), "chip {i}:\n{}", r.lines("team chip").join("\n"));
    }
    let drawn = r.lines("[Cmd] team drawn ").first().map(|l| l.to_string()).expect("no team drawn");
    let chips: Vec<Vec<f32>> = drawn.split("chips=").nth(1).unwrap().split(' ').next().unwrap().split(';').map(|c| c.split(',').map(|v| v.parse().unwrap()).collect()).collect();
    // Sampled with ROE / Speed open: at the root the focused Search greys RED ("You lead Red": a greyed chip is
    // an outline, no fill), on the ROE column every chip is live.
    let img = shot(r, "team-roe");
    let (sx, sy) = (img.w as f32 / 1920.0, img.h as f32 / 1080.0);
    for (i, want) in [[196, 31, 9], [60, 200, 60], [216, 165, 8]].into_iter().enumerate() {
        let c = &chips[i];
        // The right end of the chip (past its text), mid-height.
        let p = px(&img, ((c[0] + c[2] - 4.0) * sx) as u32, ((c[1] + c[3] / 2.0) * sy) as u32);
        assert!(near(p, want, 16), "chip {i} is {p:?}, not {want:?} ({drawn})");
    }
}

/// The TEAM page's chrome is neutral: the focused line's bar is `#F2F4F2`, not a team colour.
#[test]
fn the_focus_bar_is_neutral() {
    let Some(r) = draw_run() else { return };
    let d = r.lines("[Cmd] cascade drawn ").into_iter().find(|l| l.contains("page=team")).map(|l| l.to_string()).expect("no TEAM geometry");
    let num = |k: &str| -> f32 { d.split(&format!(" {k}=")).nth(1).unwrap().split(' ').next().unwrap().parse().unwrap() };
    let img = shot(r, "team-root");
    let (sx, sy) = (img.w as f32 / 1920.0, img.h as f32 / 1080.0);
    // The focus opens on line 1 (grid row 1), right end of the root column (past the target text's right edge
    // would be the label space; the bar spans the row).
    let p = px(&img, ((num("x0") + num("w1") - 6.0) * sx) as u32, ((num("rows_top") + num("pitch") * 1.0 + 4.0) * sy) as u32);
    assert!(near(p, [0xF2, 0xF4, 0xF2], 10), "the focus bar is {p:?}");
}

/// Q2: ROE / Speed (rows 6-12 would end below the band) puts its caption above the column; the default box is
/// untouched by it.
#[test]
fn the_roe_speed_caption_sits_above_the_column() {
    let Some(r) = draw_run() else { return };
    let cap = r.lines("[Cmd] team caption=").first().map(|l| l.to_string()).expect("no caption line");
    let v: Vec<f32> = cap.split("caption=").nth(1).unwrap().split(' ').next().unwrap().split(',').map(|x| x.parse().unwrap()).collect();
    let col: Vec<f32> = cap.split("column=").nth(1).unwrap().trim().split(',').map(|x| x.parse().unwrap()).collect();
    assert!(v[1] + v[3] <= col[1], "the caption ({cap}) overlaps the column's first row");
    let band = r.lines("[Cmd] cascade band key=").first().map(|l| l.to_string()).expect("no band");
    let b: Vec<f32> = band.split("box=").nth(1).unwrap().split(' ').next().unwrap().split(',').map(|x| x.parse().unwrap()).collect();
    assert!(v[1] + v[3] <= b[1] || v[1] >= b[1] + b[3], "the caption ({cap}) overlaps the default box ({band})");
    // The default box's key box is opaque (the plate is translucent over a moving scene): the same pixel in both
    // shots shows the caption left the box where it was.
    let k: Vec<f32> = band.split("key=").nth(1).unwrap().split(' ').next().unwrap().split(',').map(|x| x.parse().unwrap()).collect();
    let (root, roe) = (shot(r, "team-root"), shot(r, "team-roe"));
    let (sx, sy) = (root.w as f32 / 1920.0, root.h as f32 / 1080.0);
    let (x, y) = (((k[0] + k[2] / 2.0) * sx) as u32, ((k[1] + k[3] / 2.0) * sy) as u32);
    assert!(near(px(&root, x, y), px(&roe, x, y), 6), "the caption changed the default box at ({x},{y})");
}

const PAD_BINDS: &[(&str, &str)] = &[("Equals", "SmartGoRose"), ("F7", "SmartTeamRose"), ("NumPad3", "SmartPadHint")];

/// Review Focus 2 and B8: the TEAM page end to end on the pad (`PlayConfig::pad_script`): RB held opens it, the
/// D-pad and X tick a chip, A fires the focused line, LT queues one on Zulu, an RB tap is the stock Zulu with the
/// page staying up, B closes, the left-pad touch opens it and its lift sends nothing more.
#[test]
fn pad_drives_the_team_page_end_to_end() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("team-page-pad", &why);
                return None;
            }
            common::fixed_fps(12);
            Some(common::run_pad("team-page-pad", include_str!("scripts/team_page_pad.txt"), PAD_BINDS, include_str!("scripts/team_page_pad.pad")))
        })
        .as_ref()
    else {
        return;
    };
    in_order(
        r,
        &[
            "team open ticks=0,1,2",
            "team tick chip=2 ticks=0,1",
            "team fire code=7001 label=Search teams=1 ",
            "team open",
            "team queued code=7004 teams=0",
            "team open",
            "team zulu source=stock",
            "list close escape",
            "team open",
            "list close escape",
        ],
    );
    let l = lines(r);
    let z = l.iter().position(|x| x.contains("team zulu source=stock")).unwrap();
    let open = l[..z].iter().rposition(|x| x.contains("team open")).unwrap();
    assert!(!l[open..z].iter().any(|x| x.contains("list close")), "the RB tap closed the page");
    let last = l.iter().rposition(|x| x.contains("team open")).unwrap();
    let close = l[last..].iter().position(|x| x.contains("list close")).unwrap();
    assert!(l[last + close].contains("escape"), "the left pad's lift closed the page: {}", l[last + close]);
}

// ---------------------------------------------------------------------------------------------
// Final review fix pass 2: Select Ticked Teams (I2), a held key's release (M3), the right
// click on a line that cannot wait for Zulu (M4), ECT Radio Silence on the page (M1), and a page under the
// planning map (I3). Banking House at the fixed 12 fps; F5 is the LB tap (`SmartCommand`); F1 keeps its stock
// `ShowCompleteHud`.
// ---------------------------------------------------------------------------------------------

const FIX_BINDS: &[(&str, &str)] = &[("Equals", "SmartGoRose"), ("F7", "SmartTeamRose"), ("F5", "SmartCommand"), ("NumPad7", "CmdTeamProbe_EX")];
const SPY_INI: &str = "[SmartTarget.SmartTargetCA]\r\nbMenuSpy=True\r\n";

fn fix_run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str, ect: bool) -> Option<&'static common::Run> {
    fix_run_with(cell, name, script, ect, FIX_BINDS)
}

fn fix_run_with(
    cell: &'static OnceLock<Option<common::Run>>,
    name: &str,
    script: &str,
    ect: bool,
    binds: &'static [(&'static str, &'static str)],
) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        common::fixed_fps(12);
        if !ect {
            return Some(common::run_full_ini(name, script, false, (640, 480), binds, None, Some(SPY_INI)));
        }
        let Some((layers, kw)) = common::overhaul_layers() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set (a data folder with an overhaul profile and ect-fix)");
            return None;
        };
        Some(common::run_mod(name, &common::shifted(script, 1500), binds, layers, &kw))
    })
    .as_ref()
}

/// The `team<Name>` tokens of a `group:` line (the team object of each operator; `team 3:` is not one).
fn group_teams(line: &str) -> Vec<&str> {
    line.split_whitespace().filter(|t| t.len() > 4 && t.starts_with("team") && !t[4..].starts_with(|c: char| c.is_ascii_digit())).collect()
}

/// I2: TEAM > 8 > 5 puts every ticked team into the selection (greyed with no team ticked); the page closes, the
/// LB tap then moves the selected team (Gold), not the player's, and the next page shows the SEL chip.
#[test]
fn rb_8_5_selects_the_ticked_teams_and_the_lb_tap_moves_them() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = fix_run(&RUN, "team-page-select", include_str!("scripts/team_page_select.txt"), false) else { return };
    in_order(
        r,
        &[
            "team open ticks=0,1,2 sel=0",
            "team tick chip=3 ticks= ",
            "list sub 8 Switch to Team",
            "list grey line=8.5 reason=No team ticked",
            "team tick chip=2 ticks=2",
            "list fire line=8.5 label=Select Ticked Teams",
            "group: selected team 3",
            "group: move",
            "team open ticks=2 sel=",
        ],
    );
    let l = lines(r);
    let open = l.iter().rfind(|x| x.contains("team open")).unwrap();
    assert!(field(open, "sel").is_some_and(|n| n != "0"), "the SEL chip is not lit: {open}");
    let sel = l.iter().find(|x| x.contains("group: selected team 3")).unwrap();
    let gold = group_teams(sel);
    assert!(!gold.is_empty() && gold.iter().all(|t| *t == gold[0]), "{sel}");
    let sends: Vec<&&str> = l.iter().filter(|x| x.contains("group: send")).collect();
    assert_eq!(sends.len(), gold.len(), "every selected operator moves:\n{}", l.join("\n"));
    for s in sends {
        assert_eq!(group_teams(s).first(), Some(&gold[0]), "an operator of another team moved: {s}");
    }
}

fn probe_field(r: &common::Run, n: usize, k: &str) -> String {
    let tag = format!("[TeamTest] probe n={n} ");
    let l = r.lines(&tag).first().map(|l| l.to_string()).unwrap_or_else(|| panic!("no `{tag}`:\n{}", lines(r).join("\n")));
    field(&l, k).unwrap_or_else(|| panic!("no {k}: {l}")).to_string()
}

/// M3: a key held when the TEAM page opens and let go under it is let go in the game. F1 (ShowCompleteHud: the
/// console shows the full HUD on its press and hides it on its release) held across the opening must not leave
/// the full HUD stuck on. Only a release whose press the page took is the page's. (A strafe bound to an arrow is
/// not the proof: the engine's key table lets an axis go even when the release event is eaten; fix pass 2 RED.)
#[test]
fn a_key_held_across_the_page_opening_is_let_go_under_it() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = fix_run(&RUN, "team-page-held", include_str!("scripts/team_page_held.txt"), false) else { return };
    in_order(r, &["[TeamTest] probe n=1 ", "[TeamTest] probe n=2 ", "team open", "list close escape", "[TeamTest] probe n=3 "]);
    assert_eq!(probe_field(r, 1, "fullhud"), "0", "the full HUD is on before F1");
    assert_eq!(probe_field(r, 2, "fullhud"), "1", "F1 held did not show the full HUD: the test proves nothing");
    assert_eq!(probe_field(r, 3, "fullhud"), "0", "F1 let go under the page left the full HUD on");
}

/// M4: a right click (or the pad's LT) on a line that cannot wait for Zulu is refused with the reason, and the
/// page stays: a go code (7.1 Alpha) and Switch to Team (8.2 Green).
#[test]
fn rmb_on_a_team_line_that_cannot_wait_is_refused_and_the_page_stays() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = fix_run(&RUN, "team-page-zulu", include_str!("scripts/team_page_zulu.txt"), false) else { return };
    in_order(
        r,
        &[
            "list sub 7 Go Code",
            "refused: cannot wait for Zulu",
            "list close escape",
            "list sub 8 Switch to Team",
            "refused: cannot wait for Zulu",
            "list close escape",
            "[TeamTest] probe n=1 player=0 ",
        ],
    );
    let l = lines(r);
    assert!(!l.iter().any(|x| x.contains("team fire code=7030") || x.contains("team fire code=7041")), "a line fired:\n{}", l.join("\n"));
}

/// M1: ECT's Radio Silence is TEAM > 6 > 9 (so the pad reaches it): greyed without ECT.
#[test]
fn rb_6_9_radio_silence_is_greyed_without_ect() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = fix_run(&RUN, "team-page-radio", include_str!("scripts/team_page_radio.txt"), false) else { return };
    in_order(r, &["list sub 6 ROE / Speed", "list grey line=6.9 reason=ECT not loaded", "list close escape"]);
    assert!(!r.log.contains("order=Radio Silence"), "{}", lines(r).join("\n"));
}

/// M1: with ECT, TEAM > 6 > 9 runs ECT's own toggle (the NumPad8 key's command) and the page stays, showing it.
#[test]
fn ect_rb_6_9_toggles_radio_silence() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = fix_run(&RUN, "team-page-radio-ect", include_str!("scripts/team_page_radio.txt"), true) else { return };
    in_order(
        r,
        &[
            "list sub 6 ROE / Speed",
            "team fire code=7029 label=Radio Silence",
            "order=Radio Silence result=on",
            "team fire code=7029 label=Radio Silence",
            "order=Radio Silence result=off",
            "list close escape",
        ],
    );
}

fn map_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    fix_run(&RUN, "team-page-map", include_str!("scripts/team_page_map.txt"), false)
}

/// I3: the planning map (G, `ToggleMap`) comes up over a page without a pause (1.60 `R6Console` state Game); the
/// page closes, and a click with the map up is not the page's.
#[test]
fn the_planning_map_closes_a_page_and_its_click_is_not_the_pages() {
    let Some(r) = map_run() else { return };
    let spy: Vec<&str> = r.lines("[MenuSpy]");
    assert!(spy.iter().any(|l| l.contains("page=1") && l.contains("map=1") && l.contains("pauser=0")) || r.log.contains("list close map"), "the map never came up over the page:\n{}", spy.join("\n"));
    in_order(r, &["team open", "list close map"]);
    let l = lines(r);
    assert!(!l.iter().any(|x| x.contains("list fire") || x.contains("team fire")), "the click fired a line:\n{}", l.join("\n"));
}

/// I3: 7 is a digit of the page, and the stock OperativeSelector key: with a page up the digit must stay the
/// page's, so the operative selector's window never comes up over it (fix pass 2 RED: `page=1 wmouse=1`).
#[test]
fn seven_on_a_page_never_opens_the_operative_selector() {
    let Some(r) = map_run() else { return };
    in_order(r, &["list sub 7 Search", "list close escape"]);
    let spy = r.lines("[MenuSpy]");
    assert!(!spy.iter().any(|l| l.contains("page=1") && l.contains("wmouse=1")), "a game window came up over the page:\n{}", spy.join("\n"));
}

const SELECTOR_BINDS: &[(&str, &str)] = &[("Equals", "SmartGoRose"), ("Insert", "OperativeSelector"), ("7", ""), ("NumPad7", "CmdTeamProbe_EX")];

/// I3: a game window menu over a page (the operative selector, held on its own key: Insert here) closes the page,
/// and a click with the window up is the window's, not the page's (no line fires).
#[test]
fn a_window_menu_over_a_page_closes_it_and_its_click_is_the_menus() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = fix_run_with(&RUN, "team-page-window", include_str!("scripts/team_page_window.txt"), false, SELECTOR_BINDS) else {
        return;
    };
    let spy = r.lines("[MenuSpy]");
    assert!(spy.iter().any(|l| l.contains("wmouse=1") && l.contains("pauser=0")), "the window never came up:\n{}", spy.join("\n"));
    in_order(r, &["team open", "list close menu"]);
    let l = lines(r);
    assert!(!l.iter().any(|x| x.contains("list fire") || x.contains("team fire")), "the click fired a line:\n{}", l.join("\n"));
}
