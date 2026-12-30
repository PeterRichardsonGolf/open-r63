//! The LB command cascade in play: headless in Banking House at 1920x1080 on
//! the GPU. The team key (F7, `SmartTeamRose`) opens the cascade for what the crosshair is on; digits go to the
//! deepest column (0 Exit Menu at the root, Back with a submenu open), Backspace goes back, Escape closes;
//! orders go out through the same functions as the 8-way wheel and the team rose. Logged as `[Cmd] list ...`
//! and `[Cmd] order ...` (docs/devenv.md). Game- and GPU-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] =
    &[("F7", "SmartTeamRose"), ("F6", "CmdFaceDoor_EX"), ("F8", "CmdFaceMember_EX"), ("NumPad1", "CmdKitStripCharges_EX")];

fn flow() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(true) {
            common::skipped("game_smart_cmd_list_flow", &why);
            return None;
        }
        Some(common::run_full("smart-cmd-list-flow", include_str!("scripts/smart_cmd_list_flow.txt"), true, (640, 480), BINDS, Some((1920, 1080))))
    })
    .as_ref()
}

fn cmd(r: &common::Run) -> Vec<&str> {
    r.log.lines().filter(|l| l.contains("[Cmd]") || l.contains("[SmartTarget] player now")).collect()
}

/// The `[Cmd]` lines from the n-th `list open` (0-based) up to the next one.
fn scene(r: &common::Run, n: usize) -> Vec<&str> {
    let lines = cmd(r);
    let opens: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| l.contains("list open")).map(|(i, _)| i).collect();
    let from = *opens.get(n).unwrap_or_else(|| panic!("no list open #{n}:\n{}", lines.join("\n")));
    let to = opens.get(n + 1).copied().unwrap_or(lines.len());
    lines[from..to].to_vec()
}

#[test]
fn f7_on_the_floor_shows_move_cover_grenade_search_team() {
    let Some(r) = flow() else { return };
    let s = scene(r, 0);
    assert!(s[0].contains("list open ctx=floor lines=0,1,2,4,7,9"), "{s:?}");
    assert!(s.iter().any(|l| l.contains("list close escape")), "{s:?}");
    // Escape went to the cascade only: the game's in-game menu stayed shut, so the next key (F6) still
    // reached the mod.
    assert!(s.iter().any(|l| l.contains("test face door=")), "the keys after Escape were lost (the in-game menu opened?): {s:?}");
}

#[test]
fn f7_at_a_closed_door_opens_the_cascade_with_the_door_rows() {
    let Some(r) = flow() else { return };
    let s = scene(r, 1);
    assert!(s[0].contains("list open ctx=closed-door lines=0,1,2,3,4,5,6,7,8,9"), "{s:?}");
}

#[test]
fn backspace_goes_back_and_escape_closes() {
    let Some(r) = flow() else { return };
    let s = scene(r, 1);
    let j = s.join("\n");
    assert!(j.contains("list sub 3 Investigate lines=1,2,3,4,5"), "{j}");
    let back = s.iter().position(|l| l.contains("list back")).unwrap_or_else(|| panic!("no back:\n{j}"));
    let close = s.iter().position(|l| l.contains("list close escape")).unwrap_or_else(|| panic!("no close:\n{j}"));
    assert!(back < close, "{j}");
    assert!(!j.contains("order="), "Escape sent an order:\n{j}");
}

#[test]
fn a_hover_and_click_fires_the_hovered_line() {
    let Some(r) = flow() else { return };
    let s = scene(r, 2).join("\n");
    assert!(s.contains("list fire line=1 label=Stack Up zulu=False"), "{s}");
    assert!(s.contains("order=Stack Up"), "{s}");
}

#[test]
fn f7_again_closes_the_list() {
    let Some(r) = flow() else { return };
    let s = scene(r, 3).join("\n");
    assert!(s.contains("list close key"), "{s}");
    // The team may still walk to the door of the scene before (`[Cmd] approach ... order=Stack_Up`).
    assert!(!s.contains("list fire") && !s.contains("[Cmd] order "), "{s}");
}

