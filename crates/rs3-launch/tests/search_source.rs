//! The Search order's wiring, checked in the mod source (no game): the commands a key can be bound
//! to, the go rose entry the pad and the mouse reach it by, and the places a player order cancels it.

const CMDS: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCmds.uc");
const ROSE: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetGoRose.uc");
const CA: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCA.uc");

fn code(src: &str) -> String {
    src.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

fn function_body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = ["", "bool ", "string ", "int ", "vector "]
        .iter()
        .find_map(|ty| src.find(&format!("function {ty}{name}(")))
        .unwrap_or_else(|| panic!("no {name}"));
    let rest = &src[start..];
    &rest[..rest.find("\n}").expect("function end")]
}

/// A key bound to the name in user.ini runs the order (mouse and keyboard); the names are in the list
/// the key handler walks, and `Run` dispatches each.
#[test]
fn the_search_commands_are_bindable_names_and_run() {
    let c = code(CMDS);
    let names = function_body(&c, "NameAt");
    for n in ["Search_EX", "SearchHold_EX", "SearchStop_EX"] {
        assert!(names.contains(&format!("\"{n}\"")), "{n} is not in NameAt");
    }
    let count: usize = c
        .split("NameCount() { return ")
        .nth(1)
        .and_then(|r| r.split(';').next())
        .and_then(|n| n.trim().parse().ok())
        .expect("NameCount");
    let cases = names.matches("case ").count();
    assert_eq!(count, cases, "NameCount must match the number of names");
    let run = function_body(&c, "Run");
    for n in ["Search_EX", "SearchHold_EX", "SearchStop_EX"] {
        assert!(run.contains(&format!("N ~= \"{n}\"")), "Run never dispatches {n}");
    }
}

/// The pad opens the go rose (RB held, or the left trackpad) and picks with the mouse deltas it
/// already sends, so an entry there is the pad's path. The rose runs the same commands the keys do.
#[test]
fn the_go_rose_offers_search_and_runs_the_same_commands() {
    let r = code(ROSE);
    let text = function_body(&r, "ItemText");
    for label in ["\"Search >\"", "\"Search\"", "\"Stop Search\"", "\"Next Team\""] {
        assert!(text.contains(label), "the rose text lacks {label}:\n{text}");
    }
    // The entries run from FireGo (shared with the command list since 2026-12-03).
    let fire = function_body(&r, "FireGo");
    for n in ["Search_EX", "SearchStop_EX", "NextTeam_EX"] {
        assert!(fire.contains(&format!("\"{n}\"")), "the rose never runs {n}:\n{fire}");
    }
    // One Search: the rose has no separate hold variant (SearchHold_EX stays a bindable alias).
    assert!(!text.contains("Search and Hold") && !fire.contains("SearchHold_EX"), "{text}\n{fire}");
    assert!(function_body(&r, "HasSub").contains("iItem == 3"), "the bottom entry opens the submenu");
}

/// Any player order to a team ends its search: the shared hold path and the group commands call
/// the manager's `CancelTeam`.
#[test]
fn player_orders_cancel_a_search() {
    let ca = code(CA);
    assert!(function_body(&ca, "HoldMembers").contains("m_Search.CancelTeam"), "HoldMembers");
    let cmds = code(CMDS);
    assert!(function_body(&cmds, "Hold").contains("CancelTeam"), "Hold_EX with a group");
    assert!(function_body(&cmds, "SelectTeam").contains("CancelTeam"), "SelectTeam_EX");
    assert!(function_body(&cmds, "SearchStop").contains("CancelAll"), "SearchStop_EX");
}

/// The manager's order has the ROE rule: forced Assault at the start, restored at the end.
#[test]
fn the_manager_forces_assault_and_restores_the_rules_of_engagement() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    assert!(function_body(&m, "StartTeam").contains("m_TSaved[ti] = int(T.m_eMovementMode)"));
    assert!(function_body(&m, "StartTeam").contains("MOVE_Assault"));
    assert!(function_body(&m, "EndTeam").contains("m_TSaved[ti]"), "the saved mode is put back");
}

/// A team in a door action (lock pick, breach charge, door open) is working: `Progress` asks `InAction`
/// before it re-issues a move or calls a stall, and gives the action its own, longer budget.
#[test]
fn door_actions_are_not_stalls() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    let action = function_body(&m, "InAction");
    for st in ["LockPickDoor", "PlaceBreachingCharge", "DetonateBreachingCharge", "OpenDoor"] {
        assert!(action.contains(&format!("'{st}'")), "InAction ignores {st}:\n{action}");
    }
    let progress = function_body(&m, "Progress");
    assert!(progress.contains("InAction("), "Progress never asks");
    assert!(progress.contains("m_fActionBudget"), "no separate budget for an action");
    assert!(m.contains("m_fActionBudget=45.0"), "the action budget is 45 s");
}

