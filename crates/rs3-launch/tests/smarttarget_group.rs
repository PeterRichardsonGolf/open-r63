//! Group select: pick as many operators as a command needs, of any team. LB on an operator toggles it in the
//! mod's own list; an LB order (move, or stack at a door) goes to every selected operator, each
//! walking by itself and holding; normal team orders stay as they are.
//!
//! These are structure checks of the mod's source; what the group and its commands DO is checked in
//! real missions by `game_smart_cmds.rs` and `game_smart_tags.rs`. The bytecode check reads a compiled
//! package named by `RS3_SMARTTARGET_PKG` (built with `mods-src/smart-target/build.sh`); without it
//! it prints a `SKIPPED:` line (`RS3_REQUIRE_SMARTTARGET=1` makes that a failure).

use std::path::PathBuf;

use ue_package::Package;

const CA: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCA.uc");
const ADV: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetAdv.uc");
const CMDS: &str = include_str!("../../../mods-src/smart-target/Classes/SmartTargetCmds.uc");

/// The source with `//` comments cut.
fn code(src: &str) -> String {
    src.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n")
}

/// The text of a function up to its closing brace in column 0, comments cut.
fn body(src: &str, name: &str) -> String {
    let c = code(src);
    let start = ["", "bool ", "string ", "int ", "vector ", "R6RainbowAI ", "R6IORotatingDoor ", "Actor ", "rotator ", "float ", "static function bool "]
        .iter()
        .find_map(|ty| c.find(&format!("function {ty}{name}(")))
        .unwrap_or_else(|| panic!("no function {name}"));
    let rest = &c[start..];
    rest[..rest.find("\n}").expect("function end")].to_string()
}

#[test]
fn lb_on_an_operator_toggles_it_in_the_mods_group() {
    let cmd = body(CA, "SmartCommandNow");
    assert!(cmd.contains("GroupToggle("), "the Rainbow pick must toggle in the group:\n{cmd}");
    assert!(cmd.contains("TagTarget("), "a terrorist is tagged (with the team's cap):\n{cmd}");
    assert!(body(CA, "TagTarget").contains("SnipersTag("), "a tag still goes to the snipers through the mod's own command");
    assert!(!cmd.contains("SmartTargetAdv"), "the group does not depend on Twi's console:\n{cmd}");
    let toggle = body(CA, "GroupToggle");
    assert!(toggle.contains("m_Group"), "{toggle}");
    assert!(toggle.contains("log(\"[SmartTarget] group"), "every pick and drop is logged:\n{toggle}");
    assert!(toggle.contains("m_vAimEye") && toggle.contains("m_vAimDir") && toggle.contains("m_AimHitActor"), "the ray is logged:\n{toggle}");
}

/// After an order the group is "sent": the next new pick starts a fresh group, so our flow
/// (two to one door, then the third to another) does not send all three to the second door.
#[test]
fn a_pick_after_an_order_starts_a_new_group() {
    let toggle = body(CA, "GroupToggle");
    assert!(toggle.contains("m_bGroupSent && m_bNewPickRestarts"), "{toggle}");
    assert!(toggle.contains("m_Group.Length = 0"), "{toggle}");
    assert!(body(CA, "GroupStackAt").contains("m_bGroupSent = true"));
    assert!(body(CA, "GroupMoveTo").contains("m_bGroupSent = true"));
    assert!(body(CA, "GroupClear").contains("m_bGroupSent = false"));
    assert!(CA.contains("m_bNewPickRestarts=true"), "on by default");
}

/// Twi's console, if a profile still has it, neither feeds nor clears the group: the mod does not read or
/// write its selection, it only turns its icon off.
#[test]
fn the_group_is_the_mods_own_and_twis_console_only_loses_its_icon() {
    assert!(!code(ADV).contains("selAI"), "the mod no longer mirrors into Twi's selection");
    assert!(!code(CA).contains("selAI") && !code(CA).contains("SelText("), "and does not read it");
    assert!(code(ADV).contains("\"NoHUDOverlays\""), "Twi's own icon is switched off");
    let sync = body(CA, "GroupSync");
    assert!(sync.contains("IsAlive()"), "dead operators leave the group:\n{sync}");
    assert!(!sync.contains("GroupClear("), "nothing outside clears the group:\n{sync}");
}