#[test]
fn zero_goes_back_then_exits() {
    let Some(r) = flow() else { return };
    let s = scene(r, 4);
    let j = s.join("\n");
    let sub = s.iter().position(|l| l.contains("list sub 3 ")).unwrap_or_else(|| panic!("{j}"));
    let back = s.iter().position(|l| l.contains("list back")).unwrap_or_else(|| panic!("0 did not go back:\n{j}"));
    let exit = s.iter().position(|l| l.contains("list close exit")).unwrap_or_else(|| panic!("0 at the root did not exit:\n{j}"));
    assert!(sub < back && back < exit, "{j}");
}

#[test]
fn a_greyed_line_shows_its_reason_and_fires_nothing() {
    let Some(r) = flow() else { return };
    let j = scene(r, 5).join("\n");
    assert!(j.contains("list grey line=5.2 reason=No breach charge carried"), "{j}");
    // As in `f7_again_closes_the_list`: the team may still walk for the order of an earlier scene.
    assert!(!j.contains("list fire") && !j.contains("[Cmd] order "), "a greyed line fired:\n{j}");
}

/// Review Focus 1: a digit's repeat before its release never fires into the submenu it opened; after the
/// release the digit works again; a release lost across a close and reopen never blocks it.
#[test]
fn a_held_digit_never_fires_into_the_submenu_it_opened() {
    let Some(r) = flow() else { return };
    let s6 = scene(r, 6).join("\n");
    assert_eq!(s6.matches("list sub 5 Hot").count(), 1, "{s6}");
    // Two real presses land in HOT (the second 5, and the 5 before Escape); a third grey line would be the
    // repeat firing into the submenu it opened.
    assert_eq!(s6.matches("list grey line=5.5 ").count(), 2, "the repeat fired into HOT, or the next press did not work:\n{s6}");
    assert!(!s6.contains("list fire"), "{s6}");
    let s7 = scene(r, 7).join("\n");
    assert!(s7.contains("list sub 5 Hot"), "a lost release blocked the digit:\n{s7}");
}

/// I8: the operative aimed at becomes the player under the cascade: it relabels to nothing.
#[test]
fn an_operative_who_becomes_the_player_relabels_to_none() {
    let Some(r) = flow() else { return };
    let s = scene(r, 8);
    let j = s.join("\n");
    assert!(s[0].contains("list open ctx=member"), "{j}");
    assert!(j.contains("list relabel ctx=none"), "{j}");
}

/// V20: a right click queues the door order on Zulu; the Zulu releases the team.
#[test]
fn rmb_queues_the_door_order_on_zulu() {
    let Some(r) = flow() else { return };
    let j = scene(r, 9).join("\n");
    assert!(j.contains("list fire line=4.1 label=Open & Clear zulu=True"), "{j}");
    assert!(j.contains("order=Open & Clear action=2") && j.contains("zulu=True"), "{j}");
    let z = j.lines().find(|l| l.contains("team zulu source=stock")).unwrap_or_else(|| panic!("no Zulu:\n{j}"));
    assert!(z.contains("released=0"), "the player's team was waiting on Zulu: {z}");
}

#[test]
fn five_one_four_fires_open_grenade_and_clear_with_smoke() {
    // A run of its own: near the terrorists of the later doors a bullet closed the list before the digits.
    if let Some(why) = common::skip_reason(true) {
        common::skipped("game_smart_cmd_list_flow", &why);
        return;
    }
    let r = common::run_full("smart-cmd-list-smoke", include_str!("scripts/smart_cmd_list_smoke.txt"), true, (640, 480), BINDS, Some((1920, 1080)));
    let s = scene(&r, 0).join("\n");
    assert!(s.contains("list sub 5 Hot"), "{s}");
    assert!(s.contains("list sub 5.1 Open, Grenade & Clear"), "{s}");
    assert!(s.contains("list fire line=5.1.4 label=Smoke zulu=False"), "{s}");
    assert!(s.contains("order=Open, Grenade & Clear: Smoke Grenade action=4 sub=12 zulu=False"), "{s}");
    // The closed-door Open, Grenade & Clear is the CQB entry (crack, peek, throw, flood), the same path
    // as the wheel's (SmartTargetCA.DoorStockOrder).
    assert!(s.contains("action=4 sub=12 zulu=False cqb=1"), "not the CQB entry: {s}");
}

