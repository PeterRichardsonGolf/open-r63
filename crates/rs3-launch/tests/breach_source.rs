//! Source checks for the breach orders (review fixes, 2026-12-03): every way a team order reaches the stock rose
//! or the go codes stops a running breach first, and a finished order releases the members it drove.

use std::path::PathBuf;

fn src(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Classes").join(name);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The body of `function <name>(` (any return type, static or not) up to the next top-level `}`.
fn body<'a>(s: &'a str, name: &str) -> &'a str {
    let pat = format!(" {name}(");
    let mut off = 0;
    let at = s
        .lines()
        .find_map(|l| {
            let here = off;
            off += l.len() + 1;
            (l.starts_with("function ") || l.starts_with("static function ")).then_some(()).filter(|_| l.contains(&pat)).map(|_| here)
        })
        .unwrap_or_else(|| panic!("no function {name}"));
    let rest = &s[at..];
    let end = rest.find("\n}\n").unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn the_rose_clicks_cancel_a_running_breach_before_the_order() {
    let ca = src("SmartTargetCA.uc");
    for f in ["ItemClicked", "ItemRightClicked"] {
        let b = body(&ca, f);
        let cancel = b.find("BreachCancel").unwrap_or_else(|| panic!("{f} does not cancel a breach:\n{b}"));
        let order = b.find("Super.").unwrap_or_else(|| panic!("{f} does not run the stock click:\n{b}"));
        assert!(cancel < order, "{f} cancels after the order:\n{b}");
    }
}

#[test]
fn the_go_codes_cancel_a_breach_and_zulu_is_noted() {
    let go = src("SmartTargetGoRose.uc");
    let b = body(&go, "FireGo");
    assert!(b.contains("BreachCancel"), "FireGo does not cancel a breach:\n{b}");
    assert!(b.contains("BreachZulu"), "FireGo does not note a Zulu:\n{b}");
}

#[test]
fn finish_releases_the_members() {
    let br = src("SmartTargetBreach.uc");
    assert!(body(&br, "Finish").contains("Release("), "Finish does not release the members");
}

/// The command list's FAST marker is drawn only while Fast is armed.
#[test]
fn the_list_header_draws_fast_only_while_armed() {
    let list = src("SmartTargetCmdList.uc");
    // The cascade draws its text through SmartTargetCascadeArt.Text.
    let at = list.find("Text(C, \"FAST\"").expect("the list draws FAST");
    let before = &list[..at];
    let guard = before.rfind("if (m_bFast)").expect("a guard on m_bFast");
    assert!(at - guard < 400, "the FAST draw is not inside the m_bFast guard");
}

/// Audit R1: an order's pulse and hand signal come from the order text, before the caption setting and the team
/// prefix; the door orders caption through it.
#[test]
fn order_captions_ring_the_raw_order() {
    let ca = src("SmartTargetCA.uc");
    let b = body(&ca, "CaptionOrder");
    let ring = b.find("RingPad(sRing)").expect("CaptionOrder rings the order");
    let gate = b.find("bCaptions").expect("the caption setting");
    assert!(ring < gate, "the pulse depends on the caption setting:\n{b}");
    let d = body(&ca, "DoorStockOrder");
    assert!(d.contains("CaptionOrder(") && !d.contains("Caption(TeamCaption("), "door orders still ring the prefixed caption:\n{d}");
}

/// Audit R2: Search takes its teams from a running breach.
#[test]
fn search_cancels_a_breach_on_its_teams() {
    assert!(body(&src("SmartTargetSearch.uc"), "Order").contains("BreachCancel("), "Search.Order does not cancel a breach");
}

/// Audit I1: the throw never dereferences a thrower without an AI controller.
#[test]
fn the_throw_needs_an_ai_thrower() {
    let kit = src("SmartTargetDoorKit.uc");
    let b = body(&kit, "AimThrow");
    let guard = b.find("AI == None").expect("AimThrow checks the AI");
    let aim = b.find("FindGrenadeDirectionToHitActor").expect("the aim");
    assert!(guard < aim, "{b}");
    assert!(body(&src("SmartTargetBreach.uc"), "BeginThrow").contains("m_Thrower.m_bIsPlayer"), "BeginThrow keeps a thrower the player took over");
}

/// Audit I2: a door gone mid-order ends the order through Finish (release, go code), not silently.
#[test]
fn a_gone_door_ends_through_finish() {
    let br = src("SmartTargetBreach.uc");
    let b = body(&br, "Tick");
    assert!(b.contains("Finish(\"cancelled:door_gone\")"), "{b}");
}