#[test]
fn a_group_order_sends_each_member_alone_and_never_a_team_order() {
    let stack = body(CA, "GroupStackAt");
    let send = body(CA, "GroupSend");
    for (what, text) in [("GroupStackAt", &stack), ("GroupSend", &send), ("GroupMoveTo", &body(CA, "GroupMoveTo"))] {
        assert!(!text.contains("TeamActionRequest"), "{what} must not give a team order:\n{text}");
        assert!(!text.contains("MoveTeamTo"), "{what} must not give a team order:\n{text}");
    }
    assert!(!code(CA).contains("\"MoveOut_EX\""), "no run of Twi's MoveOut_EX");
    assert!(send.contains("GotoState('HoldPosition')"), "{send}");
    assert!(send.contains("FindPathToTargetLocation("), "{send}");
    assert!(send.contains("SetNoiseFocus("), "the group covers the door:\n{send}");
    assert!(stack.contains("StackPointFor(") && stack.contains("FloorBelow("), "{stack}");
    assert!(stack.contains("log(\"[SmartTarget] group"), "who goes where is logged:\n{stack}");
}

/// Fix 8: a spot that `FindSpot` cannot place falls back to the order's base point.
#[test]
fn group_send_checks_find_spot_and_falls_back_to_the_base_point() {
    let send = body(CA, "GroupSend");
    assert!(send.contains("bSpot = R.FindSpot("), "the result is read:\n{send}");
    assert!(send.contains("if (!bSpot)") && send.contains("vBase"), "the base point is the fallback:\n{send}");
}

/// Fix 3: every team in the group is held (once per order) before any member is sent.
#[test]
fn every_represented_team_is_held_before_a_group_leaves_it() {
    let hold = body(CA, "HoldMembers");
    assert!(hold.contains("TeamIsSeparatedFromLead(true)"), "{hold}");
    assert!(hold.contains("m_bTeamIsHoldingPosition = true"), "{hold}");
    assert!(hold.contains("NextState"), "{hold}");
    let teams = body(CA, "GroupHoldTeams");
    assert!(teams.contains("m_HeldTeams") && teams.contains("HoldTeam("), "per team, not one timestamp:\n{teams}");
    assert!(body(CA, "GroupSend").contains("GroupHoldTeams("), "sending holds the teams first");
    assert!(!code(CA).contains("m_fGroupHeldAt"), "the single shared stamp is gone");
}

/// Fix 4: a group never turns an object order into a whole-team order.
#[test]
fn an_object_order_with_a_group_is_refused_not_sent_to_the_team() {
    let cmd = body(CA, "SmartCommandNow");
    let at = cmd.find("Q.aQueryTarget != None && Q.aQueryTarget != m_Player").expect("the object branch");
    let branch = &cmd[at..];
    let team = branch.find("TeamActionRequest(Q)").expect("the ungrouped team order");
    let refuse = branch.find("GroupActive()").expect("the group check");
    assert!(refuse < team, "the group check comes before the team order:\n{branch}");
    assert!(branch[refuse..team].contains("return;") && branch[refuse..team].contains("refused"), "{branch}");
}

#[test]
fn smart_command_routes_by_group_and_leaves_the_ungrouped_path_alone() {
    let cmd = body(CA, "SmartCommandNow");
    // The door branch is DoorTap (shared with the command list's Stack & Check since 2026-12-03).
    let tap = body(CA, "DoorTap");
    assert!(cmd.contains("DoorTap(Q, D, bFast)"), "the door tap:\n{cmd}");
    assert!(tap.contains("GroupDoorTap(D)") && body(CA, "GroupDoorTap").contains("GroupCheck(D, true)"), "a door with a group goes to the group:\n{tap}");
    assert!(cmd.contains("GroupMoveTo("), "a floor with a group goes to the group:\n{cmd}");
    assert!(tap.contains("StackAt(Q, D, true)"), "no group: the team stacks and checks for traps:\n{tap}");
    assert!(cmd.contains("TeamActionRequest(Q)"), "{cmd}");
    assert!(cmd.contains("RegroupOnMe()"), "{cmd}");
}

