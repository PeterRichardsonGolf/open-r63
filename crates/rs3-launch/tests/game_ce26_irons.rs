//! Community Edition 2.6's backup iron sights: on the AKM and the Saiga 9 mm they sit on a 45 degree side
//! rail, on every gun that has them the hands stay still while it is canted, and a pistol gets none.
//! Game-gated: needs `RS3_SMART_TARGET_LAYER` (see `common/mod.rs`) and `RS3_CE26_DATA_DIR`, a player data
//! folder whose `overhaul` profile has the 2.6 layers.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rs3_launch::FrameProbe;
use rs3_launch::devenv::guest_reflect::{PropKind, Reflect};
use rs3_launch::modprofile::ModProfile;
use x86_jit::Machine;

type Vec3 = [f32; 3];

/// A gun of the player's and what is on it.
#[derive(Debug, Clone, Default, PartialEq)]
struct Gun {
    class: String,
    optic: String,
    in_hands: bool,
    sights: i32,
    sight: i32,
    /// The gun's roll in the hands.
    angle: i32,
    in_pos: bool,
    /// One eye point per sight, and the sight's still-hands entry.
    eyes: Vec<Vec3>,
    still: Vec<u32>,
    /// The roll that goes with each sight.
    canted: Vec<i32>,
    /// The optic's mesh while it is aimed through the sight; "" for its usual one.
    meshes: Vec<String>,
    /// The mesh it has now.
    mesh: String,
    /// Whether the pack hides the gun while it is aimed through the sight.
    hides: bool,
    main_at: Vec3,
    held_at: Vec3,
    hands_wait: String,
    /// Each piece: where from the sight bone, and whether it is hidden.
    front: Vec<(Vec3, bool)>,
    rear: Vec<(Vec3, bool)>,
    rail: Vec<(Vec3, bool)>,
    /// Our rail's mesh, one per gun.
    rail_mesh: String,
}

/// Both guns at the frames of a mission.
type Frames = BTreeMap<u64, Vec<Gun>>;
/// The guns of the man the player is, and how many pieces of irons and rails there are.
type Man = (Vec<Gun>, [usize; 4]);

struct Eyes<'a> {
    r: Reflect,
    m: &'a mut Machine,
}

