//! An AI-led ECT team on Embassy's long ladder (the volume from the ground to the first floor, 690 uu)
//! under the Search order. Game-gated: needs `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`) and
//! `RS3_OVERHAUL_DATA`, a player data folder whose `overhaul` profile has the Community Edition layers,
//! Athena Sword (Embassy), Supply Drop with Elite Counter-Terror, and the ect-fix layer.

mod common;

use std::path::PathBuf;
use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F5", "SearchTest_EX"), ("F8", "SearchLadder_EX"), ("I", "Search_EX")];

/// The profile's layers (the smart-target one replaced by the package under test) and mod keyword.
fn overhaul() -> Option<(Vec<PathBuf>, String, PathBuf)> {
    let data = PathBuf::from(std::env::var_os("RS3_OVERHAUL_DATA")?);
    let st = PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER")?);
    let p: serde_json::Value = serde_json::from_slice(&std::fs::read(data.join("mod-profiles/overhaul.json")).ok()?).ok()?;
    let layers = p["layers"]
        .as_array()?
        .iter()
        .filter_map(|l| l.as_str())
        .map(|l| if l == "smart-target" { st.clone() } else { data.join("mods").join(l) })
        .collect::<Vec<_>>();
    if !layers.iter().any(|l| l.ends_with("ect-fix")) || !layers.iter().any(|l| l == &st) {
        return None;
    }
    Some((layers, p["mod_keyword"].as_str()?.to_string(), data))
}

/// The Community Edition's Embassy hostage plan made a Terrorist Hunt plan:
/// red (the player's) stays at its insertion point; green walks to the foot of the long ladder, climbs to
/// the first floor and comes back down. The positions are the path nodes nearest the ladder's two ends.
fn ladder_plan(layers: &[PathBuf], out: &std::path::Path) {
    let src = layers
        .iter()
        .map(|l| l.join("Save/Plan/(Classic) Embassy/Hostage Rescue/EMB_HOSTAGE.pln"))
        .find(|p| p.is_file())
        .expect("the Community Edition's Embassy hostage plan in a layer");
    let plan = rs3_plan::Plan::parse(&std::fs::read(src).unwrap()).unwrap();
    let mut v = serde_json::to_value(&plan).unwrap();
    v["game_type"] = "Terrorist Hunt".into();
    let foot = serde_json::json!({"position": {"x": -2217.6, "y": -2566.0, "z": 4.0}, "floors": [100, 100]});
    let top = serde_json::json!({"position": {"x": -2278.4, "y": -2172.3, "z": 628.0}, "floors": [101, 101]});
    for (i, team) in v["teams"].as_array_mut().unwrap().iter_mut().enumerate() {
        team.as_object_mut().unwrap().remove("name");
        let mut first: Vec<serde_json::Value> = team["waypoints"].as_array().unwrap().iter().take(1).cloned().collect();
        for w in &mut first {
            for k in ["go_code", "index", "milestone"] {
                w.as_object_mut().unwrap().remove(k);
            }
            w["action_type"] = "normal".into();
        }
        if i == 1 {
            first.extend([foot.clone(), top.clone(), foot.clone()]);
        }
        team["current_node"] = if first.is_empty() { (-1).into() } else { 0.into() };
        team["waypoints"] = first.into();
    }
    let plan = rs3_plan::Plan::from_value(&v).unwrap();
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    std::fs::write(out, plan.to_bytes().unwrap()).unwrap();
}

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run(&RUN, "ladder-team", include_str!("scripts/ladder_team.txt"))
}

/// The same, with a climber hung mid-ladder in `ApproachLadder` by the probe (aimed at the top) and every search
/// stopped at once.
fn hung_run() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    run(&RUN, "ladder-hang", include_str!("scripts/ladder_hang.txt"))
}

fn run(cell: &'static OnceLock<Option<common::Run>>, name: &str, script: &str) -> Option<&'static common::Run> {
    cell.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped(name, &why);
            return None;
        }
        let Some((layers, kw, _)) = overhaul() else {
            common::skipped(name, "RS3_OVERHAUL_DATA is not set (a data folder with an overhaul profile and ect-fix)");
            return None;
        };
        let plan = common::root().join(format!(".run/tests/{name}-plan/EMB_LADDER.pln"));
        ladder_plan(&layers, &plan);
        let script = script.replace("@PLAN@", plan.to_str().unwrap());
        common::fixed_fps(12);
        Some(common::run_mod(name, &script, BINDS, layers, &kw))
    })
    .as_ref()
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    Some(rest.split(' ').next().unwrap_or(rest).trim())
}