/// When none of a team's four nearest sectors has a route from where its leader stands, the next look
/// waits 5 s: our session had 62 `search_unreachable` lines inside two seconds for one team.
#[test]
fn a_team_with_no_route_backs_off_before_it_looks_again() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    assert!(function_body(&m, "PickFor").contains("m_TNextPick[ti] = Level.TimeSeconds + 5.0"));
    assert!(function_body(&m, "Pick").contains("m_TNextPick[ti]"), "Pick must honour the back-off");
}

/// A climb in progress is a door-style action (not interrupted), and a climbing flag with nobody on a
/// ladder is finished the way the game finishes a climb.
#[test]
fn a_climb_is_not_interrupted_and_a_stuck_climbing_flag_is_cleared() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    assert!(function_body(&m, "InAction").contains("OnLadderStates"));
    assert!(function_body(&m, "OnLadderStates").contains("'BeginClimbingLadder'"));
    let w = function_body(&m, "ClimbWatch");
    assert!(w.contains("TeamFinishedClimbingLadder()") && w.contains("NobodyClimbing"), "{w}");
    assert!(function_body(&m, "Tick1").contains("ClimbWatch(ti, T)"));
}


/// The order moves nobody while the team climbs: the team's climbing flag (set by 1.60 for the whole team climb,
/// cleared when every member is on the leader's side) counts as a ladder action, so a member's passing state
/// between two ladder states (1.60's `FindPathToTarget` detour inside `TeamClimbLadder`) no longer lets a pick,
/// a re-issue or the last-terrorist move through. The budget cap still applies: the hold is the ladder action's
/// own (`TryPick`, `Progress` and `OmniTick` all wait it out through the same clock and cap). The detour also counts as
/// a ladder state of its own, so `ClimbWatch` does not take a detour for the end of the climb.
#[test]
fn the_team_climbing_flag_holds_every_move_of_the_order() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    let a = function_body(&m, "InAction");
    let flag = a.find("T.m_bTeamIsClimbingLadder").unwrap_or_else(|| panic!("InAction ignores the team's climbing flag:\n{a}"));
    assert!(a[flag..].contains("return \"Ladder\""), "the flag reads as a ladder action:\n{a}");
    let o = function_body(&m, "OmniTick");
    let hold = o.find("ClimbHolds(ti, ").unwrap_or_else(|| panic!("OmniTick moves a climbing team:\n{o}"));
    assert!(hold < o.find("IssueMove(").expect("OmniTick's move"), "the hold comes before the move:\n{o}");
    let h = function_body(&m, "ClimbHolds");
    for need in ["InAction(T) == \"Ladder\"", "ClimbMoving(ti, T)", "m_TBlockAt[ti]", "m_fActionBudget"] {
        assert!(h.contains(need), "ClimbHolds has no {need}:\n{h}");
    }
    let p = function_body(&m, "Progress");
    assert!(p.find("InAction(T)").expect("Progress asks") < p.find("IssueMove(").expect("Progress re-issues"), "{p}");
    // The detour itself is a ladder state: a member finding his way to the ladder for his turn is still climbing.
    assert!(function_body(&m, "OnLadderStates").contains("LadderDetour(AI)"));
    let d = function_body(&m, "LadderDetour");
    assert!(d.contains("IsInState('FindPathToTarget')") && d.contains("m_PostFindPathToState") && d.contains("'TeamClimbLadder'"), "{d}");
}

/// Every pick goes through `TryPick`, which waits for a member's ladder or door action: the pick at the end
/// of `Tick1` (after `Progress` cleared the sector the team stood in) used to skip that wait and cut a leader's
/// climb short, leaving him in root motion. A member left in root motion with no climb state is put back on
/// the ground.
#[test]
fn no_pick_cuts_a_climb_short_and_a_stranded_member_is_put_back() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    let t = function_body(&m, "Tick1");
    assert_eq!(t.matches("TryPick(ti, T)").count(), 2, "{t}");
    assert!(!t.replace("TryPick(ti, T)", "").contains("Pick(ti)"), "a bare Pick in Tick1:\n{t}");
    assert!(function_body(&m, "TryPick").contains("InAction(T)"));
    let w = function_body(&m, "StrandWatch");
    assert!(w.contains("PHYS_RootMotion") && w.contains("OnLadderStates") && w.contains("search_strand_fix"), "{w}");
    assert!(w.contains("SetPhysics(PHYS_Walking)"), "{w}");
    assert!(function_body(&m, "Sample").contains("StrandWatch()"));
}

