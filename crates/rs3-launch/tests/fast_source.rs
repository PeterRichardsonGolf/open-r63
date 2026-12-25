//! Fast orders, source checks (no game). The ECT patch overrides the one function
//! every AI movement call passes through, behind its own switch, and the SmartTarget side never touches the player's Run.

const CA: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCA.uc");
const LIST: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCmdList.uc");
const ECT_FIX: &str = include_str!("../../../mods-src/ect-fix/Classes/ECTFixAI.uc");

/// The source's code with its comments cut.
fn code(s: &str) -> String {
    s.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// The text of `function ... <name>(` up to the closing brace in column 0.
fn body(src: &str, name: &str) -> String {
    let pat = format!(" {name}(");
    let at = src
        .lines()
        .scan(0usize, |off, l| {
            let here = *off;
            *off += l.len() + 1;
            Some((here, l))
        })
        .find(|(_, l)| (l.starts_with("function ") || l.starts_with("event ") || l.starts_with("static function ")) && l.contains(&pat))
        .unwrap_or_else(|| panic!("no function {name}"))
        .0;
    let rest = &src[at..];
    rest[..rest.find("\n}\n").unwrap_or(rest.len())].to_string()
}

#[test]
fn ectfix_overrides_the_movement_setter_behind_its_switches() {
    let c = code(ECT_FIX);
    assert!(c.contains("var config bool  bFixFast;"), "no bFixFast switch");
    for v in ["m_iFastGen", "m_iFastPromoted", "m_iFastExLadder", "m_iFastExWounded", "m_iFastExAction", "m_iFastExAiming", "m_iFastExProne"] {
        assert!(c.contains(&format!("var int    {v};")), "no {v}");
    }
    let f = body(&c, "R6SetMovement");
    assert!(f.contains("function R6SetMovement(R6Pawn.eMovementPace ePace)"), "{f}");
    assert!(f.contains("!bEnabled || !bFixFast || m_iFastGen == 0"), "the override is not gated: {f}");
    assert!(f.contains("Super.R6SetMovement(ePace)"), "an untokened call does not fall back to the inherited one: {f}");
    assert!(body(&c, "SuperPace").contains("Super.R6SetMovement("), "no inherited call for a promoted pace");
}

/// A pace is set at the start of a leg and lasts the leg: a move begun in an action must be promoted when the action ends.
#[test]
fn a_walk_begun_in_an_action_is_promoted_when_it_ends() {
    let c = code(ECT_FIX);
    assert!(body(&c, "Tick").contains("FastRefresh();"), "the tick does not refresh the pace");
    let f = body(&c, "FastRefresh");
    assert!(f.contains("FastExemptNow() != 0") && f.contains("SuperPace(iOut + 1)") && f.contains("m_iFastGen == 0"), "{f}");
}

#[test]
fn the_pace_table_is_the_specs() {
    let c = code(ECT_FIX);
    // walk (4) and crouch-walk (2) go up one; every other pace and every exempt move keeps its pace.
    let f = body(&c, "FastPaceOut");
    assert!(f.contains("iExempt != 0") && f.contains("ePace == 4 || ePace == 2") && f.contains("ePace + 1"), "{f}");
    let e = body(&c, "FastExemptNow");
    assert!(!e.contains("m_bPlayingComAnimation"), "the hand signal an order starts with is not an action: {e}");
    for flag in ["m_bIsClimbingLadder", "m_eHealth", "m_bInteractingWithDevice", "m_bReloadingWeapon", "m_bChangingWeapon", "m_bAimingWeaponAtEnemy", "m_bIsFiringState"] {
        assert!(e.contains(flag), "the exemptions do not read {flag}: {e}");
    }
    // The charge placement's legs keep their walk: the stock state re-checks a 30-unit arrival after each leg and
    // backs off 60 units when it misses; at a run each leg stopped short and the loop drifted away (2026-12-08).
    assert!(e.contains("'PlaceBreachingCharge'"), "the charge placement's legs are promoted: {e}");
}

#[test]
fn the_player_run_is_no_longer_touched_by_fast() {
    let ca = code(CA);
    for gone in ["FastForce", "m_bFastHeld", "m_fFastUntil", "SetRunToTarget", "m_bPlayerRun = 1"] {
        assert!(!ca.contains(gone), "the old Run mechanism is still in SmartTargetCA: {gone}");
    }
    assert!(!code(LIST).contains("FastArm"), "the list still arms the old mechanism");
}

#[test]
fn every_order_route_makes_the_token_before_it_dispatches() {
    let list = code(LIST);
    let fire = body(&list, "FireLine");
    for (route, call) in [("breach", "CA.BreachOrder("), ("stack_check", "CA.StackCheckOrder("), ("door", "CA.DoorOrder("), ("move", "CA.TeamPick(")] {
        let at = fire.find(&format!("FastBegin(m_Player.m_TeamManager, \"{route}\"")).unwrap_or_else(|| panic!("no {route} token in FireLine"));
        let dispatch = fire.find(call).unwrap();
        // A breach order's gate may refuse (the old order and its token stay), so its token follows a started runner.
        assert!(if route == "breach" { at > dispatch } else { at < dispatch }, "the {route} token is on the wrong side of the dispatch");
    }
    assert!(!fire.contains("\"Move\""), "the list still tests the label for Move");
    let ca = code(CA);
    let tap = body(&ca, "SmartCommandNow");
    assert!(tap.contains("bFast = m_Player.m_bPlayerRun != 0;"), "the tap does not read the Run input");
    // A door tap: the first is the check's token (route tap), the second a breach order's, made once its runner started.
    let door = body(&ca, "DoorTap");
    assert!(tap.contains("DoorTap(Q, D, bFast)"));
    assert!(door.find("FastBegin(m_Player.m_TeamManager, \"tap\", bFast)").unwrap() < door.find("StackAt(Q, D, true)").unwrap(), "{door}");
    let second = body(&ca, "EaseClearOrder");
    assert!(second.find("BreachOrder(").unwrap() < second.find("FastBegin(m_Player.m_TeamManager, \"breach\", bFast)").unwrap(), "{second}");
    for (route, call) in [("tap_order", "TeamActionRequest(Q)"), ("tap_move", "TeamActionRequest(Q)"), ("tap_fall_in", "RegroupOnMe()")] {
        let at = tap.find(&format!("FastBegin(m_Player.m_TeamManager, \"{route}")).unwrap_or_else(|| panic!("no {route} token in SmartCommandNow"));
        assert!(at < tap[at..].find(call).map_or(usize::MAX, |i| i + at), "{route}");
    }
    let breach = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetBreach.uc"));
    assert!(body(&breach, "Finish").contains("CA.FastOrderOver(T, sOutcome)"), "the runner's Finish does not end the token");
}

/// Review C1: an order given by a route with no token of its own must end the team's token, or a later Search or
/// regroup would be promoted to a run until the idle rule.
#[test]
fn routes_without_a_token_end_the_old_one() {
    let ca = code(CA);
    for f in ["DoorOrder", "TeamPick", "BreachCancel"] {
        assert!(body(&ca, f).contains("FastDrop("), "{f} does not end the team's Fast token");
    }
    assert!(body(&ca, "BreachOrder").contains("FastDrop(T)"), "a started breach order does not end the old token");
    assert!(body(&code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetTeamOrders.uc")), "Fire").contains("FastDropAll()"));
    let cmds = code(include_str!("../../../mods-src/smart-target/Classes/SmartTargetCmds.uc"));
    assert!(body(&cmds, "Search").contains("FastDropAll()") && body(&cmds, "SearchCareful").contains("FastDropAll()"));
    // Review I1: the raw Run input (AlwaysRun sets bRun without a key).
    assert!(body(&ca, "SmartCommandNow").contains("m_Player.m_bPlayerRun != 0"));
}

const FAST: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetFast.uc");

/// A token's run share counts only the Fast legs, and the lead is the same pawn
/// as before. A sample of a member whose move is exempt right now (ladder, wounded, an action such as the charge
/// placement, aiming, prone) counts toward picking the lead (all his moving samples) but not toward the share (his
/// non-exempt samples only). ECTFixAI publishes that exemption every frame and SmartTargetFast reads it per sample.
#[test]
fn the_run_share_counts_only_the_fast_legs() {
    let c = code(ECT_FIX);
    assert!(c.contains("var int    m_iFastExNow;") || c.contains("var int m_iFastExNow;"), "ECTFixAI does not publish the exemption of the moment");
    let r = body(&c, "FastRefresh");
    assert!(r.contains("m_iFastExNow = FastExemptNow()"), "the exemption of the moment is not refreshed every frame: {r}");
    let f = code(FAST);
    let t = body(&f, "Tick");
    let moving = t.find("m_iMove[iSlot * 4 + i]++").unwrap_or_else(|| panic!("no moving count: {t}"));
    let read = t.find("GetPropertyText(\"m_iFastExNow\")").unwrap_or_else(|| panic!("the share does not read the exemption: {t}"));
    let fast = t.find("m_iFast[iSlot * 4 + i]++").unwrap_or_else(|| panic!("no count of Fast-leg samples: {t}"));
    assert!(moving < read && read < fast, "every moving sample picks the lead; only a non-exempt one counts for the share: {t}");
}

/// R11: the lead is picked by all his moving samples (an exempt-heavy carrier stays the lead); the share is his runs
/// over his Fast-leg samples; the end line names him.
#[test]
fn an_exempt_heavy_carrier_stays_the_lead() {
    let e = body(&code(FAST), "End");
    assert!(e.contains("m_iMove[iSlot * 4 + i] > m_iMove[iSlot * 4 + iLead]"), "the lead is not picked by all his moving samples: {e}");
    assert!(e.contains("float(m_iRun[iSlot * 4 + iLead]) / float(m_iFast[iSlot * 4 + iLead])"), "the share is not over the lead's Fast-leg samples: {e}");
    assert!(e.contains("\"lead=\"") && e.contains("\"lead_fast=\""), "the end line does not name the lead and his Fast-leg samples: {e}");
}