/// The game calls a door open from 90 degrees on and its default order there is Close: the door the team is going in by
/// is looked for before anything else, but not for a selected group, whose tap is its own.
#[test]
fn a_tap_at_the_door_of_a_running_entry_comes_before_the_open_and_closed_split() {
    let cmd = body(CA, "SmartCommandNow");
    let running = cmd.find("!GroupActive() && GoingIn(D)").expect("the running entry");
    assert!(running < cmd.find("D.m_bIsDoorClosed").unwrap() && running < cmd.find("TeamActionRequest(Q)").unwrap(), "{cmd}");
}

/// No game run makes the runner refuse a check, so its caption is checked here.
#[test]
fn a_refused_check_is_captioned() {
    let stack = body(CA, "StackAt");
    let refused = &stack[stack.find("log(\"[Cmd] refused:\" @ sWhy)").expect("the refusal")..];
    assert!(refused.contains("CaptionOrder(") && refused.contains("sWhy"), "{stack}");
}

#[test]
fn group_orders_are_standalone_only_and_need_no_other_console() {
    let on = body(CA, "GroupActive");
    assert!(on.contains("NM_Standalone") && on.contains("m_Group.Length"), "{on}");
    assert!(!on.contains("SmartTargetAdv"), "no console check: {on}");
}

/// Fix 2: the actor pick is on the player's own view ray, like the smart point; a Rainbow hit only by the
/// collision cylinder is not a pick; the pad's tap sample is used when the command comes a window later.
#[test]
fn the_pick_uses_the_view_ray_rejects_cylinder_only_hits_and_honours_the_tap_sample() {
    let a = body(CA, "ActorAhead");
    assert!(!a.contains("m_Player.Rotation"), "not the controller's rotation:\n{a}");
    assert!(a.contains("AimRot()") && a.contains("NearBody("), "{a}");
    assert!(body(CA, "AimRot").contains("GetViewRotation()"), "the pawn's view rotation");
    assert!(body(CA, "AimRot").contains("m_rSnapView"), "the snapshot when a command runs on it");
    let near = body(CA, "NearBody");
    assert!(near.contains("BodyPoint(") && near.contains("m_fBodyRadius"), "{near}");
    let cmd = body(CA, "SmartCommand");
    assert!(cmd.contains("m_bSnapActive") && cmd.contains("m_fSnapMax"), "{cmd}");
    assert!(body(CA, "TakeAimSnapshot").contains("m_SnapActor = ActorAhead()"));
    assert!(body(CA, "KeyEvent").contains("\"SmartAim\"") && body(CA, "KeyEvent").contains("TakeAimSnapshot("));
}

/// Cover aims at the end of the ray when it hits nothing, never at the world origin.
#[test]
fn cover_uses_the_ray_end_on_a_miss() {
    let c = body(CA, "CoverPoint");
    assert!(c.contains("if (A == None)") && c.contains("return vEnd;"), "{c}");
    let cover = body(CMDS, "Cover");
    assert!(cover.contains("CoverPoint()"), "{cover}");
}

/// Every command of Twi's manual exists under his name and is dispatched by the mod.
#[test]
fn every_command_of_twis_manual_is_there() {
    let run = body(CMDS, "Run");
    for c in [
        "Action_EX", "MoveOut_EX", "Cover_EX", "Hold_EX", "SelectTeam_EX", "NextMember_EX", "PreviousMember_EX",
        "NextTeam_EX", "PreviousTeam_EX", "SnipersTag_EX", "SnipersFree_EX", "NoHUD_EX", "Debug_EX",
    ] {
        assert!(run.contains(&format!("\"{c}\"")), "{c} is not dispatched:\n{run}");
    }
    assert!(body(CA, "KeyEvent").contains("KeyCommand("), "a key bound to one of the names runs it");
}