/// Members hanging: no physics (0), falling (2), on a ladder or in a climb animation (11, 12), or walking with
/// no base, at the same height for more than `limit` s. One line per member. A member walking on a base is on his
/// feet even when the floor trace under his centre finds nothing (the step-on spot over a ladder's top lip).
fn hung(r: &common::Run, limit: f32) -> Vec<String> {
    let mut since: std::collections::HashMap<String, (f32, f32, String)> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for l in r.lines("[SearchTest] lw ") {
        let (Some(gt), Some(pawn), Some(phys), Some(base), Some(loc)) =
            (field(l, "gt"), field(l, "pawn"), field(l, "phys"), field(l, "base"), field(l, "loc"))
        else {
            continue;
        };
        if field(l, "player") == Some("1") {
            continue;
        }
        let gt: f32 = gt.parse().unwrap_or(0.0);
        let z: f32 = loc.rsplit(',').next().and_then(|z| z.parse().ok()).unwrap_or(0.0);
        let off = matches!(phys, "0" | "2" | "11" | "12") || (phys == "1" && base == "None");
        match since.get(pawn) {
            Some((_, z0, _)) if off && (z - z0).abs() < 10.0 => {}
            _ if off => {
                since.insert(pawn.to_string(), (gt, z, l.to_string()));
                continue;
            }
            _ => {
                since.remove(pawn);
                continue;
            }
        }
        let (t0, _, first) = &since[pawn];
        if gt - t0 > limit && !out.iter().any(|o: &String| o.contains(pawn)) {
            out.push(format!("{pawn} hangs since gt={t0} ({:.1} s): {first}\n    now: {l}", gt - t0));
        }
    }
    out
}