fn px(img: &d3d8::Image, x: u32, y: u32) -> [i32; 3] {
    let i = ((y * img.w + x) * 4) as usize;
    [i32::from(img.rgba[i]), i32::from(img.rgba[i + 1]), i32::from(img.rgba[i + 2])]
}

// ---------------------------------------------------------------------------------------------
// The cascade's own routes: tag, select, traps, Comply, the TEAM lines and the open-door
// Peek & Clear. Banking House at the fixed 12 fps, no GPU.
// ---------------------------------------------------------------------------------------------

const ROUTE_BINDS: &[(&str, &str)] = &[
    ("F7", "SmartTeamRose"),
    ("F6", "CmdFaceDoor_EX"),
    ("F8", "CmdFaceMember_EX"),
    ("F9", "CmdFaceAiMember_EX"),
    ("F11", "CmdFaceTerrorist_EX"),
    ("F2", "CmdTrapPlace_EX"),
    ("NumPad9", "CmdOpenDoorStock_EX"),
    ("F12", "CmdComplyProbe_EX"),
    ("NumPad3", "SelectTeam1_EX"),
    ("NumPad4", "CmdTrapRemove_EX"),
    ("NumPad5", "CmdFaceDoorLeaf_EX"),
    ("NumPad6", "CmdPlayerAside_EX"),
];
const ROUTE_INI: &str = "[SmartTarget.SmartTargetCA]\r\nTrapClasses=TerrorismDoorTrap\r\nTrapClasses=DoorTripwire\r\nTrapClasses=DynamicDoorTrap\r\nTrapClasses=DynamicTripwire\r\nTrapClasses=SmartTargetTestTrap\r\nComplyHudClass=SmartTargetComplyProbe\r\nComplySettingsClass=SmartTarget.SmartTargetComplyProbe\r\n";

fn routes() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_cmd_list_flow", &why);
            return None;
        }
        common::fixed_fps(12);
        Some(common::run_full_ini("cascade-routes", include_str!("scripts/cascade_routes.txt"), false, (640, 480), ROUTE_BINDS, None, Some(ROUTE_INI)))
    })
    .as_ref()
}

fn route_scene(r: &common::Run, n: usize) -> String {
    let lines: Vec<&str> = r
        .log
        .lines()
        .filter(|l| l.contains("[Cmd]") || l.contains("[SmartTarget]") || l.contains("[Breach]") || l.contains("[ComplyTest]") || l.contains("[Search]"))
        .collect();
    let opens: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| l.contains("list open")).map(|(i, _)| i).collect();
    let from = *opens.get(n).unwrap_or_else(|| panic!("no list open #{n}:\n{}", lines.join("\n")));
    let to = opens.get(n + 1).copied().unwrap_or(lines.len());
    lines[from..to].join("\n")
}

/// The query slot route (CODE_SLOT through TeamPick) that every object context fires through.
#[test]
fn lb_1_on_the_floor_moves_the_team() {
    let Some(r) = routes() else { return };
    let s = route_scene(r, 0);
    assert!(s.contains("list open ctx=floor"), "{s}");
    assert!(s.contains("list fire line=1 label=Team Move To") && s.contains("order=Team Move To action=2"), "{s}");
}

#[test]
fn lb_9_5_holds_the_players_team() {
    let Some(r) = routes() else { return };
    let s = route_scene(r, 1);
    assert!(s.contains("list fire line=9.5 label=Hold") && s.contains("team fire code=7005") && s.contains("teams=0 "), "{s}");
}

/// Q5: LB 7 Search goes over the TEAM page's ticks (all three by default; the player's team greyed out).
#[test]
fn lb_7_1_searches_with_the_team_ticks() {
    let Some(r) = routes() else { return };
    let s = route_scene(r, 2);
    assert!(s.contains("team fire code=7001") && s.contains("teams=1,2 "), "{s}");
}