/// Item 12 (12-03): the defusal bit is read off every local interaction by class name (no compile dependency on the
/// CE pack's R6WireDefusal), before the visible filter.
#[test]
fn the_mask_sets_the_defusal_bit_by_the_panels_class_name() {
    let inst = src("SmartTargetInstaller.uc");
    let b = body(&inst, "UpdateMask");
    let bit = b.find("DefusePanelBit(It.Class.Name, It.GetPropertyText(\"Record\"))").unwrap_or_else(|| panic!("{b}"));
    let vis = b.find("!It.bVisible").unwrap_or_else(|| panic!("{b}"));
    assert!(bit < vis, "the panel is skipped when not visible:\n{b}");
    assert!(b.contains("m = m | 8192"), "{b}");
    let d = body(&inst, "DefusePanelBit");
    assert!(d.contains("'WireDefusalPanel'") && d.contains("return 8192"), "{d}");
    let all = std::fs::read_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Classes")).unwrap();
    for f in all.flatten() {
        let t = std::fs::read_to_string(f.path()).unwrap();
        let code = t.lines().any(|l| !l.trim_start().starts_with("//") && l.contains("R6WireDefusal"));
        assert!(!code, "{}: a compile dependency on R6WireDefusal", f.path().display());
    }
}

/// The TEAM page's Hold (and its release) is a team order: it stops that team's breach first.
#[test]
fn team_hold_cancels_breaches() {
    let orders = src("SmartTargetTeamOrders.uc");
    let b = body(&orders, "Hold");
    assert!(b.contains("BreachCancel"), "the TEAM Hold does not cancel a breach:\n{b}");
    let f = body(&orders, "Fire");
    assert!(f.contains("BreachCancel"), "Regroup does not cancel the player's team's breach:\n{f}");
}

/// Final review 2 (12-04). I1: every later order, a stack and a team switch drop a pending Close. I3: Select Team
/// and group orders end the taken team's breach. M1: the list lets the Shift release go on. M2: Fast never forces Run (fast_source.rs). I2: the pad's defusal legend is drawn with bit 8192 and the pad in use.
#[test]
fn final_review_2_cancels_releases_and_legend() {
    let ca = src("SmartTargetCA.uc");
    assert!(body(&ca, "CancelCheck").contains("CloseJobCancel("), "CancelCheck keeps the Close job");
    assert!(body(&ca, "CmdStack").contains("CloseJobCancel("), "a stack keeps the Close job");
    assert!(body(&ca, "CloseJobTick").contains("m_Player.m_TeamManager != m_CloseTeam"), "a team switch keeps the Close job");
    assert!(body(&ca, "BreachCancel").contains("CloseJobCancel("), "a team taken keeps its Close job");
    assert!(body(&ca, "GroupHoldTeams").contains("BreachCancel(T, \"group\")"), "a group order keeps the team's breach");
    let cmds = src("SmartTargetCmds.uc");
    let sel = body(&cmds, "SelectTeam");
    let c = sel.find("BreachCancel(T, \"select\")").unwrap_or_else(|| panic!("SelectTeam keeps the breach:\n{sel}"));
    assert!(c < sel.find("AITeamFollowPlanning").unwrap(), "{sel}");
    let list = src("SmartTargetCmdList.uc");
    let at = list.find("if (eKey == IK_Shift)").unwrap();
    let shift = &list[at..at + 400];
    assert!(shift.contains("if (eAction != IST_Press)\n                return false;"), "the Shift release is eaten:\n{shift}");
    // (M2, Fast v1: Fast no longer touches the player's Run at all: fast_source.rs.)
    let post = body(&ca, "PostRender");
    assert!(post.contains("DrawDefuseLegend(C)"), "no defusal legend");
    let leg = body(&ca, "DrawDefuseLegend");
    assert!(leg.contains("m_bPadHint") && leg.contains("DefusePanelUp()"), "{leg}");
    assert!(body(&ca, "DefusePanelUp").contains("& 8192"), "the legend is not keyed on bit 8192");
}

/// The TEAM page's Zulu notes each ticked team's breach (as the stock Zulu notes all), and the stock Zulu
/// key releases the TEAM lines queued on Zulu.
#[test]
fn team_zulu_notes_breaches() {
    let orders = src("SmartTargetTeamOrders.uc");
    let z = body(&orders, "Zulu");
    assert!(z.contains("BreachZuluTeam"), "the TEAM Zulu does not note the breach:\n{z}");
    let ca = src("SmartTargetCA.uc");
    let w = body(&ca, "BreachKeyWatch");
    assert!(w.contains("ZuluStock"), "the stock Zulu key does not release the queued lines:\n{w}");
}