impl Eyes<'_> {
    fn text(&mut self, o: u32, name: &str) -> String {
        let c = self.r.class_of(self.m, o).expect("a class");
        let p = self
            .r
            .find_property(self.m, c, name)
            .unwrap_or_else(|| panic!("no property {name}"));
        self.r.read(self.m, o, &p).expect("a value")
    }

    fn int(&mut self, o: u32, name: &str) -> i32 {
        self.text(o, name).parse().unwrap()
    }

    fn object(&mut self, o: u32, name: &str, index: u32) -> Option<u32> {
        let c = self.r.class_of(self.m, o)?;
        let mut p = self
            .r
            .find_property(self.m, c, name)
            .filter(|p| p.kind == PropKind::Object)?;
        p.offset += 4 * index;
        self.r.read_ref(self.m, o, &p)
    }

    /// An object's name in lower case, "" for none.
    fn name(&mut self, o: Option<u32>) -> String {
        o.and_then(|o| self.r.object_name(self.m, o))
            .unwrap_or_default()
            .to_lowercase()
    }

    fn vector(&mut self, o: u32, name: &str) -> Vec3 {
        let c = self.r.class_of(self.m, o).expect("a class");
        let at = self
            .r
            .find_struct(self.m, c, name)
            .unwrap_or_else(|| panic!("no vector {name}"));
        self.r.read_vec3(self.m, o, at).expect("a vector")
    }

    /// The array `name`, `words` 4-byte words per element.
    fn array(&mut self, o: u32, name: &str, words: u32) -> Vec<Vec<u32>> {
        let c = self.r.class_of(self.m, o).expect("a class");
        let at = o + self
            .r
            .find_array(self.m, c, name)
            .unwrap_or_else(|| panic!("no array {name}"));
        let data = self.m.mem().read_u32(at).unwrap();
        let count = self.m.mem().read_u32(at + 4).unwrap();
        let word = |i: u32| self.m.mem().read_u32(data + 4 * i).unwrap();
        (0..count)
            .map(|e| (0..words).map(|w| word(e * words + w)).collect())
            .collect()
    }

    fn live(&mut self, class: &str) -> Vec<u32> {
        let all = self.r.objects_of_class(self.m, class);
        all.into_iter()
            .filter(|&(o, c)| self.r.is_alive(self.m, o, c))
            .map(|(o, _)| o)
            .collect()
    }

    /// The pieces on the optic `g`, from the actors themselves: it does not matter who holds them.
    fn pieces(&mut self, g: u32, class: &str, mesh: Option<&str>) -> Vec<(Vec3, bool)> {
        let mut out = Vec::new();
        for a in self.live(class) {
            if self.object(a, "Owner", 0) != Some(g)
                || mesh.is_some_and(|w| !self.text(a, "StaticMesh").eq_ignore_ascii_case(w))
            {
                continue;
            }
            out.push((
                self.vector(a, "RelativeLocation"),
                self.text(a, "bHidden") == "True",
            ));
        }
        out
    }

    fn gun(&mut self, w: u32) -> Option<Gun> {
        let g = self.object(w, "m_SelectedWeaponGadget", 0)?;
        let hands = self.object(w, "m_FPHands", 0)?;
        let main = self.object(g, "m_FPMiniScopeModel", 0)?;
        let vectors = |v: Vec<Vec<u32>>| {
            v.iter()
                .map(|e| [e[0], e[1], e[2]].map(f32::from_bits))
                .collect()
        };
        let rail = self.pieces(g, "SmartTargetSideRail", None);
        let rail_mesh = self
            .live("SmartTargetSideRail")
            .into_iter()
            .find(|&a| self.object(a, "Owner", 0) == Some(g))
            .and_then(|a| self.object(a, "StaticMesh", 0));
        let sight = self.int(g, "iCurrentSight");
        Some(Gun {
            class: self.r.class_name(self.m, w)?,
            optic: self.r.class_name(self.m, g)?,
            in_hands: false,
            sights: self.int(g, "iNumberOfSights"),
            sight,
            angle: self.int(g, "iCurrentAngle"),
            in_pos: self.text(g, "bInPos") == "True" && self.text(g, "bInZoom") == "True",
            eyes: vectors(self.array(g, "vZoomedPos", 3)),
            still: self.array(g, "bNeedsAnimFix", 1).concat(),
            canted: self
                .array(g, "iCantedGoal", 1)
                .concat()
                .into_iter()
                .map(|w| w as i32)
                .collect(),
            meshes: self
                .array(g, "zoomedMesh", 1)
                .concat()
                .into_iter()
                .map(|o| self.name(Some(o)))
                .collect(),
            mesh: {
                let now = self.object(main, "StaticMesh", 0);
                self.name(now)
            },
            hides: self.array(g, "bNeedsHideModels", 1).concat()[sight as usize] != 0,
            main_at: self.vector(main, "RelativeLocation"),
            held_at: self.vector(w, "m_vPositionOffset"),
            hands_wait: self.text(hands, "m_WaitAnim1"),
            front: self.pieces(g, "GadgetModel1st", Some("iron_1st_front_sm")),
            rear: self.pieces(g, "GadgetModel1st", Some("iron_1st_rear_sm")),
            rail,
            rail_mesh: self.name(rail_mesh),
        })
    }

    /// The player's primary and his sidearm.
    fn guns(&mut self) -> Vec<Gun> {
        for p in self.live("R6Rainbow") {
            if self.text(p, "m_bIsPlayer") != "True" {
                continue;
            }
            let held = self.object(p, "EngineWeapon", 0);
            let carried: Vec<u32> = (0..2)
                .filter_map(|i| self.object(p, "m_WeaponsCarried", i))
                .collect();
            return carried
                .into_iter()
                .filter_map(|w| {
                    self.gun(w).map(|g| Gun {
                        in_hands: held == Some(w),
                        ..g
                    })
                })
                .collect();
        }
        Vec::new()
    }
}

/// A plan's weapon: its description, a bullet and the name of an optic.
type Kit<'a> = (&'a str, &'a str, &'a str);

fn plan(name: &str, rel: &str, kit: [Kit; 2]) -> PathBuf {
    common::plan_of(name, rel, |p| {
        for o in &mut p.teams[0].operatives {
            for (i, (weapon, bullet, optic)) in kit.iter().enumerate() {
                o.weapons[i] = (*weapon).into();
                o.bullets[i] = (*bullet).into();
                o.weapon_gadgets[i] = (*optic).into();
            }
        }
    })
}

/// The 2.6 layers with ours under test among them, and the profile's mod; `None` when the test is skipped.
fn pack(test: &str) -> Option<(Vec<PathBuf>, String)> {
    if let Some(why) = common::skip_reason(false) {
        common::skipped(test, &why);
        return None;
    }
    let Some(data) = std::env::var_os("RS3_CE26_DATA_DIR").map(PathBuf::from) else {
        common::skipped(
            test,
            "RS3_CE26_DATA_DIR is not set (a data folder whose overhaul profile has the 2.6 layers)",
        );
        return None;
    };
    let ours = PathBuf::from(std::env::var_os("RS3_SMART_TARGET_LAYER").expect("checked above"));
    let profile = ModProfile::load(&data, "overhaul").expect("the overhaul profile");
    let layers = profile.resolve_layers(&data).expect("its layers");
    let layers = layers
        .into_iter()
        .map(|l| {
            if l.ends_with("smart-target") {
                ours.clone()
            } else {
                l
            }
        })
        .collect();
    Some((layers, profile.mod_keyword))
}