/// The compiled package carries the group functions and the calls they depend on.
#[test]
fn the_group_bytecode_is_in_the_package() {
    let Some(path) = std::env::var_os("RS3_SMARTTARGET_PKG").map(PathBuf::from) else {
        if std::env::var("RS3_REQUIRE_SMARTTARGET").as_deref() == Ok("1") {
            panic!("RS3_REQUIRE_SMARTTARGET=1 but RS3_SMARTTARGET_PKG is not set");
        }
        eprintln!("SKIPPED: the_group_bytecode_is_in_the_package: RS3_SMARTTARGET_PKG is not set (build with mods-src/smart-target/build.sh)");
        return;
    };
    let pkg = Package::open(&path).expect("open the compiled SmartTarget.u");
    for name in ["GroupToggle", "GroupStackAt", "GroupMoveTo", "GroupSend", "GroupHoldTeams", "NearBody", "FindPathToTargetLocation", "SetNoiseFocus", "SnipersFree", "SelectTeam"] {
        assert!(pkg.names.iter().any(|e| e.name.eq_ignore_ascii_case(name)), "SmartTarget.u never mentions {name}");
    }
    assert!(pkg.find_export("GroupStackAt").is_some(), "no GroupStackAt function export");
    assert!(pkg.find_export("SmartTargetCmds").is_some(), "the commands class is in the package");
}

/// "Door ahead" counts only doors on the player's own floor. Penthouse: door centres sit 288 uu apart
/// storey to storey (99, 387, 675, 963 ...), and a door's centre is within 30 uu of the centre height of a
/// pawn standing at it (door 675, pawn 646; roof door 1191, pawn 1221). The tolerance is 120 uu: under
/// half a storey (144), over the 30 of a standing pawn plus stair and landing steps.
#[test]
fn door_ahead_ignores_doors_on_other_floors() {
    let d = body(CA, "DoorAhead");
    assert!(d.contains("m_fDoorFloorTol"), "{d}");
    assert!(d.contains("Abs(D.m_vVisibleCenter.Z - m_Player.m_pawn.Location.Z)"), "{d}");
    assert!(CA.contains("m_fDoorFloorTol=120.0"), "the tolerance default");
}

