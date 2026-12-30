//! The order list closes for a terrorist's bullet that flies past the player, and for no other: the game keeps every bullet
//! where it hit, and the ones that were never fired as well. Game-gated.

mod common;

/// The bullet is there at frame 1539, and the key opens the list one frame later. At 1600 (three seconds later) it closes it, if it
/// is still up.
fn run(name: &str, bullet: &str) -> Option<common::Run> {
    if let Some(why) = common::skip_reason(false) {
        common::skipped(name, &why);
        return None;
    }
    common::fixed_fps(20);
    let script = "10 map Bank plan Banking House/Mission/BNK_MISSION.pln\n1490 key 0x61 down\n1493 key 0x61 up\n\
                  1539 key 0x62 down\n1540 key 0x65 down\n1542 key 0x62 up\n1543 key 0x65 up\n1600 key 0x65 down\n1603 key 0x65 up\n1620 quit\n";
    let binds = [("NumPad1", "CmdZoneSafe_EX"), ("NumPad2", bullet), ("NumPad5", "SmartTeamRose")];
    Some(common::run_with(name, script, false, (640, 480), &binds))
}

/// The lines about the list: first the bullet, then the open.
fn list<'a>(r: &'a common::Run, bullet: &str) -> Vec<&'a str> {
    let all: Vec<&str> = r.log.lines().filter(|l| ["[BulletTest]", "[Cmd] list open ", "[Cmd] list close", "closed by contact"].iter().any(|k| l.contains(k))).collect();
    let text = all.join("\n");
    eprintln!("{text}");
    assert!(all.first().is_some_and(|l| l.contains(bullet) && l.contains(" his=True")), "{text}");
    // As near as the list looks for bullets: 300 units.
    let dist = all[0].split(" dist=").nth(1).and_then(|d| d.split(' ').next()?.parse::<u32>().ok());
    assert!(dist.is_some_and(|d| d < 300), "{text}");
    assert!(all.get(1).is_some_and(|l| l.contains("[Cmd] list open ")), "{text}");
    all
}

fn stays_open(name: &str, bullet: &str, is: &str) {
    let Some(r) = run(name, bullet) else { return };
    let l = list(&r, is);
    assert!(!l.iter().any(|l| l.contains("closed by contact")), "{}", l.join("\n"));
    assert_eq!(l.iter().filter(|l| l.contains("[Cmd] list close")).count(), 1, "the key closes it:\n{}", l.join("\n"));
}

#[test]
fn a_bullet_that_has_hit_leaves_the_list_open() {
    stays_open("list-bullet-spent", "CmdBulletSpent_EX", " physics=0 deactivated=True");
}

#[test]
fn a_bullet_that_was_never_fired_leaves_the_list_open() {
    stays_open("list-bullet-pool", "CmdBulletPool_EX", " physics=0 deactivated=False");
}

#[test]
fn a_bullet_in_the_air_closes_the_list() {
    let Some(r) = run("list-bullet-live", "CmdBulletLive_EX") else { return };
    let l = list(&r, " physics=6 deactivated=False");
    assert!(l.get(2).is_some_and(|l| l.contains("closed by contact: bullet")), "{}", l.join("\n"));
}

/// A grenade is a bullet to the game too. It does not fly as one (physics 6) but falls (physics 2), and its fuse burns while it
/// lies there.
#[test]
fn a_terrorists_grenade_closes_the_list() {
    let Some(r) = run("list-bullet-grenade", "CmdBulletGrenade_EX") else { return };
    let l = list(&r, " physics=2 deactivated=False");
    assert!(l.get(2).is_some_and(|l| l.contains("closed by contact: bullet")), "{}", l.join("\n"));
}