#[test]
fn lb_on_an_operative_selects_him_then_his_team() {
    let Some(r) = routes() else { return };
    let s = route_scene(r, 3);
    assert!(s.contains("list open ctx=member"), "{s}");
    assert!(s.contains("list fire line=1 label=Select") && s.contains("[SmartTarget] group:"), "{s}");
    let t = route_scene(r, 4);
    assert!(t.contains("list fire line=2 label=Select His Team") && t.contains("[SmartTarget] group: selected team"), "{t}");
}

#[test]
fn lb_3_3_checks_for_traps() {
    let Some(r) = routes() else { return };
    let s = route_scene(r, 5);
    assert!(s.contains("list fire line=3.3 label=Check for Traps"), "{s}");
    assert!(r.lines("[Cmd] trap_check ").iter().any(|l| l.contains("traps=1")), "{}", r.lines("[Cmd]").join("\n"));
}

#[test]
fn lb_on_a_terrorist_tags_him_for_the_snipers() {
    let Some(r) = routes() else { return };
    let s = route_scene(r, 6);
    assert!(s.contains("list open ctx=terrorist "), "{s}");
    assert!(s.contains("list fire line=1 label=Tag for Snipers"), "{s}");
    assert!(s.to_lowercase().contains("snipers") && s.contains("tag"), "no sniper tag line: {s}");
}

#[test]
fn lb_2_on_a_dynops_terrorist_is_comply() {
    let Some(r) = routes() else { return };
    let s = route_scene(r, 7);
    assert!(s.contains("list open ctx=terrorist") && s.contains("lines=0,1,2,9"), "Dynamic Ops on: {s}");
    assert!(s.contains("list fire line=2 label=Comply"), "{s}");
    assert_eq!(s.matches("[ComplyTest] key=V action=press menu=False").count(), 1, "{s}");
}

#[test]
fn lb_4_2_at_an_open_door_is_peek_and_clear_open() {
    let Some(r) = routes() else { return };
    let s = route_scene(r, 8);
    assert!(s.contains("list open ctx=open-door"), "{s}");
    assert!(s.contains("list fire line=4.2 label=Peek & Clear"), "{s}");
    assert!(r.lines("[Breach] order").iter().any(|l| l.contains("method=PeekClearOpen")), "{}", r.lines("[Breach]").join("\n"));
    // The order ends with the team inside. The aid that put the player on the leaf left him in the
    // doorway's mouth (depth -80 at its middle), on the stock Clear's door node: the front man never got through
    // (fix pass 2 RED: PerformAction at R6Door444, then HoldPosition, flood_no_entry). The scene steps him aside
    // after the order, as a player would; the runner's `flood` line names where he stood.
    let b = r.lines("[Breach] ");
    let from = b.iter().position(|l| l.contains("[Breach] order") && l.contains("method=PeekClearOpen")).unwrap();
    let out = b[from..].iter().find(|l| l.contains("[Breach] outcome")).unwrap_or_else(|| panic!("no outcome:\n{}", b[from..].join("\n")));
    assert!(out.contains("outcome=entered"), "{}", b[from..].join("\n"));
}

/// The routes run without the aid that steps the player aside after scene 8's order: he stays
/// in the open doorway's mouth, on the stock Clear's door node.
fn routes_in_the_doorway() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("cascade-routes-doorway", &why);
            return None;
        }
        let script: String = include_str!("scripts/cascade_routes.txt").lines().filter(|l| !l.contains("key 0x66")).collect::<Vec<_>>().join("\n");
        common::fixed_fps(12);
        Some(common::run_full_ini("cascade-routes-doorway", &script, false, (640, 480), ROUTE_BINDS, None, Some(ROUTE_INI)))
    })
    .as_ref()
}

/// The breach runner's, the cascade's and the caption lines from scene 8's Peek & Clear order on.
fn peek_clear_lines(r: &common::Run) -> Vec<&str> {
    let all: Vec<&str> = r.log.lines().filter(|l| l.contains("[Breach]") || l.contains("[Cmd]") || l.contains("[SmartTarget] hud:")).collect();
    let from = all
        .iter()
        .position(|l| l.contains("[Breach] order") && l.contains("method=PeekClearOpen"))
        .unwrap_or_else(|| panic!("no Peek & Clear order:\n{}", all.join("\n")));
    all[from..].to_vec()
}