#[test]
fn our_zones_never_name_the_pack() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Classes");
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let s = std::fs::read_to_string(e.path()).unwrap();
        assert!(!s.contains("SupplyDropSP."), "{} names the pack's package", e.path().display());
        for (i, l) in s.lines().enumerate() {
            let code = l.split("//").next().unwrap_or("");
            if code.contains("SDDoorActor") {
                assert!(code.contains("'SDDoorActor'"), "{}:{}: SDDoorActor not as a name literal: {l}", e.path().display(), i + 1);
            }
        }
    }
    let z = src("SmartTargetDoorZones.uc");
    assert!(body(&z, "RemovePackParts").contains("IsA('SDDoorActor')"), "the pack's parts are found by class name");
}

/// Play report 2026-12-05: the breaching shotgun's kit picture was the stock "no item" X before the first
/// mission of a session. No script of ours runs before a mission, so the picture has to be the package's own default (our own art,
/// imported into the package),
/// and nothing may set it at run time (a setter would hide a missing default in every in-mission test).
#[test]
fn the_kit_picture_is_the_packages_default() {
    let d = src("SmartTargetDescBreachGun.uc");
    let props = &d[d.find("defaultproperties").expect("defaultproperties")..];
    assert!(props.contains("m_2DMenuTexture=Texture'SmartTarget.KitBreachGun'"), "no picture in the defaults:\n{props}");
    assert!(props.contains("m_2dMenuRegion=(X=0,Y=4,W=64,H=56)"), "no item-box region in the defaults:\n{props}");
    // The SDK compiler asserts loading the 1.60 menu texture package (UTexture::Serialize, an uninitialised flag),
    // depending on the rest of the package: no class may name it.
    let dir0 = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Classes");
    for e in std::fs::read_dir(&dir0).unwrap() {
        let p = e.unwrap().path();
        let t = std::fs::read_to_string(&p).unwrap();
        assert!(t.lines().filter(|l| !l.trim_start().starts_with("//")).all(|l| !l.contains("Texture'R6TextureMenuEquipment.")), "{} names a 1.60 menu texture", p.display());
    }
    let art = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Textures/KitBreachGun.dds");
    assert!(art.is_file(), "no kit picture {}", art.display());
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target/Classes");
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        let t = std::fs::read_to_string(&p).unwrap();
        for l in t.lines().filter(|l| !l.trim_start().starts_with("//")) {
            let set = l.replace(' ', "");
            assert!(!(set.contains("m_2DMenuTexture=") && !l.trim_start().starts_with("m_2DMenuTexture=")), "{} sets the picture at run time: `{l}`", p.display());
        }
    }
}

/// Review M4: a lock already gone before the order (the player shot the latch, or the door was never locked) is no
/// reason to fail when the shooter finds no line: the next man pulls. The no-line branch of ShotTick must accept a
/// door that is not locked, not only a lock this order broke.
#[test]
fn no_line_on_a_door_whose_lock_is_gone_pulls() {
    let b = src("SmartTargetBreach.uc");
    let t = body(&b, "ShotTick");
    let at = t.find("failed:no_line").unwrap_or_else(|| panic!("no failed:no_line in ShotTick"));
    let branch = &t[t[..at].rfind("Now() - m_fNoLineAt > 8.0").expect("the 8 s no-line branch")..at];
    assert!(branch.contains("!D.m_bIsDoorLocked") && branch.contains("BeginPull"), "the no-line branch does not pull an unlocked door:\n{branch}");
}

/// Fix pass 4 (our black box): a texture smaller than 256 x 256 (a 64 x 64 DDS, any TGA here) imports with no
/// data (TEXF_NODATA), which D3DDrv maps to D3DFMT_UNKNOWN: a zero-filled texture, a solid black decal. The hole art is
/// a 256 x 256 DXT5 DDS like the wheel's, and the import line names it.
#[test]
fn the_door_hole_art_is_a_256_dxt5_dds() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods-src/smart-target");
    let b = std::fs::read(root.join("Textures/DoorHole.dds")).unwrap_or_else(|e| panic!("DoorHole.dds: {e}"));
    assert_eq!(&b[0..4], b"DDS ", "not a DDS");
    let (h, w) = (u32::from_le_bytes(b[12..16].try_into().unwrap()), u32::from_le_bytes(b[16..20].try_into().unwrap()));
    assert!(w >= 256 && h >= 256, "{w} x {h}: under 256 x 256 the importer gives a texture with no data");
    assert_eq!(&b[84..88], b"DXT5", "not DXT5");
    assert!(!root.join("Textures/DoorHole.tga").exists(), "the TGA is still there");
    let hole = src("SmartTargetDoorHole.uc");
    assert!(hole.contains("DoorHole.dds MIPS=Off") && !hole.contains("DoorHole.tga"), "the import line");
}