/// Our report: a team ordered to search while it climbed the long ladder was left with a member
/// hanging mid-ladder in ApproachLadder (aiming at the top end he could not walk to), and the rest of the
/// team held for him. Every member has to get off the ladder.
#[test]
fn a_team_ordered_to_search_mid_climb_leaves_nobody_hanging_on_the_ladder() {
    let Some(r) = mission() else { return };
    let ordered = r.lines("[SearchTest] ladder order");
    let detail = || {
        r.log
            .lines()
            .filter(|l| l.contains("[SearchTest]") || l.contains("[Search] search_") && !l.contains("search_cleared") && !l.contains("search_dirty"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(!ordered.is_empty(), "no AI member ever began a climb, the order was never given:\n{}", detail());
    assert!(r.lines("[SearchTest] lw ").len() >= 40, "the member log is short:\n{}", detail());
    let bad = hung(r, 8.0);
    assert!(bad.is_empty(), "members left hanging on the ladder:\n{}\n\n{}", bad.join("\n"), detail());
}

/// The order's action budget running out while a member is on the ladder (a team of four climbs Embassy's long
/// ladder single file for longer than the 45 s; the scaffold spends it at a chosen moment) does not cut his climb:
/// no new pick is made and nothing has to be put back off the ladder afterwards.
#[test]
fn the_action_budget_running_out_mid_climb_does_not_cut_the_climb() {
    let Some(r) = mission() else { return };
    let spent = r.lines("[SearchTest] ladder budget spent");
    assert!(!spent.is_empty(), "the scaffold never saw a member well into a climb under the order:\n{}", r.lines("[Search").join("\n"));
    let gt = |l: &str| field(l, "gt").and_then(|g| g.parse::<f32>().ok()).unwrap_or(0.0);
    let at = gt(spent[0]);
    // Within the climb's few seconds after the budget ran out: no pick, no interrupt.
    let cut: Vec<&str> = r
        .lines("[Search] search_")
        .into_iter()
        .filter(|l| (l.contains("search_pick") || l.contains("action=interrupt")) && gt(l) >= at && gt(l) < at + 4.0)
        .collect();
    assert!(cut.is_empty(), "the order cut the climb ({}):\n{}", spent[0], cut.join("\n"));
    let fixes = r.lines("[Search] search_strand_fix");
    let hangs = r.lines("[Search] search_hang_fix");
    assert!(fixes.is_empty() && hangs.is_empty(), "members had to be put back off the ladder:\n{}\n{}", fixes.join("\n"), hangs.join("\n"));
}

/// Members in `ApproachLadder` that stayed within 50 uu of one spot for more than `limit` s (the member log, 0.5 s
/// apart). One line per member, with the longest such stay.
fn approach_stalls(r: &common::Run, limit: f32) -> Vec<String> {
    let mut since: std::collections::HashMap<String, (f32, [f32; 3], String)> = std::collections::HashMap::new();
    let mut worst: std::collections::HashMap<String, (f32, String, String)> = std::collections::HashMap::new();
    for l in r.lines("[SearchTest] lw ") {
        let (Some(gt), Some(pawn), Some(state), Some(loc)) = (field(l, "gt"), field(l, "pawn"), field(l, "state"), field(l, "loc")) else {
            continue;
        };
        if field(l, "player") == Some("1") {
            continue;
        }
        let (Ok(gt), Some(at)) = (gt.parse::<f32>(), xyz(loc)) else { continue };
        if state != "ApproachLadder" {
            since.remove(pawn);
            continue;
        }
        match since.get(pawn) {
            Some((t0, p0, first)) if at.iter().zip(p0).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt() <= 50.0 => {
                let d = gt - t0;
                if d > worst.get(pawn).map_or(0.0, |w| w.0) {
                    worst.insert(pawn.to_string(), (d, first.clone(), l.to_string()));
                }
            }
            _ => {
                since.insert(pawn.to_string(), (gt, at, l.to_string()));
            }
        }
    }
    worst
        .into_iter()
        .filter(|(_, (d, _, _))| *d > limit)
        .map(|(p, (d, first, now))| format!("{p} in ApproachLadder on one spot for {d:.1} s: {first}\n    now: {now}"))
        .collect()
}

/// No operator stalls in his ladder approach. The top-of-ladder stall: 1.60's `ApproachLadder`
/// steps onto the ladder only when the pawn's potential action is the ladder's volume; at the top only the top node's
/// touch sets it, and leaving the volume clears it. A member who walks out of the volume and back in while still
/// touching the node stands at the step-on spot for ever. That happens in some runs only, so the probe makes it happen
/// once in every run: it clears the potential climb of a member about to step on at the top (`[SearchTest] ladder top
/// potential cleared`). A stall is more than 10 s within 50 uu of one spot in `ApproachLadder` (the ladder state the
/// engine's stuck watch counts as moving; waiting for one's turn in `TeamClimbLadder` or `WaitToClimbLadder` is 1.60's
/// own wait). A single-file team climb down queues at the top: a member creeping on through 1.60's approach loop
/// (4 s `rainbow_stuck` events at a few spots, 7 s on one) is not a stall; the stall stood 86 s on one spot.
#[test]
fn no_operator_is_stuck_in_a_ladder_state() {
    let Some(r) = mission() else { return };
    let cleared = r.lines("[SearchTest] ladder top potential cleared");
    assert!(!cleared.is_empty(), "the probe never cleared a top approacher's potential climb:\n{}", r.lines("[SearchTest] lw ").join("\n"));
    let stuck = approach_stalls(r, 10.0);
    assert!(stuck.is_empty(), "operators stalled in their ladder approach:\n{}", stuck.join("\n"));
}

/// The member whose potential climb the probe cleared at the top gets it back from the ECT fix (he is still touching
/// the top node, whose touch would have set it): within 2 s he leaves the step-on spot's wait, onto the ladder or,
/// when a mate is climbing up, to 1.60's `WaitToClimbLadder` (the ladder is not free), and he does climb down later.
#[test]
fn a_top_approacher_who_lost_his_potential_climb_still_starts_down() {
    let Some(r) = mission() else { return };
    let cleared = r.lines("[SearchTest] ladder top potential cleared");
    assert!(!cleared.is_empty(), "the probe never cleared a top approacher's potential climb");
    let gt = |l: &str| field(l, "gt").and_then(|g| g.parse::<f32>().ok()).unwrap_or(0.0);
    let at = gt(cleared[0]);
    let pawn = field(cleared[0], "pawn").unwrap();
    let mine: Vec<&str> = r.lines("[SearchTest] lw ").into_iter().filter(|l| field(l, "pawn") == Some(pawn) && gt(l) > at).collect();
    let detail = || format!("{}\n{}", cleared[0], mine.iter().take(12).copied().collect::<Vec<_>>().join("\n"));
    // The restore line has no level clock of its own: it is the next one after the clear in the log.
    let restored = r.log.split_once(cleared[0]).is_some_and(|(_, after)| {
        after.lines().any(|l| l.contains("[ECTFix] ladder top: potential climb restored on") && l.contains(&format!(".{pawn} ")))
    });
    assert!(restored, "{pawn}: the potential climb was not restored\n{}", detail());
    let left = mine.iter().any(|l| gt(l) < at + 2.0 && matches!(field(l, "state"), Some("BeginClimbingLadder" | "WaitToClimbLadder")));
    assert!(left, "{pawn} still waits at the step-on spot 2 s after the clear\n{}", detail());
    let climbs = mine.iter().any(|l| field(l, "state") == Some("BeginClimbingLadder"));
    assert!(climbs, "{pawn} never climbed down after the clear\n{}", detail());
}

/// While the team climbs (its climbing flag set: 1.60's leader waits for it in WaitForTeam) the order moves nobody,
/// even when for a moment no member is in a ladder state: the probe sends every member waiting for his turn
/// through 1.60's own path-finding detour (`FindPathToTarget`, then back to `TeamClimbLadder`). A pick then sent the
/// leader back down the ladder while his team was still coming up; the team's end of the climb released the
/// followers behind him, and one came to rest on his head in the shaft. One action budget after the detour (the
/// order's cap on a climb that never ends) no pick may land while the flag is set.
#[test]
fn the_order_moves_nobody_while_the_team_is_climbing() {
    let Some(r) = mission() else { return };
    let forced = r.lines("[SearchTest] ladder climb detour forced");
    assert!(!forced.is_empty(), "the probe never sent a climbing team through the detour:\n{}", r.lines("[SearchTest] tw ").join("\n"));
    let gt = |l: &str| field(l, "gt").and_then(|g| g.parse::<f32>().ok()).unwrap_or(0.0);
    let at = gt(forced[0]);
    let picks: Vec<&str> = r
        .lines("[Search] search_trypick")
        .into_iter()
        .filter(|l| field(l, "pick") == Some("1") && field(l, "team_climbing") == Some("1") && gt(l) >= at && gt(l) < at + 45.0)
        .collect();
    assert!(picks.is_empty(), "the order picked while the team was climbing ({}):\n{}", forced[0], picks.join("\n"));
}

fn xyz(v: &str) -> Option<[f32; 3]> {
    let p: Vec<f32> = v.split(',').filter_map(|c| c.parse().ok()).collect();
    (p.len() == 3).then(|| [p[0], p[1], p[2]])
}

/// A member left hanging in the shaft in `ApproachLadder` (what a cut climb left in our session) is put on
/// the end his state aims at, once, within a few seconds: on the floor at that end, not at the other one. The search
/// is stopped as he is hung, so the fix comes in the order's 30 s grace after its end (the order's last cut is still
/// the order's to put right). Other hang fixes in the run (a natural stall elsewhere) are allowed.
#[test]
fn a_member_hung_mid_ladder_in_approach_ladder_is_put_on_the_end_he_aims_at() {
    let Some(r) = hung_run() else { return };
    let forced = r.lines("[SearchTest] ladder hang forced");
    let fixes = r.lines("[Search] search_hang_fix");
    let detail = format!("forced:\n{}\nfixes:\n{}", forced.join("\n"), fixes.join("\n"));
    assert!(!forced.is_empty(), "the probe never hung a climber:\n{}", r.lines("[Search").join("\n"));
    let gt = |l: &str| field(l, "gt").and_then(|g| g.parse::<f32>().ok()).unwrap_or(0.0);
    for f in &forced {
        let pawn = field(f, "pawn").unwrap();
        let aim = field(f, "aim").unwrap();
        let end = xyz(field(f, "end").unwrap()).unwrap();
        let mine: Vec<&&str> = fixes.iter().filter(|l| field(l, "pawn") == Some(pawn) && gt(l) >= gt(f) && gt(l) < gt(f) + 8.0).collect();
        assert_eq!(mine.len(), 1, "{pawn}: one hang fix within 8 s of the hang\n{detail}");
        let fix = mine[0];
        assert!(!fix.contains("failed="), "{pawn}: not put back\n{detail}");
        assert_eq!(field(fix, "ladder"), Some(aim), "{pawn}: put at another end than he aimed at\n{detail}");
        let to = xyz(field(fix, "to").unwrap()).unwrap();
        let flat = ((to[0] - end[0]).powi(2) + (to[1] - end[1]).powi(2)).sqrt();
        assert!(flat < 150.0 && (to[2] - end[2]).abs() < 130.0, "{pawn}: put at {to:?}, the end is at {end:?}\n{detail}");
    }
    let stopped = r.lines("[SearchTest] ladder search stopped");
    assert!(stopped.iter().any(|l| field(l, "teams_on") == Some("0")), "the probe did not stop the search\n{detail}");
    let stop = gt(stopped[0]);
    for f in &forced {
        let pawn = field(f, "pawn").unwrap();
        assert!(
            fixes.iter().any(|l| field(l, "pawn") == Some(pawn) && gt(l) >= stop && gt(l) < stop + 30.0),
            "{pawn}: not put back after the search ended (stopped at {stop})\n{detail}"
        );
    }
}

/// The member the probe hung did not stay hung (the member log of the hang run). Only him: put back at the top, he
/// goes on with his approach and can meet the open top-of-ladder stall, which then blocks the
/// next climber at the exit; that is not this fix's case.
#[test]
fn the_forced_hung_member_does_not_stay_hung() {
    let Some(r) = hung_run() else { return };
    let forced: Vec<&str> = r.lines("[SearchTest] ladder hang forced").iter().filter_map(|l| field(l, "pawn")).collect();
    let bad: Vec<String> = hung(r, 8.0).into_iter().filter(|b| forced.iter().any(|p| b.starts_with(&format!("{p} ")))).collect();
    assert!(bad.is_empty(), "the hung member was left hanging:\n{}", bad.join("\n"));
}
