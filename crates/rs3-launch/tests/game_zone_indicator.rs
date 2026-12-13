//! The door zone indicator: a tile right of the stock action icon while the player aims a shotgun at a zone of
//! a door in reach. GPU runs of `scripts/indicator_main.txt` at 640x480 and 1920x1080 (the player's M1 from the
//! plan); every shot `<name>` has a `<name>_base` two frames on with the indicator hidden by a test aid, so the
//! pixels the indicator owns are the difference. Game-gated: needs `RS3_SMART_TARGET_LAYER` and a GPU.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[
    ("F2", "CmdZoneDoor_EX"),
    ("F4", "CmdZoneNext_EX"),
    ("F5", "CmdZoneFace_EX"),
    ("F6", "CmdZoneFaceBack_EX"),
    ("F9", "CmdZoneAim_EX"),
    ("Y", "CmdZoneSafe_EX"),
    ("NumPad6", "Hold_EX"),
    ("NumPad5", "PrimaryFire"),
    ("Delete", "CmdZoneFaceToward_EX"),
    ("Home", "CmdZoneFaceFar_EX"),
    ("PageUp", "CmdZoneHudOff_EX"),
    ("PageDown", "CmdZoneHudHide_EX"),
    ("NumPad0", "CmdZonePistol_EX"),
    ("NumPad1", "CmdZonePrimary_EX"),
    ("NumPad2", "CmdZoneFaceWall_EX"),
    ("NumPad3", "CmdZonePartner_EX"),
    ("NumPad4", "CmdZoneFaceNear_EX"),
];

/// The script's shots in order; each is followed by one "hidden" press (`[ZoneTest] hud_hide True`).
const SHOTS: &[&str] =
    &["latch_front", "latch_back", "top_front", "top_back", "bottom_front", "bottom_back", "near", "gone", "far", "option", "pistol", "wall", "pair_a", "pair_b"];
const PRESENT: &[&str] = &["latch_front", "latch_back", "top_front", "top_back", "bottom_front", "bottom_back", "near", "gone", "pair_a", "pair_b"];
const ABSENT: &[&str] = &["far", "option", "pistol", "wall"];

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

fn dump(r: &common::Run) -> String {
    let mut v: Vec<&str> = r.log.lines().filter(|l| l.contains("[Zone] aim") || l.contains("[ZoneTest]") || l.contains("[Zone] hud")).collect();
    v.truncate(400);
    v.join("\n")
}

fn run_at(cell: &'static OnceLock<Option<common::Run>>, size: (u32, u32)) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        let name = format!("zone-indicator-{}", size.1);
        if let Some(why) = common::skip_reason(true) {
            common::skipped(&name, &why);
            return None;
        }
        common::fixed_fps(12);
        let plan = common::plan_with(&name, common::player_m1);
        let script = include_str!("scripts/indicator_main.txt").replace("{PLAN}", &plan.display().to_string());
        Some(common::run_full(&name, &script, true, size, BINDS, Some(size)))
    })
    .as_ref()
}

fn r480() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_at(&RUN, (640, 480))
}

fn r1080() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run_at(&RUN, (1920, 1080))
}

/// The indicator's state when shot `name` was taken: the last `[Zone] aim ...` / `[Zone] aim_off` line before the
/// hide press that follows that shot ("" when none yet).
fn state<'a>(r: &'a common::Run, name: &str) -> &'a str {
    let k = SHOTS.iter().position(|s| *s == name).expect("a shot name");
    let mut hides = 0;
    let mut last = "";
    for l in r.log.lines() {
        if l.contains("[ZoneTest] hud_hide True") {
            if hides == k {
                return last;
            }
            hides += 1;
        } else if l.contains("[Zone] aim ") || l.contains("[Zone] aim_off") {
            last = l;
        }
    }
    panic!("no hide press after shot {name}:\n{}", dump(r));
}

fn shot<'a>(r: &'a common::Run, name: &str) -> &'a d3d8::Image {
    &r.shots.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no shot {name}")).1
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