/// Fix pass 4: the 45 s / 50 s budgets were for the hinge list decision 12 removed; the shot step is back to 25 s and
/// the act step to 40 s.
#[test]
fn the_shot_and_act_timeouts_are_back_to_25_and_40() {
    let b = src("SmartTargetBreach.uc");
    assert!(body(&b, "StepBudget").contains("case S_ACT: return 40.0;"));
    let shot = body(&b, "ShotTick");
    assert!(shot.contains("Now() - m_fStepAt > 25.0") && !shot.contains("> 45.0"), "ShotTick:\n{shot}");
}

/// Fix pass 4: ReleaseOne does not queue group 1 over the group GunBack chose, and GunBack's already-away path
/// queues the weapon he is changing to as a backstop.
#[test]
fn release_keeps_gunbacks_choice_and_the_already_path_has_a_backstop() {
    let b = src("SmartTargetBreach.uc");
    let rel = body(&b, "ReleaseOne");
    assert!(rel.contains("m_GunBackFor != R && ("), "ReleaseOne:\n{rel}");
    let gb = body(&b, "GunBack");
    let at = gb.find("already=1").expect("the already path");
    assert!(gb[..at].contains("CA.SwitchWhenFree(R, W.m_InventoryGroup)"), "no backstop before the already line:\n{gb}");
}

/// Fix pass 4: the indicator measures the reach to the part's place as the rule does (Hit: Z.Location, the 12 uu
/// side offset included), and the per-frame query reads the cached door index instead of scanning for it.
#[test]
fn the_indicator_reach_is_the_rules_and_the_query_does_not_scan() {
    let z = src("SmartTargetDoorZones.uc");
    let q = body(&z, "ZoneUnderAim");
    let part = q.find("PartPos(").expect("PartPos in the query");
    let reach = q.find(">= 220.0").expect("the reach check");
    assert!(part < reach, "the reach is checked before the part's place is known:\n{q}");
    assert!(!q.contains("Index("), "the query scans for the door index:\n{q}");
    assert!(body(&z, "RefreshNear").contains("m_NearIdx"), "RefreshNear does not cache the index");
}

/// Every order the mod sees ends a Defuse Trap that waits for the player, in one place: the door and breach orders come
/// to it through CancelCheck, the Action key's team order before it goes out.
#[test]
fn every_order_ends_a_defuse_trap_that_waits() {
    let ca = src("SmartTargetCA.uc");
    assert!(body(&ca, "BreachCancel").contains("EndTrapWait(T, sWhy)"));
    assert!(body(&ca, "CancelCheck").contains("BreachCancel(m_Player.m_TeamManager, sWhy)"));
    for f in ["DoorStockOrder", "BreachOrder", "CmdStack"] {
        assert!(body(&ca, f).contains("CancelCheck("), "{f}");
    }
    assert!(body(&ca, "HoldMembers").contains("EndTrapWait(T, \"hold\")"));
    let tap = body(&ca, "PerformCircumstantialAction");
    let cancel = tap.find("if (ePerformer == CACTION_Team)\n        BreachCancel(").unwrap_or_else(|| panic!("{tap}"));
    assert!(cancel < tap.find("Super.PerformCircumstantialAction").unwrap(), "{tap}");
    let cmds = src("SmartTargetCmds.uc");
    for f in ["Hold", "SnipersPost"] {
        assert!(body(&cmds, f).contains("CA.EndTrapWait(AI.m_TeamManager, "), "{f}");
    }
    // A dead player, or none, is not a player who stepped out.
    let gone = body(&ca, "TrapWaitReplaced");
    assert!(gone.contains("m_Player.m_pawn == None || !m_Player.m_pawn.IsAlive()"), "{gone}");
    let tick = body(&ca, "TrapWaitTick");
    assert!(tick.find("TrapWaitReplaced()").unwrap() < tick.find("InDoorway(").unwrap(), "{tick}");
}