/// Peek & Clear at an open door with the player left in the doorway. The order still fires; once its flood (the stock Clear) has nobody through, the team says "Step out
/// of the doorway" on the caption line, before the stock Clear gives up (about 10 s).
#[test]
fn peek_and_clear_with_the_player_in_the_doorway_says_step_out() {
    let Some(r) = routes_in_the_doorway() else { return };
    let s = peek_clear_lines(r);
    let at = |pat: &str| s.iter().position(|l| l.contains(pat));
    let flood = at("[Breach] flood ").unwrap_or_else(|| panic!("no flood:\n{}", s.join("\n")));
    let blocked = at("[Cmd] doorway blocked ").unwrap_or_else(|| panic!("no `doorway blocked` line:\n{}", s.join("\n")));
    let hud = at("[SmartTarget] hud: Red: Step out of the doorway").unwrap_or_else(|| panic!("no caption:\n{}", s.join("\n")));
    assert!(flood < blocked && flood < hud, "{}", s.join("\n"));
    let b = s[blocked];
    assert!(b.contains(" shown=True") && b.contains(" caption=Red:_Step_out_of_the_doorway"), "the caption is not up: {b}");
    // Only while the stock Clear still waits (it gives up about 10 s into the flood and the team holds).
    for l in s.iter().filter(|l| l.contains("[Cmd] doorway blocked ")) {
        assert!(num(l, "flood_secs") < 10.0, "a caption after the stock Clear gave up: {l}\n{}", s.join("\n"));
    }
    if let Some(out) = at("[Breach] outcome") {
        assert!(blocked < out, "{}", s.join("\n"));
    }
}

/// The same scene with the player stepped aside (the routes run): no doorway caption, and the team enters.
#[test]
fn peek_and_clear_with_the_player_aside_has_no_doorway_caption() {
    let Some(r) = routes() else { return };
    let s = peek_clear_lines(r);
    assert!(!s.iter().any(|l| l.contains("doorway blocked") || l.contains("Step out of the doorway")), "{}", s.join("\n"));
    let out = s.iter().find(|l| l.contains("[Breach] outcome")).unwrap_or_else(|| panic!("no outcome:\n{}", s.join("\n")));
    assert!(out.contains("outcome=entered"), "{out}");
}

/// Fix pass 2, M4: a right click (or the pad's LT) on an LB line that cannot wait for Zulu (LB 9 > 8 Switch to
/// Team > Green) is refused with the reason and the cascade stays; nothing switches.
#[test]
fn rmb_on_an_lb_line_that_cannot_wait_is_refused_and_the_cascade_stays() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("cascade-zulu", &why);
                return None;
            }
            common::fixed_fps(12);
            Some(common::run_with("cascade-zulu", include_str!("scripts/cascade_zulu.txt"), false, (640, 480), &[("F7", "SmartTeamRose")]))
        })
        .as_ref()
    else {
        return;
    };
    let s = cmd(r).join("\n");
    let refused = s.find("refused: cannot wait for Zulu").unwrap_or_else(|| panic!("{s}"));
    assert!(s[..refused].contains("list sub 9.8 Switch to Team"), "{s}");
    assert!(s[refused..].contains("list close escape"), "the cascade closed on the right click: {s}");
    assert!(!s.contains("list fire") && !s.contains("team fire") && !s.contains("player now"), "a line fired: {s}");
}

fn num(line: &str, key: &str) -> f32 {
    let pat = format!(" {key}=");
    let i = line.find(&pat).unwrap_or_else(|| panic!("no {key} in {line}")) + pat.len();
    line[i..].split([' ', ',']).next().unwrap().trim().parse().unwrap_or_else(|e| panic!("{key} in {line}: {e}"))
}

/// The geometry the cascade drew with: the layout class over the real font's widths.
#[test]
fn the_measured_geometry_follows_the_layout() {
    let Some(r) = flow() else { return };
    let d = scene(r, 5).into_iter().find(|l| l.contains("cascade drawn size=")).expect("the HOT view never drew").to_string();
    assert!(d.contains("size=1920x1080") && d.contains("page=lb") && d.contains("small=False"), "{d}");
    for (k, v) in [("x0", 32.0), ("rows_top", 195.0), ("pitch", 40.0), ("band_y", 686.0)] {
        assert_eq!(num(&d, k), v, "{k}: {d}");
    }
    assert_eq!(num(&d, "x2"), num(&d, "x0") + num(&d, "w1") + 4.0, "{d}");
    assert!(num(&d, "x3") + num(&d, "w3") <= num(&d, "right"), "{d}");
}