/// A team climbing a long ladder single file is not cut off by the action budget: a climb that moves restarts
/// the budget both for the pick and for the stall rule's interrupt. A member left hanging in the ladder's shaft
/// in a ladder state (which aims him at an end he cannot walk to) is put on that end (our Embassy session).
#[test]
fn a_moving_climb_restarts_the_action_budget_and_a_member_hung_in_a_ladder_state_is_put_back() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    assert!(function_body(&m, "TryPick").contains("ClimbMoving(ti, T)"));
    let p = function_body(&m, "Progress");
    assert!(p.contains("ClimbMoving(ti, T)") && p.contains("m_TActClockAt[ti] < m_fActionBudget"), "{p}");
    let c = function_body(&m, "ClimbMoving");
    assert!(c.contains("PHYS_Ladder") && c.contains("BeginClimbingLadder") && c.contains("EndClimbingLadder"), "{c}");
    let h = function_body(&m, "HangWatch");
    for want in ["ApproachLadder", "m_TargetLadder", "m_TopLadder", "m_BottomLadder", "RemoveClimber(P)", "SetPhysics(PHYS_Walking)", "search_hang_fix"] {
        assert!(h.contains(want), "HangWatch has no {want}:\n{h}");
    }
    assert!(function_body(&m, "StrandWatch").contains("HangWatch(ti, k, P, AI)"));
    // Restarts are capped at four budgets; a fresh climb's first height is not movement.
    // One clock per climb caps the restarts (ClimbMoving's own); the pick and the interrupt keep no clocks of their own.
    assert!(c.contains("m_TClimbSince[ti]") && c.contains("4.0 * default.m_fActionBudget"), "{c}");
    assert!(!p.contains("4.0 * ") && !function_body(&m, "TryPick").contains("4.0 * "), "a second cap clock");
    assert!(!m.contains("m_TBlockSince"), "the old per-wait cap clock is gone");
    for f in ["EndTeam", "Teardown"] {
        assert!(function_body(&m, f).contains("m_TClimbSince[ti] = 0.0"), "{f} leaves a spent climb clock to the next order");
    }
    assert!(c.contains("m_TClimbZ[k] = -99999.0"), "{c}");
    // Out of the climber list of the volume he approached and of the one he is on.
    assert!(h.contains("V.RemoveClimber(P)") && h.contains("R6LadderVolume(P.OnLadder).RemoveClimber(P)"), "{h}");
}

/// The strand and hang watches move only the order's members: a team not searching (one the player sent up a
/// ladder himself) is skipped, so its hung member is left alone; a search that ended in the last 30 s still counts.
#[test]
fn the_ladder_watches_leave_a_team_the_order_does_not_run_alone() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    let w = function_body(&m, "StrandWatch");
    let gate = w.find("!Watched(ti)").expect("StrandWatch skips teams the order does not run");
    let hang = w.find("HangWatch(ti, k, P, AI)").unwrap();
    let strand = w.find("search_strand_fix").unwrap();
    assert!(gate < hang && gate < strand, "the gate comes before both watches:\n{w}");
    let g = function_body(&m, "Watched");
    assert!(g.contains("m_TOn[ti] != 0") && g.contains("m_TOffAt[ti]") && g.contains("30.0"), "{g}");
    assert!(function_body(&m, "EndTeam").contains("m_TOffAt[ti] = Level.TimeSeconds"));
    // The grace is real: with no team searching, the timer still runs the watches while a team is inside it.
    let t = function_body(&m, "Timer");
    let idle = &t[t.find("TeamsOn() == 0").expect("the idle branch")..];
    let idle = &idle[..idle.find("return;").unwrap()];
    assert!(idle.contains("InGrace()") && idle.contains("StrandWatch()"), "the idle timer skips the watches:\n{idle}");
    assert!(function_body(&m, "InGrace").contains("Watched(ti)"));
}

/// A member is put at a ladder end on that end's own floor: a floor trace that falls down the shaft (over 100 uu
/// below the node) is not used; a point beside the node is, or the node itself when none has the end's floor.
#[test]
fn a_member_put_back_lands_at_the_end_not_down_the_shaft() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    let e = function_body(&m, "EndSpot");
    assert!(e.contains("FloorBelow(") && e.contains("E.Location.Z - vFloor.Z < 100.0") && e.contains("return E.Location"), "{e}");
    // Off the lip: points beside the node are tried too.
    assert!(e.contains("64.0 * vDir") && e.contains("64.0 * vSide"), "{e}");
    assert!(function_body(&m, "HangWatch").contains("EndSpot(E, P)"));
    assert!(function_body(&m, "StrandWatch").contains("EndSpot(Best, P)"));
}