/// Frames from a mission's first one (see [`mission`]).
const BEFORE: u64 = 0;
/// The pack puts the irons on in the frame after this one.
const CHOICE: u64 = 260;
const HIP: u64 = 380;
const MAIN: u64 = 440;
const CANTED: u64 = 520;
const MAIN_AGAIN: u64 = 840;
const PISTOL: u64 = 980;
const PISTOL_MAIN: u64 = 1040;
const PISTOL_SWITCH: u64 = 1120;
const BACK: u64 = 1270;
const THIRD: u64 = 1360;
const END: u64 = 1430;
/// The frames the first mission starts at, and the second.
const FIRST: u64 = 1800;
const SECOND: u64 = FIRST + END + 1700;

/// One mission from frame `at`: irons chosen for both guns (as the gear page does, but in the mission, so that the
/// guns can be read without them first), then the primary at the hip, through its optic, canted and through its optic
/// again, the sidearm the same way, the primary again, and a look from outside. The aim key is held; the pack goes to
/// the next sight when the secondary fire key is held for 0.2 s.
fn mission(at: u64, tag: &str) -> String {
    let set = |f: u64, what: &str| format!("{} console set optics20_d.{what}\n", at + f);
    let press = |f: u64, vk: char, held: u64| {
        format!(
            "{} key {vk:#x} down\n{} key {vk:#x} up\n",
            at + f,
            at + f + held,
            vk = u32::from(vk)
        )
    };
    let aim = |from: u64, to: u64| press(from, 'Z', to - from);
    let next_sight = |f: u64| press(f, 'V', 25);
    let shot = |f: u64, what: &str| format!("{} shot {tag}-{what}\n", at + f);
    [
        set(10, "OpticsBackupMemory PrimarySight 1"),
        set(90, "OpticsBackupMemory SecondarySight 1"),
        set(170, "OpticsBase bBackupChoiceApplied False"),
        set(CHOICE, "OpticsBase bPendingBackupChoice True"),
        shot(HIP, "hip"),
        aim(HIP + 10, MAIN_AGAIN + 10),
        shot(MAIN, "main"),
        next_sight(MAIN + 10),
        shot(CANTED, "canted"),
        next_sight(CANTED + 250),
        shot(MAIN_AGAIN, "main-again"),
        press(MAIN_AGAIN + 50, '2', 3),
        shot(PISTOL, "pistol-hip"),
        aim(PISTOL + 10, PISTOL_SWITCH + 10),
        shot(PISTOL_MAIN, "pistol-main"),
        next_sight(PISTOL_MAIN + 10),
        shot(PISTOL_SWITCH, "pistol-switch"),
        press(PISTOL_SWITCH + 50, '1', 3),
        shot(BACK, "back"),
        format!("{} console BehindView True\n", at + BACK + 10),
        shot(THIRD, "third"),
    ]
    .concat()
}

/// Two missions in one session, each with its own guns; the player's guns at the frames above, by mission.
fn play(name: &str, first: [Kit; 2], second: [Kit; 2]) -> Option<[Frames; 2]> {
    let (layers, keyword) = pack(name)?;
    common::fixed_fps(30);
    let one = plan(
        &format!("{name}-1"),
        "Garage/Terrorist Hunt/GAR_TERRORIST_ACTION.pln",
        first,
    );
    let two = plan(
        &format!("{name}-2"),
        "Banking House/Mission/BNK_MISSION.pln",
        second,
    );
    let script = format!(
        "0 map Garage game hunt plan {}\n{}{} leave\n{} map Bank plan {}\n{}{} quit\n",
        one.display(),
        mission(FIRST, "one"),
        FIRST + END,
        FIRST + END + 200,
        two.display(),
        mission(SECOND, "two"),
        SECOND + END,
    );
    let wanted: BTreeSet<u64> = [
        BEFORE,
        HIP,
        MAIN,
        CANTED,
        MAIN_AGAIN,
        PISTOL,
        PISTOL_MAIN,
        PISTOL_SWITCH,
        BACK,
        THIRD,
    ]
    .into_iter()
    .chain((CANTED..CANTED + 240).step_by(10))
    .chain(CHOICE - 5..CHOICE + 15)
    .collect();
    let seen: Arc<Mutex<[Frames; 2]>> = Arc::default();
    let out = seen.clone();
    let probe = FrameProbe::new(move |frame, m| {
        for (i, start) in [FIRST, SECOND].into_iter().enumerate() {
            let Some(f) = frame.checked_sub(start).filter(|f| wanted.contains(f)) else {
                continue;
            };
            let r = Reflect::probe(m).expect("the object table");
            let guns = Eyes { r, m: &mut *m }.guns();
            out.lock().unwrap()[i].insert(f, guns);
        }
    });
    // The pictures are for a reader; the checks need no GPU.
    let gpu = common::skip_reason(true).is_none();
    let size = if std::env::var_os("RS3_BIG_SHOTS").is_some() {
        (1920, 1080)
    } else {
        (640, 480)
    };
    let binds = [("Z", "Zoom"), ("V", "SecondaryFire")];
    let run = common::run_mod_probe_at(name, &script, gpu, size, &binds, layers, &keyword, probe);
    for l in run.lines("[SmartTarget] irons") {
        eprintln!("{l}");
    }
    let seen = seen.lock().unwrap().clone();
    for (i, m) in seen.iter().enumerate() {
        for f in [
            BEFORE,
            HIP,
            MAIN,
            CANTED,
            MAIN_AGAIN,
            PISTOL_MAIN,
            PISTOL_SWITCH,
            BACK,
            THIRD,
        ] {
            for g in m.get(&f).into_iter().flatten() {
                eprintln!("mission {} frame {f}: {g:?}", i + 1);
            }
        }
    }
    Some(seen)
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
}