/// The tile's rect in virtual units (the stock icon's 640x480 canvas), from an aim line.
fn vrect_of(line: &str) -> [f64; 4] {
    let v: Vec<f64> = field(line, "rect").unwrap_or_else(|| panic!("no rect: {line}")).split(',').map(|n| n.parse().unwrap()).collect();
    [v[0], v[1], v[2], v[3]]
}

/// The virtual canvas is stretched to the whole window: (shot width / virtual width, shot height / virtual height).
fn scale(r: &common::Run, img: &d3d8::Image) -> (f64, f64) {
    let (_, _, vw, vh) = canvas(r);
    (img.w as f64 / vw, img.h as f64 / vh)
}

/// A virtual rect in the shot's pixels.
fn to_px(r: &common::Run, img: &d3d8::Image, v: [f64; 4]) -> Rect {
    let (sx, sy) = scale(r, img);
    Rect { x: (v[0] * sx).round() as i64, y: (v[1] * sy).round() as i64, w: (v[2] * sx).round() as i64, h: (v[3] * sy).round() as i64 }
}

/// The tile's rect in the shot's pixels.
fn rect_of(r: &common::Run, img: &d3d8::Image, line: &str) -> Rect {
    to_px(r, img, vrect_of(line))
}

fn px(img: &d3d8::Image, x: i64, y: i64) -> [i64; 3] {
    let i = ((y.clamp(0, img.h as i64 - 1) * img.w as i64 + x.clamp(0, img.w as i64 - 1)) * 4) as usize;
    [img.rgba[i] as i64, img.rgba[i + 1] as i64, img.rgba[i + 2] as i64]
}

fn lum(p: [i64; 3]) -> i64 {
    (p[0] * 3 + p[1] * 6 + p[2]) / 10
}

