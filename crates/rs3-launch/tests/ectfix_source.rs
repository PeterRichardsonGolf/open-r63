//! The ECT patch class (`mods-src/ect-fix/Classes/ECTFixAI.uc`): its fixes stay switchable, each
//! override still falls back to ECT's own code, and the compiled package links to the player's
//! real ECT packages (not the declaration stubs it was compiled against).
//!
//! The source checks always run. The bytecode checks read a compiled package named by
//! `RS3_ECTFIX_PKG` (built with `mods-src/ect-fix/build.sh`) and are skipped without it.

use std::path::PathBuf;

use ue_package::{ObjRef, Package};

const SOURCE: &str = include_str!("../../../mods-src/ect-fix/Classes/ECTFixAI.uc");

/// The source's code with its comments cut.
fn code() -> String {
    SOURCE.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// The text of `function ... <name>(` up to its closing brace in column 0 or 4 (inside a state).
fn function_body(src: &str, name: &str) -> String {
    let start = src
        .match_indices(&format!(" {name}("))
        .map(|(i, _)| i)
        .find(|&i| src[..i].lines().last().is_some_and(|l| l.trim_start().starts_with("function") || l.trim_start().starts_with("event")))
        .unwrap_or_else(|| panic!("no {name} in the patch source"));
    let rest = &src[start..];
    let end = rest.find("\n}").or_else(|| rest.find("\n    }")).expect("function end");
    rest[..end].to_string()
}

#[test]
fn every_fix_has_a_switch_and_the_master_switch_gates_them() {
    let c = code();
    for flag in [
        "bFixHostageWait",
        "bFixTeamWaitWatchdog",
        "bFixPathRetry",
        "bFixClimbFlag",
        "bFixClimbCombat",
        "bFixReturnFire",
        "bFixDoorTrace",
        "bFixLadderTop",
    ] {
        assert!(c.contains(&format!("var config bool  {flag};")), "{flag} is a config switch");
        assert!(c.contains(&format!("bEnabled && {flag}")), "{flag} is gated on bEnabled");
    }
    // Every switch is in the settings file the installer writes, on by default.
    for flag in ["bEnabled", "bFixHostageWait", "bFixTeamWaitWatchdog", "bFixPathRetry", "bFixClimbFlag", "bFixClimbCombat", "bFixReturnFire", "bFixDoorTrace", "bFixLadderTop", "bPathLog", "bHitLog", "bSquadLog"] {
        assert!(rs3_launch::ectfix::INI_DEFAULT.contains(&format!("{flag}=True")), "{flag} in ECTFix.ini");
    }
}

/// Finding 1: an empty escort slot never holds the team at a ladder; the state function asks the
/// guarded helper, and still crouches the operator when a real hostage does hold it.
#[test]
fn an_empty_escort_slot_does_not_hold_the_team() {
    let helper = function_body(&code(), "HostageHoldsTeam");
    let guard = helper.find("aHostage == None").expect("the None guard");
    let read = helper.find("aHostage.Location.Z").expect("the stock comparison is still there");
    assert!(guard < read, "the guard comes before the read:\n{helper}");
    let wait = function_body(&code(), "WaitForHostage");
    assert!(wait.contains("HostageHoldsTeam(Ladder, aHostage, m_pawn.Location.Z)"), "{wait}");
    assert!(wait.contains("bWantsToCrouch = true"), "ECT's crouch while waiting is kept:\n{wait}");
}

/// The watchdog never fires while someone climbs or a go code is pending, and measures idle time
/// since the last progress, not the state's age (review: a long descent with gaps is not a stall).
#[test]
fn the_wait_watchdog_leaves_legitimate_waits_alone() {
    let f = function_body(&code(), "TeamWaitExpired");
    assert!(f.contains("!bAnyoneClimbing") && f.contains("!bGoCodePending"), "{f}");
    assert!(f.contains("Idle >= fTeamWaitLimit") && f.contains("IdleRun >= iIdleSamples"), "idle time and consecutive samples:\n{f}");
    assert!(!f.contains("Waited"), "total state age is not the measure:\n{f}");
    let w = function_body(&code(), "WaitForTeamWatch");
    assert!(w.contains("TeamWaitExpired(m_fIdle, m_iIdleRun, bClimbing, m_TeamManager.m_bCAWaitingForZuluGoCode)"), "{w}");
    // A sign of progress clears the idle clock and the run; no sign grows both.
    let reset = w.find("m_fIdle = 0.0").expect("progress resets the idle time");
    let grow = w.find("m_fIdle += Dt").expect("idle time grows without progress");
    assert!(w.find("if (bClimbing || LadderProgress())").is_some_and(|i| i < reset && reset < grow), "{w}");
    // It leaves the way ECT's own exit does.
    assert!(w.contains("AITeamHoldPosition()") && w.contains("GotoState('Patrol')"), "{w}");
    assert!(w.contains("log(\"[ECTFix] watchdog:\""), "a left wait is logged:\n{w}");
    // The state's entry also clears the idle clock.
    let tick = function_body(&code(), "Tick");
    assert!(tick.contains("m_fIdle = 0.0") && tick.contains("m_iIdleRun = 0"), "{tick}");
}

/// Escorted hostages on a ladder are climbers too, and the last member's movement is progress.
#[test]
fn hostages_on_a_ladder_and_a_moving_last_member_count_as_progress() {
    let c = code();
    let any = function_body(&c, "AnyoneClimbing");
    assert!(any.contains("m_aEscortedHostage[h]") && any.contains("PawnOnLadder("), "{any}");
    let p = function_body(&c, "LadderProgress");
    assert!(p.contains("IsLadderState(M.Controller.GetStateName())"), "a member in a ladder state:\n{p}");
    assert!(p.contains("m_aEscortedHostage[h]") && p.contains("Velocity"), "an escorted hostage moving:\n{p}");
    assert!(p.contains("m_vLastMember") && p.contains("> 20.0"), "the last member moving:\n{p}");
}

/// A stuck follower is only moved when no player sees it, only after the path check failed
/// `iStuckLimit` times, and only to a checked spot; with none it is sent back without moving.
#[test]
fn a_stuck_follower_is_regrouped_to_a_checked_spot_or_not_at_all() {
    let c = code();
    let path = function_body(&c, "PathToPace");
    assert!(path.contains("FindPathToward(m_PaceMember, true) != None"), "a reachable pace member resets the count:\n{path}");
    let f = function_body(&c, "FollowerWatch");
    assert!(f.contains("PathToPace()") && f.contains("StuckTooLong(m_iStuck)"), "{f}");
    let unseen = f.find("!Pawn.PlayerCanSeeMe()").expect("the unseen check");
    let spot = f.find("RegroupSpot(vTo)").expect("a validated spot");
    let teleport = f.find("SetLocation(vTo)").expect("the move");
    assert!(unseen < spot && spot < teleport, "never move a pawn the player can see, never to an unchecked point:\n{f}");
    assert_eq!(f.matches("SetLocation(").count(), 1, "one move, and only to the checked spot:\n{f}");
    assert!(f.contains("GotoState('FollowLeader')"), "no spot, or seen: back through FollowLeader:\n{f}");
    // Doors and ladders are legitimate waits: they clear the retry count.
    let reset = f.find("m_iStuck = 0;").expect("the count is cleared");
    assert!(f.find("DoorMovingNear(Pawn.Location)").is_some_and(|i| i < reset), "{f}");
    assert!(f.contains("OnLadderNow()") && f.contains("PawnOnLadder(m_PaceMember)"), "{f}");
    assert!(function_body(&c, "DoorMovingNear").contains("m_bInProcessOfOpening"), "an opening door is a wait");
    let spot = function_body(&c, "RegroupSpot");
    for need in ["FindSpot(", "FastTrace(", "Trace(vHit, vNorm", "R6IORotatingDoor", "return false"] {
        assert!(spot.contains(need), "the spot check needs {need}:\n{spot}");
    }
    // A failed placement is retried, not forgotten.
    assert!(f.contains("m_iStuck = iStuckLimit - 1"), "{f}");
}

/// The path searches are staggered and logged around each call.
#[test]
fn path_searches_are_staggered_and_logged_with_a_begin_and_an_end() {
    let c = code();
    let due = function_body(&c, "PathSearchDue");
    assert!(due.contains("m_iSample % 4") && due.contains("m_pawn.m_iID % 4"), "by pawn:\n{due}");
    assert!(due.contains("default.m_fLastPathAt != Level.TimeSeconds"), "one a frame:\n{due}");
    let f = function_body(&c, "FollowerWatch");
    let gate = f.find("PathSearchDue()").expect("the stagger gate");
    let search = f.find("PathToPace()").expect("the search");
    assert!(gate < search && f.contains("default.m_fLastPathAt = Level.TimeSeconds"), "{f}");
    let p = function_body(&c, "PathToPace");
    let begin = p.find("path-begin").expect("begin line");
    let call = p.find("FindPathToward(").expect("the call");
    let end = p.find("path-end").expect("end line");
    assert!(begin < call && call < end, "the lines bracket the call:\n{p}");
}

/// After the leader goes down the survivors' state is logged for a window (telemetry only: the
/// function must change nothing, so it holds no assignment to AI state).
#[test]
fn the_squad_watch_logs_the_survivors_after_a_leader_death_and_changes_nothing() {
    let w = function_body(&code(), "SquadWatch");
    for need in ["LeaderIsDown()", "fSquadWindow", "GetStateName()", "LineOfSightTo(K)", "CanSee(K)", "NumberOfBulletsLeftInClip()", "[ECTFix] squad"] {
        assert!(w.contains(need), "SquadWatch needs {need}:\n{w}");
    }
    assert!(!w.contains("GotoState") && !w.contains("Enemy =") && !w.contains("SetEnemy"), "logging only:\n{w}");
    assert!(function_body(&code(), "Tick").contains("SquadWatch()"));
}

/// Hits are logged with who and what (the engine keeps no record once the pawn is down).
#[test]
fn a_hit_on_an_operator_is_logged_with_the_instigator_and_the_damage_results() {
    let h = function_body(&code(), "R6DamageAttitudeTo");
    let log = h.find("log(\"[ECTFix] hit\"").expect("the hit line");
    assert!(h.contains("instigatedBy != None"), "a missing instigator does not warn:\n{h}");
    assert!(h.contains("int(eKillFromTable)") && h.contains("int(eStunFromTable)"), "{h}");
    assert!(h.find("Super.R6DamageAttitudeTo(").is_some_and(|i| i < log), "{h}");
}

/// The hit line also says which body part was hit and from how far, and the gap between two
/// logged hits on one operator is a setting (`fHitLogGap`, 1 s by default, 0 logs every hit), so a
/// run can count hits and head hits per shooter distance.
#[test]
fn a_hit_line_carries_the_body_part_and_distance_and_the_gap_is_a_setting() {
    let c = code();
    let h = function_body(&c, "R6DamageAttitudeTo");
    assert!(c.contains("var config float fHitLogGap;"), "the gap is a config value");
    assert!(h.contains("fHitLogGap"), "the rate limit uses it:\n{h}");
    assert!(h.contains("m_pawn.m_eLastHitPart") && h.contains("\"part\""), "the body part:\n{h}");
    assert!(h.contains("VSize(") && h.contains("\"dist\""), "the distance:\n{h}");
    assert!(c.contains("fHitLogGap=1.0"), "default one second, as documented");
    assert!(rs3_launch::ectfix::INI_DEFAULT.contains("fHitLogGap=1.0"), "in ECTFix.ini");
}

/// Bug B: on a ladder the operator neither engages nor fires; a hit or a sight met there is kept
/// and handled once the pawn is fully off the ladder.
#[test]
fn combat_waits_for_the_end_of_a_ladder() {
    let c = code();
    for name in ["SeePlayer", "IsBeingAttacked", "AttackTimer"] {
        let f = function_body(&c, name);
        assert!(f.contains("ClimbCombatHold()"), "{name} defers on a ladder:\n{f}");
        assert!(f.contains(&format!("Super.{name}(")), "{name} falls back to ECT's:\n{f}");
    }
    assert!(function_body(&c, "IsBeingAttacked").contains("m_DeferredAttacker = attacker"));
    let tick = function_body(&c, "Tick");
    assert!(tick.contains("m_DeferredAttacker") && tick.contains("m_DeferredSeen") && tick.contains("ReplayDeferred()"), "{tick}");
    assert!(tick.contains("m_iFreeRun >= iFreeSamples"), "replay only after free samples in a row:\n{tick}");
    assert!(!tick.contains("Super.IsBeingAttacked"), "the replay goes through ReplayDeferred:\n{tick}");
}

/// Ladder occupancy is the union of every sign the engine gives, not only the flag the inherited
/// end-climb clears before the pawn has stepped off (review finding 2).
#[test]
fn ladder_occupancy_is_the_flag_the_physics_the_ladder_volume_and_the_ladder_states() {
    let c = code();
    let p = function_body(&c, "PawnOnLadder");
    for sign in ["m_bIsClimbingLadder", "PHYS_Ladder", "OnLadder != None"] {
        assert!(p.contains(sign), "PawnOnLadder must test {sign}:\n{p}");
    }
    let s = function_body(&c, "IsLadderState");
    for st in ["ApproachLadder", "BeginClimbingLadder", "EndClimbingLadder", "WaitToClimbLadder"] {
        assert!(s.contains(&format!("'{st}'")), "{st}:\n{s}");
    }
    let now = function_body(&c, "OnLadderNow");
    assert!(now.contains("PawnOnLadder(m_pawn)") && now.contains("IsLadderState(GetStateName())"), "{now}");
    let hold = function_body(&c, "ClimbCombatHold");
    assert!(hold.contains("OnLadderNow()") && hold.contains("m_iFreeRun < iFreeSamples"), "a pending reaction waits out the step off:\n{hold}");
}

/// Finding 8 (1.60's own ladder approach): at a ladder's top only the top node's touch makes the ladder's volume the
/// pawn's potential action, and leaving the volume clears it, so a pawn that walks out of the volume and back in
/// while still touching the node waits at the step-on spot for ever. The watch gives it back, only to a pawn in
/// `ApproachLadder` aimed at a top node he is touching (the engine's own touch list), walking and not yet climbing,
/// through the pawn's own `PotentialClimbLadder` (what the touch does), and logs it.
#[test]
fn a_top_approacher_touching_the_node_gets_his_potential_climb_back() {
    let c = code();
    let w = function_body(&c, "LadderTopWatch");
    for need in [
        "IsInState('ApproachLadder')",
        "m_TargetLadder.m_bIsTopOfLadder",
        "m_bIsClimbingLadder",
        "PHYS_Walking",
        "m_potentialActionActor == m_TargetLadder.MyLadder",
        "TouchingActors(class'R6Ladder'",
        "L == m_TargetLadder",
        "PotentialClimbLadder(m_TargetLadder.MyLadder)",
        "[ECTFix] ladder top: potential climb restored",
    ] {
        assert!(w.contains(need), "LadderTopWatch must have {need}:\n{w}");
    }
    assert!(!w.contains("m_potentialActionActor = "), "set through PotentialClimbLadder, as the touch does:\n{w}");
    let tick = function_body(&c, "Tick");
    assert!(tick.contains("bEnabled && bFixLadderTop") && tick.contains("LadderTopWatch()"), "{tick}");
}

/// Review finding 7: the enemy seen on a ladder is kept, validated, and ECT's own SeePlayer is
/// re-run after the climb; `Enemy` is never assigned here (that would skip ECT's rules).
#[test]
fn a_sight_on_a_ladder_is_kept_validated_and_replayed_through_ects_see_player() {
    let c = code();
    let see = function_body(&c, "SeePlayer");
    assert!(see.contains("WorthRemembering(seen)") && see.contains("m_DeferredSeen = seen"), "{see}");
    let ok = function_body(&c, "WorthRemembering");
    for need in ["IsEnemy(seen)", "IsAlive()", "PAWN_Hostage", "m_bIsKneeling"] {
        assert!(ok.contains(need), "a kept sight must pass {need}:\n{ok}");
    }
    let r = function_body(&c, "ReplayDeferred");
    assert!(r.contains("WorthRemembering(S)") && r.contains("LineOfSightTo(S)") && r.contains("Super.SeePlayer(S)"), "{r}");
    assert!(!c.contains("Enemy = "), "never assigns Enemy directly");
}

/// Finding 6: ECT's rules stand unless the operator was hit recently, and then only a loud
/// primary under Infiltrate or Recon moves the team to Assault.
#[test]
fn return_fire_only_changes_the_rules_for_a_hit_loud_operator() {
    let c = code();
    let threat = function_body(&c, "EnemyIsAThreat");
    assert!(threat.contains("HitRecently(") && threat.contains("Super.EnemyIsAThreat()"), "{threat}");
    let hit = function_body(&c, "R6DamageAttitudeTo");
    let supercall = hit.find("Super.R6DamageAttitudeTo(").expect("ECT's own handler runs first");
    let assault = hit.find("MOVE_Assault").expect("team to Assault");
    assert!(supercall < assault, "ECT restores the rules before we change them:\n{hit}");
    assert!(hit.contains("!Pawn.EngineWeapon.m_bIsSilenced") && hit.contains("!= MOVE_Assault"), "{hit}");
}

/// Bug A: the door-end traces are carried past door leaves, a bounded number of times.
#[test]
fn the_door_wall_traces_pass_door_leaves() {
    let c = code();
    let t = function_body(&c, "TraceAlong");
    assert!(t.contains("IsDoorLeaf(A)") && t.contains("n < 4"), "bounded:\n{t}");
    assert!(t.contains("VSize(vHit - vStart) < fDoorLeafReach"), "a far leaf is a wall end of its own:\n{t}");
    assert!(t.contains("vHit = vLast"), "nothing behind the leaf: the leaf stays the end:\n{t}");
    for name in ["TraceRight", "TraceLeft", "TraceStraight"] {
        assert!(function_body(&c, name).contains("TraceAlong("), "{name} goes through TraceAlong");
    }
    let leaf = function_body(&c, "IsDoorLeaf");
    assert!(leaf.contains("R6IORotatingDoor"), "{leaf}");
}

fn package() -> Option<Package> {
    let path = std::env::var_os("RS3_ECTFIX_PKG").map(PathBuf::from)?;
    Some(Package::open(&path).expect("open the compiled ECTFix.u"))
}

#[test]
fn the_package_links_to_the_real_ect_packages_and_holds_no_ect_class() {
    let Some(pkg) = package() else { return };
    let imported_packages: Vec<String> = (0..pkg.imports.len())
        .filter(|&i| pkg.class_name(ObjRef::Import(i)).eq_ignore_ascii_case("Package"))
        .map(|i| pkg.object_name(ObjRef::Import(i)).to_string())
        .collect();
    for want in ["ECT_Main", "ECTPerformance"] {
        assert!(imported_packages.iter().any(|p| p.eq_ignore_ascii_case(want)), "no import of {want}: {imported_packages:?}");
    }
    assert!(pkg.find_export("ECTFixAI").is_some(), "the patch class");
    // The stubs it was compiled against must not have leaked in.
    assert!(pkg.find_export("ECTRainbowAI").is_none() && pkg.find_export("ECTOptimizedAI").is_none());
}

#[test]
fn the_package_overrides_ects_functions_by_name() {
    let Some(pkg) = package() else { return };
    for f in [
        "HostageHoldsTeam",
        "WaitForHostage",
        "TeamWaitExpired",
        "PawnOnLadder",
        "RegroupSpot",
        "TraceAlong",
        "TraceLeft",
        "SeePlayer",
        "IsBeingAttacked",
        "AttackTimer",
        "EnemyIsAThreat",
        "R6DamageAttitudeTo",
    ] {
        assert!(pkg.find_export(f).is_some(), "the package has no {f}");
    }
}