/// Whether the gun is held at the eye point `eye`; the pack moves its X with the screen's shape.
fn held(gun: &Gun, eye: Vec3) -> bool {
    near([0.0, gun.held_at[1], gun.held_at[2]], [0.0, eye[1], eye[2]])
}

/// What every rifle with irons shows: one of each piece, its main optic as without them, the hands still while canted.
fn check_irons(m: &Frames, class: &str) -> Gun {
    let at = |f: u64| {
        m[&f]
            .first()
            .unwrap_or_else(|| panic!("no primary at {f}"))
            .clone()
    };
    let (before, hip, main, canted, back) = (at(BEFORE), at(HIP), at(MAIN), at(CANTED), at(BACK));
    assert_eq!(hip.class, class);
    assert_eq!(
        (
            before.sights,
            before.front.len(),
            before.rear.len(),
            before.rail.len()
        ),
        (1, 0, 0, 0),
        "{class} without irons"
    );
    assert_eq!(
        (hip.sights, hip.front.len(), hip.rear.len()),
        (2, 1, 1),
        "{class} with irons"
    );
    assert_eq!(hip.eyes.len(), 2, "{class}: an eye point per sight");
    // The main optic.
    assert!(
        near(hip.eyes[0], before.eyes[0]) && hip.main_at == before.main_at,
        "{class}: the main optic moved"
    );
    // The Saiga's class fits its main eye point again while it is aimed, by 0.025; without our layer too.
    for g in [&main, &at(MAIN_AGAIN)] {
        let same = g.eyes[0]
            .iter()
            .zip(before.eyes[0])
            .all(|(a, b)| (a - b).abs() < 0.05);
        assert!(
            g.in_pos && g.sight == 0 && g.angle == 0 && held(g, g.eyes[0]) && same,
            "{class} through the main optic: {g:?}"
        );
    }
    // Canted.
    assert!(
        canted.in_pos && canted.sight == 1 && canted.angle != 0 && held(&canted, hip.eyes[1]),
        "{class} canted: {canted:?}"
    );
    assert_eq!(
        hip.still.len(),
        2,
        "{class}: no still-hands entry for the irons"
    );
    assert_eq!(hip.still[1], 1, "{class}: the hands may sway");
    for (f, guns) in m.range(CANTED..CANTED + 240) {
        assert_eq!(
            guns[0].hands_wait, "Wait_c",
            "{class}: the hands idle at frame {f}"
        );
    }
    // After the sidearm, and from outside.
    assert!(
        back.in_hands && back.hands_wait == before.hands_wait,
        "{class} is not back with its idle hands: {back:?}"
    );
    assert_eq!(
        (&back.front, &back.rear, &back.rail),
        (&hip.front, &hip.rear, &hip.rail),
        "{class} after the sidearm"
    );
    let third = at(THIRD);
    assert_eq!(
        (&third.front, &third.rear, &third.rail),
        (&hip.front, &hip.rear, &hip.rail),
        "{class} from outside"
    );
    hip
}

fn check_side_rail(gun: &Gun, front: Vec3, rear: Vec3, eye: Vec3, mesh: &str) {
    assert!(
        near(gun.front[0].0, front),
        "{}: front {:?}",
        gun.class,
        gun.front
    );
    assert!(
        near(gun.rear[0].0, rear),
        "{}: rear {:?}",
        gun.class,
        gun.rear
    );
    assert!(near(gun.eyes[1], eye), "{}: eyes {:?}", gun.class, gun.eyes);
    // The rail's axes start where the rear sight is.
    assert_eq!(gun.rail.len(), 1, "{}: rail", gun.class);
    assert!(
        near(gun.rail[0].0, rear),
        "{}: rail {:?}",
        gun.class,
        gun.rail
    );
    assert_eq!(gun.rail_mesh, mesh, "{}: the rail's mesh", gun.class);
}