/// A second LB tap at the door a group is stacked on opens and enters with that group alone: the
/// nearest member opens the door (the pawn's own door action), then each member walks in by itself.
/// It must never touch the team-wide entry state (`m_Door`, `m_bEntryInProgress`, which ECT's slot-based
/// roles read) or give a team order; the whole-team second tap has its own order.
#[test]
fn a_second_tap_at_a_group_door_breaches_with_the_group_only() {
    let b = body(CA, "GroupBreach");
    assert!(b.contains("ServerPerformDoorAction("), "the front member opens the door:\\n{b}");
    assert!(b.contains("log(\"[SmartTarget] group: breach"), "{b}");
    let e = body(CA, "GroupEnter");
    assert!(e.contains("GroupSend("), "{e}");
    for (what, t) in [("GroupBreach", &b), ("GroupEnter", &e)] {
        for bad in ["TeamActionRequest", "m_bEntryInProgress", "m_Door =", "RainbowIsInFrontOfAClosedDoor", "MoveTeamTo"] {
            assert!(!t.contains(bad), "{what} must not use {bad}:
{t}");
        }
    }
    let tap = body(CA, "GroupDoorTap");
    assert!(tap.contains("GroupBreach("), "{tap}");
    assert!(body(CA, "PostRender").contains("GroupBreachTick("), "the entry is timed from PostRender");
    // The team's own second tap is Ease Open & Clear, never the stock Open & Clear.
    let st = body(CA, "DoorTap");
    assert!(st.contains("EaseClearOrder(") && !st.contains("CA_OpenAndClear"), "{st}");
}

/// A group's first tap stacks and scans the door for traps, as a team's does. A tap that finds no scan of this door
/// by this group, because it is still to come or was dropped, does the scan and nothing else: nobody opens a door
/// that was not looked at.
#[test]
fn a_group_never_goes_in_before_the_trap_scan() {
    let tap = body(CA, "GroupDoorTap");
    let asked = tap.find("m_GroupScanDoor != D").expect("the tap asks for a scan that is done");
    let scan = tap.find("GroupLook(D)").expect("the tap does the scan");
    let trap = tap.find("DoorHasTrap(D)").expect("the trap check");
    assert!(tap.contains("m_GroupCheckDoor == D") && asked < scan && scan < trap, "{tap}");
    assert!(tap[scan..trap].contains("return;") && trap < tap.find("GroupBreach(").unwrap(), "{tap}");
    // Only a scan that was done counts, for the group and the order it was done in.
    assert!(body(CA, "GroupLook").contains("m_GroupScanDoor = D"));
    assert!(!body(CA, "GroupCheckDrop").contains("m_GroupScanDoor"));
    for name in ["GroupStackAt", "GroupToggle", "GroupClear"] {
        assert!(body(CA, name).contains("m_GroupScanDoor = None"), "{name}");
    }
}

/// Where the team cannot stand at a door, a stack or a check of it is refused. The game's default order for a shut
/// door opens it.
#[test]
fn a_stack_or_a_check_never_becomes_a_door_order() {
    let stack = body(CA, "CmdStack");
    assert!(!stack.contains("TeamActionRequest(") && stack.contains("No stack point"), "{stack}");
    let check = body(CA, "StackAt");
    assert!(!check.contains("TeamActionRequest("), "{check}");
    let refused = check.find("StackPointFor(").expect("asked before the order");
    assert!(refused < check.find("BreachCancel(").unwrap() && refused < check.find("CmdStack(").unwrap(), "{check}");
}

/// The list's checks with operators picked must never open the door or send them in: that is the tap's second step.
#[test]
fn a_check_with_a_group_never_opens_the_door() {
    let order = body(CA, "CheckOrder");
    assert!(order.contains("GroupCheck(") && !order.contains("GroupDoorTap("), "{order}");
    for name in ["GroupCheck", "GroupCheckTick", "GroupLook"] {
        let t = body(CA, name);
        for bad in ["ServerPerformDoorAction", "GroupBreach(", "GroupEnter(", "GroupDoorTap("] {
            assert!(!t.contains(bad), "{name} must not use {bad}:
{t}");
        }
    }
}

/// Play report (Embassy, group of 3, LB at a hallway carpet): "No target" three times. The group
/// move had its own crosshair trace (`CrosshairFloor`, bTraceActors false, `Rotation`) apart from
/// the normal smart move's point finder. One source of truth for where LB aims: the group move
/// takes `ResolvePoint`, the same finder `RefreshSmart` uses for the ungrouped order.
#[test]
fn the_group_move_uses_the_normal_smart_point_finder() {
    let mv = body(CA, "GroupMoveTo");
    assert!(mv.contains("ResolvePoint("), "the group move must use the one point finder:\n{mv}");
    assert!(!code(CA).contains("CrosshairFloor"), "no second crosshair trace may remain");
    assert!(body(CA, "RefreshSmart").contains("ResolvePoint("), "the normal path still uses it");
}

/// Play report: the selection tags were tiny, dim and easy to miss. They scale with the screen
/// height like the rest of the HUD, sit on a dark backing and carry the team colour edge.
#[test]
fn group_tags_are_big_and_backed() {
    let t = format!("{}\n{}", body(CA, "TagRect"), body(CA, "DrawTag"));
    assert!(t.contains("SmartTargetLayout'.static.Scale(C)"), "scale with screen height:\n{t}");
    assert!(body(CA, "DrawTag").contains("GroupBox(") && body(CA, "GroupBox").contains("DrawTile("), "a dark backing is a tile");
    assert!(body(CA, "DrawGroupMarks").contains("GetTeamColor()"), "team colour edge");
}

/// The digit is drawn with the box helper the HUD text uses, in the HUD text ladder's font for the screen's
/// height (SmartTargetText, the mod's text scales with the screen), measured and drawn in
/// the same font. The 22/36pt fonts once dropped digits in play;
/// game_smart_tags checks every digit's pixels at 1920x1080, where the ladder gives 36pt.
#[test]
fn the_tag_digit_uses_the_hud_text_ladder() {
    let ladder = "C.Font = TextFont(class'SmartTargetText'.static.Pick(C.SizeY));";
    let d = body(CA, "DrawTag");
    assert!(d.contains(ladder) && d.contains("DrawTextCenteredInBox("), "{d}");
    assert!(body(CA, "TagRect").contains(ladder), "the box is measured in the font it is drawn in");
    assert!(!code(CA).contains("DynamicLoadObject(sName"), "no run-time font load by name");
}

/// The ring of dots at the feet is gone (review); the tag anchors on the head bone plus a margin.
#[test]
fn group_tags_have_no_foot_ring_and_anchor_just_above_the_head() {
    let marks = body(CA, "DrawGroupMarks");
    for bad in ["rRing", "fDot", "vFeet", "CollisionRadius", "j < 12", "5461", "for (j"] {
        assert!(!marks.contains(bad), "{bad} in DrawGroupMarks:\n{marks}");
    }
    let a = body(CA, "GroupHeadPoint");
    assert!(a.contains("GetBoneCoords('R6 Head'") && a.contains("CollisionHeight") && a.contains("m_fTagMargin"), "{a}");
    assert!(body(CA, "TagRect").contains("GroupHeadPoint("), "the tag uses the anchor");
}

/// Fix 1: a tag shows when ANY of head, chest or pelvis is visible (not one raised head point and the
/// origin), and the final box is clipped to the screen (not just the anchor).
#[test]
fn group_tags_use_several_body_points_and_clip_the_box() {
    let v = body(CA, "BodyVisible");
    assert!(v.contains("FastTrace(") && v.contains("BodyPoint("), "{v}");
    let t = body(CA, "TagRect");
    assert!(t.contains("BodyVisible("), "the visibility gate is the body, not the head anchor:\n{t}");
    assert!(t.contains("FClamp("), "the box is pushed back on screen:\n{t}");
    assert!(t.contains("X + bw < 0.0") || t.contains("Y + bh < 0.0"), "a box wholly off the screen is dropped:\n{t}");
    let bp = body(CA, "BodyPoint");
    assert!(bp.contains("'R6 Head'") && bp.contains("'R6 Spine1'") && bp.contains("'R6 Pelvis'"), "{bp}");
}

/// A tag must not hide the player's own weapon: a tag whose box lands on the first-person weapon (the
/// lower right) is drawn see-through.
#[test]
fn group_tags_stay_off_the_players_weapon() {
    let marks = body(CA, "DrawGroupMarks");
    assert!(marks.contains("m_fWeaponZoneX") && marks.contains("m_fWeaponZoneY") && marks.contains("fAlpha"), "{marks}");
    assert!(CA.contains("m_fWeaponZoneX=") && CA.contains("m_fWeaponZoneY="), "defaults");
}

/// `Canvas.GetScreenCoordinate`'s BOOL result flips between frames for points well inside the screen, so
/// the tag uses the coordinates and its own checks.
#[test]
fn group_tags_do_not_trust_the_screen_coordinate_flag() {
    let t = body(CA, "TagRect");
    assert!(t.contains("GetScreenCoordinate("), "{t}");
    assert!(!t.contains("if (!C.GetScreenCoordinate") && !t.contains("= C.GetScreenCoordinate"), "{t}");
}