/// The cascade's look: HOT open with its line 1 focused (red focus bar), root
/// row 5 the path bar, HOT's greyed row 8 a hollow box, the default box's key box red.
#[test]
fn the_cascade_draws_columns_path_bar_and_band() {
    let Some(r) = flow() else { return };
    let s = scene(r, 5);
    let d = s.iter().find(|l| l.contains("cascade drawn size=")).expect("no geometry").to_string();
    let band = s.iter().find(|l| l.contains("cascade band key=")).expect("no band").to_string();
    let shot = |n: &str| r.shots.iter().find(|(x, _)| x == n).unwrap_or_else(|| panic!("no `{n}` shot")).1.clone();
    let (hot, closed) = (shot("cascade-hot"), shot("closed"));
    let (sx, sy) = (hot.w as f32 / 1920.0, hot.h as f32 / 1080.0);
    let at = |x: f32, y: f32| ((x * sx) as u32, (y * sy) as u32);
    let (x0, w1, x2, w2, top, pitch) = (num(&d, "x0"), num(&d, "w1"), num(&d, "x2"), num(&d, "w2"), num(&d, "rows_top"), num(&d, "pitch"));
    let (rowh, edge, padl, boxw) = (num(&band, "rowh"), num(&band, "edge"), num(&band, "padl"), num(&band, "keybox"));
    let mid = |row: f32| top + row * pitch + rowh / 2.0;
    let red = |c: [i32; 3]| c[0] > 120 && c[0] > c[1] + 50 && c[0] > c[2] + 50;
    // Column 2's focused line 1 (HOT starts on grid row 3): the red bar, right of its label.
    let (fx, fy) = at(x2 + w2 - 12.0, mid(3.0));
    assert!(red(px(&hot, fx, fy)), "the focus bar is not red: {:?} ({d})", px(&hot, fx, fy));
    // Root row 5 (HOT, the open submenu's parent): the path bar.
    let (bx, by) = at(x0 + w1 - 12.0, mid(5.0));
    let c = px(&hot, bx, by);
    assert!((c[0] - 0xB9).abs() <= 12 && (c[1] - 0xC4).abs() <= 12 && (c[2] - 0xC8).abs() <= 12, "the path bar: {c:?}");
    // HOT line 8 (Breaching Round & Clear, greyed; grid row 10): a hollow box, its inside the plate (a point
    // inside the outline, off the digit drawn at its centre).
    let by0 = top + 10.0 * pitch + (rowh - boxw) / 2.0;
    let (kx, ky) = at(x2 + edge + padl + 4.0, by0 + 4.0);
    let (qx, qy) = at(x2 + edge + padl + boxw + 4.0, mid(10.0));
    let (k, q) = (px(&hot, kx, ky), px(&hot, qx, qy));
    assert!((0..3).all(|i| (k[i] - q[i]).abs() <= 16), "the greyed box is not hollow: {k:?} vs the plate {q:?}");
    // The default box's key box (TAP [F5]): red.
    let kxy: Vec<f32> = band.split("key=").nth(1).unwrap().split(' ').next().unwrap().split(',').map(|v| v.parse().unwrap()).collect();
    let (ex, ey) = at(kxy[0] + kxy[2] / 2.0, kxy[1] + 2.0);
    assert!(red(px(&hot, ex, ey)), "the default box's key box: {:?}", px(&hot, ex, ey));
    // The plate is drawn: the root column's empty right strip differs from the closed frame.
    let (px_, py_) = at(x0 + w1 - 6.0, mid(2.0));
    let (a, b) = (px(&hot, px_, py_), px(&closed, px_, py_));
    assert!((0..3).any(|i| (a[i] - b[i]).abs() > 12), "no plate: {a:?} vs {b:?}");
}