/// A pistol with irons chosen: nothing on it but for the frame in which the pack puts them on, one sight, and it
/// aims as before.
fn check_pistol(m: &Frames, class: &str) {
    let at = |f: u64| {
        m[&f]
            .get(1)
            .unwrap_or_else(|| panic!("no sidearm at {f}"))
            .clone()
    };
    let before = at(BEFORE);
    assert_eq!(before.class, class);
    let with_irons: Vec<u64> = m
        .keys()
        .copied()
        .filter(|&f| {
            let g = at(f);
            let pieces = [g.front.len(), g.rear.len(), g.rail.len()];
            (g.sights, g.sight, g.angle, pieces) != (1, 0, 0, [0; 3])
        })
        .collect();
    eprintln!("{class}: irons on it at {with_irons:?}");
    assert!(
        with_irons.len() <= 1 && with_irons.iter().all(|f| (CHOICE..CHOICE + 15).contains(f)),
        "{class}: irons on it at frames {with_irons:?}"
    );
    for &f in m.keys() {
        let g = at(f);
        assert_eq!(
            (g.main_at, g.eyes[0]),
            (before.main_at, before.eyes[0]),
            "{class} at {f}: the main sight moved"
        );
    }
    for f in [PISTOL_MAIN, PISTOL_SWITCH] {
        let g = at(f);
        assert!(
            g.in_hands && g.in_pos && held(&g, g.eyes[0]),
            "{class} does not aim at {f}: {g:?}"
        );
    }
}

#[test]
fn akm_and_saiga_have_a_side_rail_and_their_sidearms_no_irons() {
    let akm = ("R6AKM.AKMDescription", "FMJ", "EOTECHEXPS SIL");
    let saiga = (
        "R6CEGunDescriptions.CESaigaDescription",
        "FMJ",
        "EOTECHEXPS SIL",
    );
    let m1911 = ("R6CEGunDescriptions.CEM1911Description", "FMJ", "RMR");
    let deagle = ("R6CEGunDescriptions.CEDEagleDescription", "FMJ", "RMR");
    let Some([one, two]) = play("ce26-irons-rail", [akm, m1911], [saiga, deagle]) else {
        return;
    };
    check_pistol(&one, "M1911Normal");
    check_pistol(&two, "DEagleNormal");
    let gun = check_irons(&one, "AKMSilenced");
    check_side_rail(
        &gun,
        [10.0, 0.07, -0.22],
        [0.8, 0.01, -0.15],
        [5.4, -7.88, -4.02],
        "siderailakm",
    );
    let gun = check_irons(&two, "AKSUSilenced");
    check_side_rail(
        &gun,
        [8.5, 0.035, 3.2],
        [2.2, -0.06, 3.3],
        [-4.8, -13.1, -5.04],
        "siderailsaiga",
    );
}

#[test]
fn a_magnified_akm_has_the_side_rail_and_another_rifle_keeps_the_packs_places() {
    let akm = ("R6AKM.AKMDescription", "FMJ", "ACOG");
    let hk416 = ("SupplyDropSP.hDescHK416", "FMJ", "EOTECH");
    // Two pistols that say less than the M1911 and the Desert Eagle: their descriptions name irons, but the pack
    // puts none on their weapon classes, with or without our layer.
    let glock = ("Weaponspackdesc_d.gDescGlock17", "FMJ", "RMR");
    let p226 = ("Weaponspackdesc_d.pDescp226r", "FMJ", "RMR");
    let Some([one, two]) = play("ce26-irons-other", [akm, glock], [hk416, p226]) else {
        return;
    };
    let gun = check_irons(&one, "AKMNormal");
    check_side_rail(
        &gun,
        [10.0, 0.07, -0.22],
        [0.8, 0.01, -0.15],
        [5.4, -7.88, -4.02],
        "siderailakm",
    );
    // The pack hides the gun behind none of this rifle's optics; the pieces show whenever the gun does.
    for (f, guns) in one.range(HIP..) {
        let g = &guns[0];
        assert!(
            !g.hides && [&g.front, &g.rear, &g.rail].iter().all(|p| !p[0].1),
            "a piece is hidden at {f}: {g:?}"
        );
    }
    check_pistol(&one, "gNormalGlock17");
    // Not in our list: the pack's places, and no rail.
    let gun = check_irons(&two, "hNormalHK416");
    let (front, rear) = (gun.front[0].0, gun.rear[0].0);
    assert!(
        near(
            [front[0] - rear[0], front[1] - rear[1], front[2] - rear[2]],
            [10.0, 0.03, -0.15]
        ),
        "{gun:?}"
    );
    assert!(
        near(gun.eyes[1], [2.0, -8.9, -3.68]) && gun.rail.is_empty(),
        "{gun:?}"
    );
    check_pistol(&two, "pNormalp226r");
}