/// Median absolute luminance difference of two shots over `r` (the weapon model sways behind the HUD, so a mean
/// would see it), the bounding box of the pixels that differ by more than `edge`, and their count.
fn diff(a: &d3d8::Image, b: &d3d8::Image, r: Rect, edge: i64) -> (f64, Option<Rect>, usize) {
    let mut all = Vec::new();
    let mut big = 0usize;
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for y in r.y..r.y + r.h {
        for x in r.x..r.x + r.w {
            let d = (lum(px(a, x, y)) - lum(px(b, x, y))).abs();
            all.push(d);
            if d > edge {
                big += 1;
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    let bbox = (big > 0).then(|| Rect { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 });
    all.sort_unstable();
    (all.get(all.len() / 2).copied().unwrap_or(0) as f64, bbox, big)
}

/// (real w, real h, virtual w, virtual h) from `[Zone] hud canvas`.
fn canvas(r: &common::Run) -> (f64, f64, f64, f64) {
    let l = r.lines("[Zone] hud canvas ").last().copied().unwrap_or_else(|| panic!("no canvas line:\n{}", dump(r)));
    let wh = |k: &str| -> (f64, f64) {
        let (w, h) = field(l, k).unwrap().split_once('x').unwrap();
        (w.parse().unwrap(), h.parse().unwrap())
    };
    let (rw, rh) = wh("real");
    let (vw, vh) = wh("virtual");
    (rw, rh, vw, vh)
}

/// The centre of a cell of the tile in the shot's pixels: zone 1 latch, 2 top hinge, 4 bottom hinge.
fn cell_centre(r: &common::Run, img: &d3d8::Image, line: &str, zone: u32) -> (i64, i64) {
    let (sx, sy) = scale(r, img);
    let v = vrect_of(line);
    let right = field(line, "hinge") == Some("right");
    let (hx, lx) = if right { (19.0, 6.0) } else { (7.0, 20.0) };
    let (cx, cy) = match zone {
        1 => (lx, 12.0),
        2 => (hx, 2.0),
        _ => (hx, 22.0),
    };
    (((v[0] + cx + 3.5) * sx) as i64, ((v[1] + cy + 4.0) * sy) as i64)
}

fn shows_each_zone(r: &common::Run) {
    let mut doors = Vec::new();
    for (name, zone) in [("latch_front", "latch"), ("latch_back", "latch"), ("top_front", "hinge_top"), ("top_back", "hinge_top"), ("bottom_front", "hinge_bottom"), ("bottom_back", "hinge_bottom")] {
        let s = state(r, name);
        assert!(s.contains("[Zone] aim door="), "{name}: no indicator: `{s}`\n{}", dump(r));
        assert_eq!(field(s, "zone"), Some(zone), "{name}: `{s}`");
        doors.push(field(s, "door").unwrap().to_string());
        let img = shot(r, name);
        let base = shot(r, &format!("{name}_base"));
        let rect = rect_of(r, img, s);
        let v = vrect_of(s);
        let (sx, sy) = scale(r, img);
        let right = field(s, "hinge") == Some("right");
        let (hx, lx) = if right { (19.0, 6.0) } else { (7.0, 20.0) };
        let at = |dx: f64, dy: f64| (((v[0] + dx) * sx) as i64, ((v[1] + dy) * sy) as i64);
        // Each cell is lit against the plate beside it (the hinge column's middle, the latch column's top are plate):
        // the virtual canvas maps onto the window as the scale says.
        let plate = [at(hx + 3.5, 16.0), at(lx + 3.5, 6.0)];
        for (zn, (cx, cy)) in [(2, (hx, 2.0)), (4, (hx, 22.0)), (1, (lx, 12.0))] {
            let (x, y) = at(cx + 3.5, cy + 4.0);
            let (c, b0) = (lum(px(img, x, y)), lum(px(base, x, y)));
            for (gx, gy) in plate {
                assert!(c - lum(px(img, gx, gy)) > 30, "{name}: cell {zn} at {x},{y} ({c}) not lit against the plate at {gx},{gy}");
            }
            // HUDGrey (white at alpha 100) over a lit wall can sit within a few levels of the frame under it (the
            // stock grey's contrast ceiling), so only a HUDWhite cell must stand out from the frame without the tile.
            if field(s, "role") == Some("white") {
                assert!(c - b0 > 20, "{name}: cell {zn} at {x},{y} ({c}) not lit against the frame without the tile ({b0})");
            }
        }
        // The lit ink stays inside the logged rect: in a ring 6 virtual units wide around it (one unit of slack),
        // hardly a pixel is lit (the weapon model's sway lights a few edges; a misplaced tile would light many).
        let (mx, my) = (sx.ceil() as i64, sy.ceil() as i64);
        let inner = Rect { x: rect.x - mx, y: rect.y - my, w: rect.w + 2 * mx, h: rect.h + 2 * my };
        let outer = Rect { x: rect.x - 7 * mx, y: rect.y - 7 * my, w: rect.w + 14 * mx, h: rect.h + 14 * my };
        let (mut ring, mut lit) = (0usize, 0usize);
        for y in outer.y..outer.y + outer.h {
            for x in outer.x..outer.x + outer.w {
                if x >= inner.x && x < inner.x + inner.w && y >= inner.y && y < inner.y + inner.h {
                    continue;
                }
                ring += 1;
                if lum(px(img, x, y)) - lum(px(base, x, y)) > 40 {
                    lit += 1;
                }
            }
        }
        eprintln!("{name}: tile {rect:?} (scale {sx:.3} x {sy:.3}): {lit} of {ring} px lit around it");
        assert!(lit * 20 <= ring, "{name}: {lit} of {ring} px lit around the tile {rect:?}");
    }
    doors.dedup();
    assert_eq!(doors.len(), 1, "one door: {doors:?}");
    let sides: Vec<&str> = ["latch_front", "latch_back"].iter().map(|n| field(state(r, n), "hinge").unwrap()).collect();
    assert_ne!(sides[0], sides[1], "the hinge column flips with the face: {sides:?}");
}

fn shows_gone(r: &common::Run) {
    let s = state(r, "gone");
    assert!(s.contains("[Zone] aim door=") && field(s, "zone") == Some("latch"), "the gone latch aimed at: `{s}`\n{}", dump(r));
    assert_eq!(field(s, "gone"), Some("1"), "`{s}`");
    // The latch cell is hollow: its centre is darker than the intact top hinge cell's.
    let img = shot(r, "gone");
    let (lx, ly) = cell_centre(r, img, s, 1);
    let (hx, hy) = cell_centre(r, img, s, 2);
    assert!(lum(px(img, hx, hy)) - lum(px(img, lx, ly)) > 40, "the gone latch drawn filled: latch {:?} hinge {:?}", px(img, lx, ly), px(img, hx, hy));
}

fn role_colour(r: &common::Run) {
    let mut roles = Vec::new();
    for name in PRESENT {
        let s = state(r, name);
        assert!(s.contains("[Zone] aim door="), "{name}: no indicator: `{s}`");
        let (role, stock) = (field(s, "role").unwrap(), field(s, "stock").unwrap());
        assert_eq!(role == "grey", stock == "team", "{name}: the stock icon's role is {stock}, the indicator's {role}");
        let zone = if field(s, "gone").unwrap().parse::<u32>().unwrap() & 2 == 0 { 2 } else { 4 };
        let img = shot(r, name);
        let (x, y) = cell_centre(r, img, s, zone);
        let p = px(img, x, y);
        let spread = p.iter().max().unwrap() - p.iter().min().unwrap();
        if role == "white" {
            assert!(p.iter().all(|c| *c >= 220), "{name}: a HUDWhite cell is {p:?}");
        } else {
            assert!(spread <= 16 && (70..=170).contains(&lum(p)), "{name}: a HUDGrey cell is {p:?}");
        }
        roles.push(format!("{name}={role}/{stock}"));
    }
    eprintln!("roles: {}", roles.join(" "));
}

fn clear_of_the_stock_icon(r: &common::Run) {
    let (_, _, vw, vh) = canvas(r);
    for name in PRESENT {
        let s = state(r, name);
        let img = shot(r, name);
        // The stock icon: SetPos(HalfClipX - 16, ClipY - 74), 32 x 32, on the same virtual canvas.
        let icon = to_px(r, img, [vw / 2.0 - 16.0, vh - 74.0, 32.0, 32.0]);
        let t = rect_of(r, img, s);
        assert!(t.x >= icon.x + icon.w || t.x + t.w <= icon.x || t.y >= icon.y + icon.h || t.y + t.h <= icon.y, "{name}: {t:?} covers the stock icon {icon:?}");
        let (med, _, _) = diff(shot(r, name), shot(r, &format!("{name}_base")), icon, 40);
        assert!(med <= 3.0, "{name}: the stock icon's pixels change with the indicator (median {med})");
    }
}

fn absent(r: &common::Run) {
    let wall = r.lines("[ZoneTest] wall ").last().copied().unwrap_or("");
    assert_eq!(field(wall, "ok"), Some("True"), "no spot behind a wall: `{wall}`");
    for name in ABSENT {
        let s = state(r, name);
        assert!(s.contains("[Zone] aim_off"), "{name}: the indicator is up: `{s}`\n{}", dump(r));
        // The tile's place, as the last shown rect: hiding the indicator changes nothing there.
        let shown = state(r, "latch_front");
        let img = shot(r, name);
        let (med, _, _) = diff(img, shot(r, &format!("{name}_base")), rect_of(r, img, shown), 40);
        assert!(med <= 3.0, "{name}: pixels in the tile's place change with the indicator (median {med})");
    }
}

fn names_the_leaf(r: &common::Run) {
    let (a, b) = (state(r, "pair_a"), state(r, "pair_b"));
    let partner = r.lines("[ZoneTest] partner ").last().copied().unwrap_or_else(|| panic!("no partner:\n{}", dump(r)));
    let (da, db) = (field(a, "door").unwrap_or("?"), field(b, "door").unwrap_or("?"));
    assert_ne!(da, db, "two leaves: `{a}` / `{b}`");
    assert_eq!(field(partner, "of"), Some(da), "`{partner}`");
    assert_eq!(field(partner, "is").map(|s| s.trim_start_matches("Bank.")), Some(db), "`{partner}`");
}

#[test]
fn it_shows_on_each_zone_from_each_face_480() {
    let Some(r) = r480() else { return };
    assert_eq!((shot(r, "latch_front").w, shot(r, "latch_front").h), (640, 480), "the mission's 640x480 mode");
    shows_each_zone(r);
}

#[test]
fn it_shows_on_each_zone_from_each_face_1080() {
    let Some(r) = r1080() else { return };
    assert_eq!((shot(r, "latch_front").w, shot(r, "latch_front").h), (1920, 1080), "the mission's 1920x1080 mode");
    let (rw, rh, vw, vh) = canvas(r);
    let (sx, sy) = scale(r, shot(r, "latch_front"));
    eprintln!("HUD canvas at 1080: the canvas's own size {rw}x{rh}, virtual {vw}x{vh}, window 1920x1080: stretch {sx:.3} x {sy:.3}");
    // The stock icon's virtual canvas is 480 high; 640 wide, or as wide as the window's aspect makes it where the
    // widescreen HUD widens the canvas (853x480 at 16:9). The tile sits at the canvas's middle either way.
    let win = shot(r, "latch_front");
    let wide = (480.0 * win.w as f64 / win.h as f64).floor();
    assert!(vh == 480.0 && (vw == 640.0 || (vw - wide).abs() <= 1.0), "the stock icon's virtual canvas: {vw}x{vh} (canvas {rw}x{rh}, window {}x{})", win.w, win.h);
    shows_each_zone(r);
}

#[test]
fn it_shows_gone_zones() {
    for r in [r480(), r1080()].into_iter().flatten() {
        shows_gone(r);
    }
}

#[test]
fn it_uses_the_stock_icons_role_colour() {
    for r in [r480(), r1080()].into_iter().flatten() {
        role_colour(r);
    }
}

#[test]
fn it_does_not_cover_the_stock_icon() {
    for r in [r480(), r1080()].into_iter().flatten() {
        clear_of_the_stock_icon(r);
    }
}

#[test]
fn it_is_absent_without_a_shotgun_beyond_reach_through_a_wall_and_with_the_hud_option_off() {
    for r in [r480(), r1080()].into_iter().flatten() {
        absent(r);
    }
}

#[test]
fn the_indicator_names_the_leaf_aimed_at() {
    for r in [r480(), r1080()].into_iter().flatten() {
        names_the_leaf(r);
    }
}

#[test]
fn it_costs_nothing_without_a_shotgun() {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    let Some(r) = RUN
        .get_or_init(|| {
            if let Some(why) = common::skip_reason(false) {
                common::skipped("zone-indicator-noshotgun", &why);
                return None;
            }
            common::fixed_fps(12);
            Some(common::run_prof("zone-indicator-noshotgun", include_str!("scripts/indicator_noshotgun.txt"), false, BINDS))
        })
        .as_ref()
    else {
        return;
    };
    let face = r.lines("[ZoneTest] face ").last().copied().unwrap_or_else(|| panic!("no face:\n{}", dump(r)));
    assert_ne!(field(face, "weapon_type"), Some("3"), "a shotgun in hand: `{face}`");
    assert!(r.lines("[Zone] aim door=").is_empty(), "the indicator came up:\n{}", dump(r));
    let report = std::fs::read_to_string(r.session.join("script-prof.txt")).expect("script-prof.txt");
    assert!(report.contains("ZoneHudTick"), "the profile sees the indicator's tick:\n{report}");
    assert!(!report.contains("ZoneUnderAim"), "the indicator's query ran without a shotgun:\n{report}");
}