/// One Search, whose ending is to hold where the team finished. `SearchHold_EX` is only an alias, so a
/// `user.ini` bind made for the old variant still works; nothing makes a team follow the player.
#[test]
fn search_has_one_ending_hold_and_search_hold_is_an_alias() {
    let c = code(CMDS);
    let run = function_body(&c, "Run");
    assert!(run.contains("N ~= \"Search_EX\" || N ~= \"SearchHold_EX\""), "the alias shares Search_EX's branch:\n{run}");
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    assert!(!m.contains("FollowTick") && !m.contains("search_follow"), "a swept team no longer falls in on the player");
    assert!(function_body(&m, "EndTeam").contains("AITeamHoldPosition()"));
}

const SEARCH: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc");

/// "Search carefully": a bind name and the go rose's Search page run it, so mouse
/// and keyboard and the pad reach it the same ways. (The LB order wheel that also offered it was
/// retired 2026-12-02; the team wheel of modern commands phase 2 takes the go rose's Search page.)
#[test]
fn search_carefully_is_a_bind_and_a_rose_entry() {
    let c = code(CMDS);
    assert!(function_body(&c, "NameAt").contains("\"SearchCareful_EX\""), "not bindable");
    assert!(function_body(&c, "Run").contains("N ~= \"SearchCareful_EX\""), "Run never dispatches it");
    let r = code(ROSE);
    assert!(function_body(&r, "ItemText").contains("\"Search Carefully\""), "no rose entry");
    assert!(function_body(&r, "FireGo").contains("\"SearchCareful_EX\""), "the rose never runs it");
}

/// The careful search sets the game's own cautious speed for the team, and gives the team its
/// speed back when its search ends, as it does the rules of engagement.
#[test]
fn a_careful_search_sets_cautious_speed_and_restores_it() {
    let s = code(SEARCH);
    let start = function_body(&s, "StartTeam");
    assert!(start.contains("m_eMovementSpeed = SPEED_Cautious"), "{start}");
    assert!(start.contains("m_TSpeed[ti] = int(T.m_eMovementSpeed)"), "the speed is not saved:\n{start}");
    let end = function_body(&s, "EndTeam");
    assert!(end.contains("SetSpeed(T, m_TSpeed[ti])"), "the speed is not restored:\n{end}");
}

/// The in-mission restart frees the controller and CA the manager held (crashes in play, Embassy and
/// Garage): the reset hook drops them, and `Get` rebinds both on every call.
#[test]
fn the_level_reset_drops_the_managers_references_and_get_rebinds_them() {
    let s = code(SEARCH);
    let reset = function_body(&s, "FirstPassReset");
    for want in ["m_CA = None", "m_PC = None", "SetTimer(0", "search_reset"] {
        assert!(reset.contains(want), "FirstPassReset lacks {want}:\n{reset}");
    }
    let get = function_body(&s, "SmartTargetSearch Get");
    assert!(get.contains("S.m_PC = CA.m_Player") && get.contains("S.m_CA = CA"), "{get}");
    assert_eq!(get.matches("S.m_PC = CA.m_Player").count(), 1, "one rebind for every path:\n{get}");
}

/// A pick starts the next action with a fresh block clock: a pick made after the previous action's budget ran
/// out left the old `m_TBlockAt`, so a later climb read as long overdue and was cut at once.
#[test]
fn a_pick_clears_the_block_clock_for_the_next_action() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    let p = function_body(&m, "Pick");
    let issued = p.find("IssueMove(ti, vFloor)").expect("Pick issues the move");
    let clear = p.find("m_TBlockAt[ti] = 0").unwrap_or_else(|| panic!("Pick keeps the old block clock:\n{p}"));
    assert!(clear < issued, "the clock is cleared with the pick, before the move:\n{p}");
}

/// The detour is a ladder state only while the member walks: a member in the detour on ladder or root-motion
/// physics is stranded (a walk does not use them), and the strand fix still puts him back.
#[test]
fn a_stranded_member_in_the_ladder_detour_is_still_put_back() {
    let m = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetSearch.uc"));
    let s = function_body(&m, "StrandWatch");
    assert!(s.contains("OnLadderStates(AI) && !LadderDetour(AI)"), "StrandWatch skips a stranded detour member:\n{s}");
}