/// The EXPS with a flip magnifier (black and tan) has two sights of its own, so the irons are the third. The
/// magnifier folds away to where they are, so it stays in line behind them, from the first frame on, and also when the
/// aim is let go. For the main sight it folds.
#[test]
fn a_flip_magnifier_stays_out_of_the_irons_way() {
    const NAME: &str = "ce26-irons-flip";
    const BEFORE: u64 = 170;
    const SECOND: u64 = 460;
    const CANTED: u64 = 560;
    const MAIN: u64 = 660;
    const CANTED_AGAIN: u64 = 850;
    const LET_GO: u64 = 860;
    const END: u64 = 920;
    let Some((layers, keyword)) = pack(NAME) else {
        return;
    };
    common::fixed_fps(30);
    for (optic, up) in [("HHS-1", "hybrid_up"), ("HHS-1 TAN", "hybrid_tan_up")] {
        let name = format!("{NAME}-{up}");
        let plan = plan(
            &name,
            "Garage/Terrorist Hunt/GAR_TERRORIST_ACTION.pln",
            [
                ("R6AKM.AKMDescription", "FMJ", optic),
                ("R6CEGunDescriptions.CEM1911Description", "FMJ", "RMR"),
            ],
        );
        let set = |f: u64, what: &str| format!("{} console set optics20_d.{what}\n", FIRST + f);
        let press = |f: u64, vk: char, held: u64| {
            let (at, vk) = (FIRST + f, u32::from(vk));
            format!("{at} key {vk:#x} down\n{} key {vk:#x} up\n", at + held)
        };
        let mut script = [
            format!("0 map Garage game hunt plan {}\n", plan.display()),
            set(10, "OpticsBackupMemory PrimarySight 1"),
            set(90, "OpticsBase bBackupChoiceApplied False"),
            set(180, "OpticsBase bPendingBackupChoice True"),
            press(320, 'Z', LET_GO - 320),
            press(390, 'V', 25),
            press(SECOND + 10, 'V', 25),
            press(CANTED + 10, 'V', 25),
            press(MAIN + 10, 'V', 25),
            press(MAIN + 100, 'V', 25),
            format!("{} quit\n", FIRST + END + 20),
        ]
        .concat();
        // The move from the magnifier to the irons, for a reader.
        for f in SECOND + 14..SECOND + 28 {
            script += &format!("{} shot move-{}\n", FIRST + f, f - SECOND);
        }
        for (f, what) in [(CANTED, "canted"), (MAIN, "main"), (END, "hip")] {
            script += &format!("{} shot {what}\n", FIRST + f);
        }
        let seen: Arc<Mutex<Frames>> = Arc::default();
        let out = seen.clone();
        let probe = FrameProbe::new(move |frame, m| {
            let f = frame.wrapping_sub(FIRST);
            if [BEFORE, 310].contains(&f) || (SECOND..=END).contains(&f) {
                let r = Reflect::probe(m).expect("the object table");
                let guns = Eyes { r, m: &mut *m }.guns();
                out.lock().unwrap().insert(f, guns);
            }
        });
        let gpu = common::skip_reason(true).is_none();
        let binds = [("Z", "Zoom"), ("V", "SecondaryFire")];
        let size = if std::env::var_os("RS3_BIG_SHOTS").is_some() {
            (1920, 1080)
        } else {
            (640, 480)
        };
        common::run_mod_probe_at(
            &name,
            &script,
            gpu,
            size,
            &binds,
            layers.clone(),
            &keyword,
            probe,
        );
        let seen = seen.lock().unwrap().clone();
        let at = |f: u64| seen[&f][0].clone();
        for f in [BEFORE, 310, SECOND, CANTED, MAIN, CANTED_AGAIN, END] {
            eprintln!("{optic} frame {f}: {:?}", at(f));
        }
        let moved: Vec<_> = seen
            .range(SECOND + 1..)
            .map(|(f, g)| (*f, g[0].sight, g[0].angle, g[0].mesh.clone()))
            .collect();
        let mut last = None;
        for m in &moved {
            if last.replace((m.1, m.2, &m.3)) != Some((m.1, m.2, &m.3)) {
                eprintln!("{optic} from frame {}: {:?}", m.0, (m.1, m.2, &m.3));
            }
        }
        let g = at(310);
        assert_eq!(
            (g.eyes.len(), &g.still[..], &g.canted[..]),
            (3, &[0, 0, 1][..], &[0, 0, -8192][..]),
            "{optic}: an entry per sight"
        );
        assert_eq!(
            g.meshes[1..],
            [format!("{up}_zoom_1st_sm"), format!("{up}_1st_sm")],
            "{optic}: the magnifier is in front of the irons"
        );
        // The magnifier's own eye point is the pack's, and it is held there.
        let (before, second) = (at(BEFORE), at(SECOND));
        for g in [&g, &second] {
            assert!(
                near(g.eyes[1], before.eyes[1]),
                "{optic}: the magnifier's eye point moved: {:?}, was {:?}",
                g.eyes,
                before.eyes
            );
        }
        assert!(
            second.in_pos
                && second.sight == 1
                && second.angle == 0
                && held(&second, before.eyes[1]),
            "{optic} through the magnifier: {second:?}"
        );
        let canted = at(CANTED);
        assert!(
            canted.in_pos
                && canted.sight == 2
                && canted.angle == -8192
                && held(&canted, [5.4, -7.88, -4.02]),
            "{optic} canted: {canted:?}"
        );
        let folded: Vec<_> = moved
            .iter()
            .filter(|(_, sight, _, mesh)| *sight == 2 && *mesh != format!("{up}_1st_sm"))
            .collect();
        assert!(
            folded.is_empty(),
            "{optic}: the magnifier flips on the way to the irons: {folded:?}"
        );
        // The way back: to the main sight with the magnifier folded, and off the irons with it in line.
        let main = at(MAIN);
        assert!(
            main.in_pos && main.sight == 0 && main.angle == 0 && held(&main, before.eyes[0]),
            "{optic} main again: {main:?}"
        );
        let down = format!("{}_1st_sm", up.replace("up", "down"));
        let in_line: Vec<_> = moved
            .iter()
            .filter(|(f, sight, _, mesh)| *f > CANTED && *sight == 0 && *mesh != down)
            .collect();
        assert!(
            in_line.is_empty(),
            "{optic}: the magnifier is in front of the main sight: {in_line:?}"
        );
        let (again, end) = (at(CANTED_AGAIN), at(END));
        assert!(
            again.in_pos && again.sight == 2 && !end.in_pos,
            "{optic}: the aim is not let go on the irons: {again:?}, {end:?}"
        );
    }
}

/// The player goes on as another man and comes back: the first man's gun has all its pieces or none, and none is
/// left in the level without its gun.
#[test]
fn no_piece_stays_behind_when_the_player_goes_on_as_another_man() {
    const NAME: &str = "ce26-irons-member";
    let Some((layers, keyword)) = pack(NAME) else {
        return;
    };
    common::fixed_fps(30);
    let akm = ("R6AKM.AKMDescription", "FMJ", "HHS-1");
    let plan = plan(
        NAME,
        "Garage/Terrorist Hunt/GAR_TERRORIST_ACTION.pln",
        [
            akm,
            ("R6CEGunDescriptions.CEM1911Description", "FMJ", "RMR"),
        ],
    );
    let set = |f: u64, what: &str| format!("{} console set optics20_d.{what}\n", FIRST + f);
    let script = [
        format!("0 map Garage game hunt plan {}\n", plan.display()),
        set(10, "OpticsBackupMemory PrimarySight 1"),
        set(90, "OpticsBase bBackupChoiceApplied False"),
        set(180, "OpticsBase bPendingBackupChoice True"),
        format!(
            "{} console NextMember\n{} console PreviousMember\n{} quit\n",
            FIRST + 320,
            FIRST + 500,
            FIRST + 700
        ),
    ]
    .concat();
    let looks = [FIRST + 310, FIRST + 480, FIRST + 690];
    let seen: Arc<Mutex<Vec<Man>>> = Arc::default();
    let out = seen.clone();
    let probe = FrameProbe::new(move |frame, m| {
        if looks.contains(&frame) {
            let r = Reflect::probe(m).expect("the object table");
            let mut e = Eyes { r, m: &mut *m };
            let all = e.live("GadgetModel1st");
            let meshes: Vec<String> = all.into_iter().map(|a| e.text(a, "StaticMesh")).collect();
            let [front, rear] = ["iron_1st_front_sm", "iron_1st_rear_sm"]
                .map(|w| meshes.iter().filter(|n| n.eq_ignore_ascii_case(w)).count());
            let guns = e.guns();
            let on_guns = [
                guns.iter().map(|g| g.front.len()).sum(),
                guns.iter().map(|g| g.rear.len()).sum(),
            ];
            out.lock()
                .unwrap()
                .push((guns, [front, rear, on_guns[0], on_guns[1]]));
        }
    });
    let run = common::run_mod_probe(NAME, &script, false, layers, &keyword, probe);
    for l in run.lines("[SmartTarget] irons") {
        eprintln!("{l}");
    }
    let seen = seen.lock().unwrap().clone();
    eprintln!("{seen:#?}");
    let [first, other, back] = &seen[..] else {
        panic!("not three looks")
    };
    assert_eq!(
        (
            first.0[0].front.len(),
            first.0[0].rear.len(),
            first.0[0].rail.len()
        ),
        (1, 1, 1),
        "the first man's rifle"
    );
    assert!(other.0[0].in_hands, "no other man");
    for (guns, [front, rear, on_front, on_rear]) in [other, back] {
        assert_eq!(
            (front, rear),
            (on_front, on_rear),
            "sights without a gun of the player's"
        );
        let g = &guns[0];
        assert!(
            g.front.len() == g.rear.len() && g.rear.len() == g.rail.len(),
            "half a set of irons: {g:?}"
        );
    }
}

/// Another pack with the same optics package, but without the backup sights of 2.6: the actor goes away.
#[test]
fn an_older_pack_keeps_its_guns_as_they_are() {
    const NAME: &str = "ce26-irons-older";
    if let Some(why) = common::skip_reason(false) {
        return common::skipped(NAME, &why);
    }
    let Some((layers, keyword)) = common::overhaul_layers() else {
        return common::skipped(NAME, "RS3_OVERHAUL_DATA is not set");
    };
    common::fixed_fps(30);
    let actors: Arc<Mutex<Option<usize>>> = Arc::default();
    let out = actors.clone();
    let probe = FrameProbe::new(move |frame, m| {
        if frame == 1900 {
            let r = Reflect::probe(m).expect("the object table");
            *out.lock().unwrap() = Some(Eyes { r, m: &mut *m }.live("SmartTargetIrons").len());
        }
    });
    let run = common::run_mod_probe(
        NAME,
        "0 map Garage\n1910 quit\n",
        false,
        layers,
        &keyword,
        probe,
    );
    assert!(
        !run.lines("[SmartTarget] actor started").is_empty(),
        "our layer did not start"
    );
    let told = run.lines("[SmartTarget] irons");
    assert!(told.is_empty(), "{told:?}");
    assert_eq!(*actors.lock().unwrap(), Some(0), "the actor stays");
}

/// The gear page's sight panel as it stands.
#[derive(Debug, Clone, Default)]
struct Panel {
    open: bool,
    weapon: String,
    height: f32,
    /// Off, irons, red dot: shown, selected, top.
    rows: [(bool, bool, f32); 3],
}

impl Eyes<'_> {
    fn number(&mut self, o: u32, name: &str) -> f32 {
        self.text(o, name).parse().unwrap()
    }

    fn panel(&mut self) -> Panel {
        for p in self.live("CantedPanel") {
            let Some(button) = self.object(p, "Button", 0) else {
                continue;
            };
            if self.text(button, "Secondary") != "True" || self.text(p, "bWindowVisible") != "True"
            {
                continue;
            }
            let gear = self.object(button, "Gear", 0).expect("the gear page");
            let mut rows = [(false, false, 0.0); 3];
            for (i, row) in rows.iter_mut().enumerate() {
                let w = self.object(p, "Choices", i as u32).expect("a row");
                *row = (
                    self.text(w, "bWindowVisible") == "True",
                    self.text(w, "Selected") == "True",
                    self.number(w, "WinTop"),
                );
            }
            return Panel {
                open: true,
                weapon: self.text(gear, "m_OpSecondaryWeaponDesc"),
                height: self.number(p, "WinHeight"),
                rows,
            };
        }
        Panel::default()
    }
}

/// The gear page's frames, for a pistol, a machine pistol of the pack (the Saiga 9 mm), the pistol again, and the
/// machine pistol in another level, after leaving with the pistol's panel open.
const PANELS: [u64; 4] = [1000, 1200, 1400, 3860];

#[test]
fn the_sight_panel_offers_irons_for_a_machine_pistol_but_not_for_a_pistol() {
    const NAME: &str = "ce26-irons-menu";
    let Some((layers, keyword)) = pack(NAME) else {
        return;
    };
    common::fixed_fps(30);
    let plan = common::plan_of(
        NAME,
        "Garage/Terrorist Hunt/GAR_TERRORIST_ACTION.pln",
        |p| {
            for (i, o) in p.teams[0].operatives.iter_mut().enumerate() {
                let (weapon, optic) = if i == 0 {
                    ("R6CEGunDescriptions.CEM1911Description", "RMR")
                } else {
                    (
                        "R6CEGunDescriptions.CESaigaMachineDescription",
                        "EOTECHEXPS",
                    )
                };
                o.weapons[1] = weapon.into();
                o.bullets[1] = "FMJ".into();
                o.weapon_gadgets[1] = optic.into();
            }
        },
    );
    let script = include_str!("scripts/ce26_irons_menu.txt")
        .replace("GARAGE_PLAN", &plan.display().to_string());
    let seen: Arc<Mutex<Vec<Panel>>> = Arc::default();
    let out = seen.clone();
    let probe = FrameProbe::new(move |frame, m| {
        if PANELS.contains(&frame) {
            let r = Reflect::probe(m).expect("the object table");
            let p = Eyes { r, m: &mut *m }.panel();
            out.lock().unwrap().push(p);
        }
    });
    let gpu = common::skip_reason(true).is_none();
    let run = common::run_mod_probe(NAME, &script, gpu, layers, &keyword, probe);
    for l in run.lines("[SmartTarget] irons") {
        eprintln!("{l}");
    }
    let seen = seen.lock().unwrap().clone();
    eprintln!("{seen:#?}");
    let [pistol, saiga, again, later] = &seen[..] else {
        panic!("not four looks at the panel")
    };
    assert!(
        pistol.open && saiga.open && again.open && later.open,
        "the panel is not open"
    );
    for p in [pistol, again] {
        assert_eq!(p.weapon, "CEM1911Description");
        assert_eq!(
            p.rows.map(|r| r.0),
            [true, false, true],
            "irons offered for a pistol"
        );
        assert_eq!(
            (p.rows[2].2, p.height),
            (75.0, 117.0),
            "a gap in the pistol's panel"
        );
    }
    for p in [saiga, later] {
        assert_eq!(p.weapon, "CESaigaMachineDescription");
        assert_eq!(p.rows.map(|r| r.0), [true; 3], "the machine pistol's rows");
        assert_eq!(
            (p.rows[2].2, p.height),
            (106.0, 148.0),
            "the machine pistol's panel"
        );
    }
    // Irons were chosen for the machine pistol: they are not on the pistol, and its panel says so.
    assert_eq!(
        again.rows.map(|r| r.1),
        [true, true, false],
        "the pistol's selected row"
    );
}
