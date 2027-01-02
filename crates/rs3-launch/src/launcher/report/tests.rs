use super::*;
use clean::plain;
use computer::Platform;

const RUN: &str = "20261231-062027-4711";
/// The engine's first line in its log. Without it a log is not known to be whole.
const FIRST: &str = "Log: Log file open, 12/31/26 06:20:28\n";
/// The last number that Steam can give to an account.
const ACCOUNT: u64 = 76_561_202_255_233_023;

fn strings(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| s.to_string()).collect()
}

fn linux() -> Known {
    Known {
        homes: strings(&["/homes/sam"]),
        users: strings(&["sam", "Samuel Foxworth"]),
        computers: strings(&["foxhole.lan"]),
        players: strings(&["Red_Vixen", "Jo"]),
        data: strings(&["/homes/sam/.local/share/rs3"]),
        game: strings(&["/mnt/Sam's disk/Steam/Rainbow Six 3 Gold"]),
    }
}

fn windows() -> Known {
    Known {
        homes: strings(&[r"D:\People\Sam Foxworth"]),
        users: strings(&["Sam Foxworth"]),
        computers: strings(&["DESKTOP-9QX7ZED"]),
        players: strings(&["Zoë Vixen"]),
        data: strings(&[r"D:\People\Sam Foxworth\AppData\Roaming\rs3"]),
        game: strings(&[r"E:\Steam\Rainbow Six 3 Gold"]),
    }
}

/// Made-up addresses, home folders and account numbers are written with (at), (tilde) and
/// (account) here: searches of the repository for real ones must find nothing.
fn shapes(text: &str) -> String {
    text.replace("(at)", "@").replace("(tilde)", "~").replace("(account)", &ACCOUNT.to_string())
}

#[track_caller]
fn check(known: &Known, cases: &[(&str, &str)]) {
    let p = Private::new(known);
    for (said, want) in cases {
        let said = &shapes(said);
        assert_eq!(p.text(said).as_deref(), Some(*want), "of {said:?}");
    }
}

#[test]
fn folders_go_on_linux() {
    check(
        &linux(),
        &[
            ("nothing personal, 3/4 done and/or not", "nothing personal, 3/4 done and/or not"),
            ("/homes/sam/.local/share/rs3/mods/ECT/System/A.u: gone", "<data>/mods/ECT/System/A.u: gone"),
            ("<home>/.local/share/rs3/settings.toml: full", "<data>/settings.toml: full"),
            ("read /mnt/Sam's disk/Steam/Rainbow Six 3 Gold/system/Core.dll", "read <game>/system/Core.dll"),
            ("/mnt/sam's DISK/steam//rainbow six 3 gold/Maps", "<game>/Maps"),
            ("in /homes/sam", "in <home>"),
            ("/homes/sam/Anna and Tom/pics/x.tga: gone", "<folder>/x.tga: gone"),
            ("cannot read /srv/Anna Smith/My Map.rsm: no", "cannot read <folder>/<file>.rsm: no"),
            ("cannot read /srv/Anna Smith", "cannot read <folder>"),
            ("\"/srv/Anna: Smith/x\" and more", "\"<folder>\" and more"),
            ("copy /srv/anna/a.u /srv/tom/b.u now", "copy <folder>/a.u <folder>/b.u now"),
            ("--data=/srv/anna/b.ini", "--data=<folder>/<file>.ini"),
            ("(tilde)/Anna/x.dll (tilde)tom/y.dll", "<folder>/x.dll <folder>/y.dll"),
            ("file:///srv/An%20na/x.mod", "file:<folder>/x.mod"),
            ("/srv/anna/notes.txt", "<folder>"),
            ("<home>/Games/Anna/x.u", "<folder>/x.u"),
            ("/run/media/tom/Disk/x.u", "<folder>/x.u"),
            ("../Save/Profiles/Tom.ini", "../Save/<file>.ini"),
            ("<data>/overlay/SAVE/Plan/Tom's best.pln", "<data>/overlay/SAVE/<file>.pln"),
            (
                "panicked at /srv/build/anna/crates/rs3-launch/src/lib.rs:12:5:",
                "panicked at <folder>/crates/rs3-launch/src/lib.rs:12:5:",
            ),
            (
                "at /srv/anna/.cargo/registry/src/index.example-1/wgpu-27.0.1/src/a.rs:7",
                "at <folder>/wgpu-27.0.1/src/a.rs:7",
            ),
            ("https://github.com/x/y/issues?q=tom done", "https://github.com/x/y/issues done"),
            ("https://tom:word(at)example.org/x", "https://<address>"),
        ],
    );
}

#[test]
fn folders_go_on_windows() {
    check(
        &windows(),
        &[
            (r"D:\People\Sam Foxworth\AppData\Roaming\rs3\launcher.log", r"<data>\launcher.log"),
            (r"d:/people/SAM FOXWORTH/appdata/roaming/rs3/x", r"<data>/x"),
            (r#""D:\\People\\Sam Foxworth\\AppData\\Roaming\\rs3\\mods""#, r#""<data>\\mods""#),
            (r"D:\People\SAMFOX~1\AppData\Local\Temp\a.dll: gone", r"<folder>/a.dll: gone"),
            (r"D:\People\Anna\x y\z.u", r"<folder>/z.u"),
            (r"\\?\D:\People\Anna\z.u", r"<folder>/z.u"),
            (r"\??\D:\People\Anna\z.u", r"<folder>/z.u"),
            (r"\\TOWER\Anna\z.u", r"<folder>/z.u"),
            (r"\\?\UNC\TOWER\Anna\z.u", r"<folder>/z.u"),
            (r"//TOWER/Anna/z.u", r"<folder>/z.u"),
            (r"E:\Steam\Rainbow Six 3 Gold\Maps\Embassy.rsm", r"<game>\Maps\Embassy.rsm"),
            (r"Init: Base directory: C:\RS3\system\", r"Init: Base directory: <game>\system\"),
            (r"\People\Anna\x.ini", r"<folder>/<file>.ini"),
            (r"E:\Steam\userdata\8812345\19830\x.ini", r"<folder>/<file>.ini"),
            (r"E:\Anna\MYDIAR~1.TGA: no", r"<folder>/<file>.tga: no"),
            ("short: SAMFOX~1, ANNASM~2.TXT, ~5 ms", "short: <file>, <file>.TXT, ~5 ms"),
            (r"E:\Steam\Rainbow Six 3 Gold\System\SAMFOX~1.log", r"<game>\System\<file>.log"),
            (r"D:\People\Sam Foxworth\AppData\Roaming\rs3\SAMFOX~1\x.log", r"<data>\<file>\x.log"),
            (r"<data>/ANNASM~2/mods/A~b.u", r"<data>/<file>/mods/A~b.u"),
        ],
    );
}

#[test]
fn names_go() {
    check(
        &linux(),
        &[
            ("sam and Sam's same thing", "<user> and <user>'s same thing"),
            ("SAMUEL_FOXWORTH, samuelfoxworth, Foxworth", "<user>, <user>, <user>"),
            ("on foxhole, Foxhole.lan", "on <host>, <host>"),
            ("red vixen RedVixen RED-VIXEN's", "<player> <player> <player>'s"),
            ("Jo joins John", "<player> joins John"),
            ("Red Team", "Red Team"),
            ("a\u{200b}nd s\u{200b}am", "and <user>"),
        ],
    );
    check(
        &windows(),
        &[
            ("Zoë Vixen, zoË_vixen, Zo\u{FFFD} Vixen, ZoÃ« Vixen", "<player>, <player>, <player>, <player>"),
            ("on desktop-9qx7zed", "on <host>"),
        ],
    );
    let clan = Known { players: strings(&["Al[+]Li", "[RB] Tom*", "José", "Jose\u{301} Mu\u{308}ller"]), ..Known::default() };
    check(
        &clan,
        &[
            ("Al[+]Li, al{+}li, Al Li, al_li, alli", "<player>, <player>, <player>, <player>, <player>"),
            ("by [RB] Tom* and rb-tom and [RB]tom*!", "by <player> and <player> and <player>!"),
            ("Jose\u{301} and JOSÉ, josé müller, Jose\u{301} Mu\u{308}ller", "<player> and <player>, <player>, <player>"),
            ("Al, Li or Al and Li: [1+2]", "<player> or Al and Li: [1+2]"),
        ],
    );
    let common = Known { users: strings(&["deck", "x"]), computers: strings(&["steamdeck"]), ..Known::default() };
    check(&common, &[("the deck of the ship, x", "the deck of the ship, x"), ("/homes/deck/a.u", "<folder>/a.u")]);
}

/// Without knowing them beforehand.
#[test]
fn what_a_line_calls_a_name_or_a_secret_goes() {
    check(
        &Known::default(),
        &[
            ("Browse: Entry.rsm?Name=Old Tom?team=255?Class=x", "Browse: Entry.rsm?Name=<player>?team=255?Class=x"),
            ("ScriptLog: Login: Old Tom", "ScriptLog: Login: <player>"),
            ("Name=Old Tom Class=R6Rainbow", "Name=<player> Class=R6Rainbow"),
            ("?AdminPassword=x9?a b=c", "?AdminPassword=<removed>"),
            ("CD-Key: 12-34", "CD-Key: <removed>"),
            ("cd_key=12, y=1", "cd_key=<removed> y=1"),
            ("ServerName=Tom's den", "ServerName=<host>"),
            ("Host Name: tower7", "Host Name: <host>"),
            ("a.b%40example.org", "<address>"),
            ("from:2001:db8::17 by .-.a.b(at)example.org", "from:<address> by <address>"),
            ("open file%3A%2F%2F%2Fsrv%2Fanna%2Fx.u", "open file:<folder>/x.u"),
            ("driver 32.0.15.6094, driver version 32.0.15.6094", "driver 32.0.15.6094, driver version 32.0.15.6094"),
            ("Init: Command line: -nosound Name=x ResX=1280 -mod=Anna.mod", "Init: Command line: -nosound <removed> ResX=1280 <removed>"),
            ("password: x9 y", "password: <removed>"),
            ("CDKey=\"1234\" ok", "CDKey=\"<removed>\" ok"),
            ("smb-share:server=tower,share=games", "smb-share:server=<host>,share=games"),
            ("mail a.b(at)example.org, now", "mail <address>, now"),
            ("from 192.0.2.17:7777 or 127.0.0.1", "from <address>:7777 or 127.0.0.1"),
            ("2001:db8::17 and 02:00:5e:10:00:01", "<address> and <address>"),
            ("id (account) STEAM_0:1:1234 [U:1:1234]", "id <address> <address> <address>]"),
            ("at 12:30:15, 1.60 build 412, R6Pawn::Tick, foo@4", "at 12:30:15, 1.60 build 412, R6Pawn::Tick, foo@4"),
        ],
    );
    let log = "LoadMap: Entry.rsm?Name=Old Tom?team=1\nScriptLog: Login: Jo\nname=[RB]\nName=7\n";
    assert_eq!(learned(log, false), ["Jo", "Old Tom"]);
    assert_eq!(learned("[DefaultPlayer]\nname=[RB]Tom\n", true), ["[RB]Tom"]);
}

fn learned(text: &str, ini: bool) -> Vec<String> {
    let mut all = BTreeSet::new();
    players_in(text, ini, &mut all);
    all.into_iter().collect()
}

/// Two or three letters, or digits, with a sign in them.
#[test]
fn a_short_name_with_a_sign_in_it_goes() {
    let clan = Known { players: strings(&["Al[1]", "[RB]X", "A[+]B", "42[00]", "Jo"]), ..Known::default() };
    check(
        &clan,
        &[
            ("Al[1] joined, al{1} and AL 1 and al1", "<player> joined, <player>} and <player> and <player>"),
            ("[RB]X killed rb-x", "<player> killed <player>"),
            ("a[+]b, A*B", "<player>, <player>"),
            ("42[00] left", "<player> left"),
            ("Pal[1], Al[12], Al and 1: RBX2, 142[00]", "Pal[1], Al[12], Al and 1: RBX2, 142[00]"),
            // No sign is in this one.
            ("J[o", "J[o"),
        ],
    );
    let p = Private::new(&clan);
    for bad in ["al[1]", "x Al{1}!", "[RB]X", "a[+]b", "42[00] left", "al1", "%41l%5B1%5D"] {
        assert_eq!(p.finish(bad), None, "{bad}");
    }
    for good in ["pal[1]", "al[12]", "al and 1", "42 or 00"] {
        assert_eq!(p.finish(good).as_deref(), Some(good));
    }
}

/// The words of a name can have more signs between them than three.
#[test]
fn a_name_with_many_signs_in_it_goes() {
    let clan = Known { players: strings(&["[RB] - Tom", "Al [+] Li", "Bo<<<<=>>>>Wu"]), ..Known::default() };
    check(
        &clan,
        &[
            ("[RB] - Tom died, rb tom too", "<player> died, <player> too"),
            ("Al [+] Li, al [[+]] li", "<player>, al [[+]] li"),
            ("Bo<<<<=>>>>Wu died", "<player> died"),
        ],
    );
    let p = Private::new(&clan);
    for bad in ["[RB] - Tom", "x al [+] li", "bo<<<<=>>>>wu"] {
        assert_eq!(p.finish(bad), None, "{bad}");
    }
}

/// What stands for our marks or is not seen comes back when `%EE%80%8A` is decoded.
#[test]
fn no_mark_comes_in_behind_a_percent_sign() {
    check(
        &linux(),
        &[
            ("http://x%2F 192%EE%80%8A0%EE%80%8A2%EE%80%8A1", "http://x/ 192021"),
            ("a%2Fb fox%EE%80%8Ahole", "a/b <host>"),
            ("a%2Fb s%E2%80%8Bam", "a/b <user>"),
            ("a%2Fb %3Cuser%3E sam", "a/b <user> <user>"),
        ],
    );
    let p = Private::new(&linux());
    for bad in ["fox%EE%80%8Ahole", "s%E2%80%8Bam", "fox%EE%80%81hole"] {
        assert_eq!(p.finish(bad), None, "{bad}");
    }
}

/// A folder `home` in a web address, or below the game's or the player's folder, is no home folder.
#[test]
fn a_folder_with_the_name_of_the_home_folders() {
    let p = Private::new(&linux());
    let (home, users) = (["", "home", "news"].join("/"), ["", "users", "tom"].join("/"));
    let web = format!("see https://example.org{users} and http://example.org:8080{home}, now");
    assert_eq!(p.text(&web).as_deref(), Some(web.as_str()));
    let below = [r"C:\RS3\Maps", "Home", "a.rsm"].join("\\");
    assert_eq!(p.text(&below).unwrap(), ["<game>\\Maps", "Home", "a.rsm"].join("\\"));
    let below = format!("/homes/sam/.local/share/rs3{users}/a.u: gone");
    assert_eq!(p.text(&below).unwrap(), format!("<data>{users}/a.u: gone"));
    for bad in [
        format!("<game>/x,{home}/y"),
        format!("<game>:{home}"),
        format!("https://example.org/x,{home}"),
        format!("https://example.org/x {home}"),
        format!("https://example.org/x:{home}"),
        format!("https:/{home}"),
        format!("https://example.org/a?b&{home}"),
        format!("ahttps://example.org{home}"),
        format!("x{users}"),
    ] {
        let marked = plain(&bad);
        assert_eq!(p.finish(&marked), None, "{bad}");
    }
}

/// `::ffff:192.0.2.128` and the like, and what a game writes with a port.
#[test]
fn every_way_to_write_an_ipv6_address_goes() {
    check(
        &Known::default(),
        &[
            ("from ::ffff:192.0.2.128 now", "from <address> now"),
            ("from ::ffff:192.0.2.128:7777", "from <address>:7777"),
            ("[::ffff:192.0.2.128]:7777", "[<address>]:7777"),
            ("2001:db8::192.0.2.128, 2001:db8:1:2:3:4:192.0.2.128.", "<address>, <address>."),
            ("2001:db8::17:27015 joined", "<address>:27015 joined"),
            ("[2001:db8::17]:27015", "[<address>]:27015"),
            ("2001:db8:85a3:0:0:8a2e:370:7334:7777", "<address>"),
            ("2001:db8:85a3:0:0:8a2e:370:7334:27015", "<address>:27015"),
            ("2001:db8:85a3:0:0:8a2e:370:7334: gone", "<address> gone"),
            ("2001:db8::17. And fe80::17%eth0", "<address>. And <address>%eth0"),
            ("at 12:30:15, add::x, R6Pawn::Tick, 1:2.5, ::1", "at 12:30:15, add::x, R6Pawn::Tick, 1:2.5, ::1"),
        ],
    );
}

/// Only our own lines say versions. In any other text four numbers are an address, whatever is
/// before them.
#[test]
fn four_numbers_are_a_version_only_in_what_we_write() {
    check(
        &Known::default(),
        &[
            ("connecting to Windows 192.0.2.42", "connecting to Windows <address>"),
            ("driver 203.0.113.9, version 203.0.113.9, build: 203.0.113.9", "driver <address>, version <address>, build: <address>"),
        ],
    );
    let p = Private::new(&linux());
    for driver in ["203.0.113.9", "Mesa 24.1.0.1", "Example 31.0.101.211"] {
        let out = p.json(&serde_json::json!({"driver": driver, "why": "driver 203.0.113.9"})).unwrap();
        assert_eq!(out, format!("{{\"driver\":\"{driver}\",\"why\":\"driver <address>\"}}"));
    }
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    let gpu = "\"backend\":\"Vulkan\",\"card\":\"Example 5 of sam\",\"driver\":\"Mesa 24.1.0.1\"";
    write(&session.join("events.jsonl"), format!("{{\"kind\":\"gpu\",{gpu}}}\n"));
    let mut crash = "== error ==\ngraphics {\"driver\":\"203.0.113.9\"}\nsystem Windows 203.0.113.9, FS repairs 1\n".to_string();
    crash += &format!("== config ==\nbackend Winit\ngraphics {{{gpu}}}\n== native run ==\nsystem Windows 198.51.100.7, FS repairs 7\nsystem Windows of 203.0.113.9\n");
    write(&session.join("crash.txt"), crash);
    write(&d.path().join("last-run.json"), r#"{"run":null,"profile":null,"ok":false,"restart":false,"reached_menu":false,"report":null,
        "error":"driver 203.0.113.9"}"#);
    let c = Computer { system: "Windows 198.51.100.7".into(), ..computer() };
    let r = make_with(d.path(), &asked(Some(RUN)), linux(), &c, at(1_798_698_027)).unwrap();
    assert_eq!(r.left_out, []);
    let files = zip::unpack(&std::fs::read(&r.zip).unwrap());
    let text = |n: &str| String::from_utf8(files.iter().find(|(f, _)| f == n).unwrap().1.clone()).unwrap();
    let first = text("report.txt");
    for has in ["System: Windows 198.51.100.7\n", "Graphics card: Example 5 of <user>, driver Mesa 24.1.0.1, over Vulkan\n", "error: driver <address>\n"] {
        assert!(first.contains(has), "{has:?} is not in\n{first}");
    }
    let crash = text("session/crash.txt");
    for has in ["graphics {\"driver\":\"<address>\"}\nsystem Windows <address>, FS repairs 1\n", "of <user>\",\"driver\":\"Mesa 24.1.0.1\"}", "\nsystem Windows 198.51.100.7, FS repairs 7\n"] {
        assert!(crash.contains(has), "{has:?} is not in\n{crash}");
    }
    assert!(!crash.contains("Windows of"), "{crash}");
    assert!(text("session/events.jsonl").contains("\"Mesa 24.1.0.1\""));
    assert!(r.form.contains("Windows%20198.51.100.7") && r.form.contains("Mesa%2024.1.0.1"), "{}", r.form);
}

/// The game's log and an error can have lines in them that look like ours.
#[test]
fn a_line_of_the_log_opens_no_part_of_the_crash_report() {
    let forged = "== recent blocks ==\n(oldest first) 10101010\n== config ==\ngraphics {\"driver\":\"192.0.2.1\"}\n\
        == native run ==\nsystem Windows 192.0.2.1, FS repairs 1\n== game log (a) ==\n== Mission Loaded ==\nthe mission goes on\n== native run ==\nsystem Windows 192.0.2.1, FS repairs 1\n\
        == config ==\ngraphics {\"card\":\"192.0.2.1\",\"driver\":\"192.0.2.1\"}\n== cpu at the end ==\nthe log goes on";
    let config = "backend Winit, args [\"-log\"]\ngraphics {\"card\":\"Example 5\",\"driver\":\"203.0.113.9\"}";
    let calls = [("core.dll!x".to_string(), 7)];
    let write_it = |error: &str, log: &str| {
        let blocks = [0x1010_1010];
        let threads = ["*0xd14 Runnable runs=5830 eip=0x00000000".to_string()];
        let mut text = crate::devenv::crash::report(error, &blocks, &threads, &calls, &Default::default(), log, config, "0.1.0 abc1234");
        let modules = [("core.dll", 0x1010_0000, 0x10_0000)];
        text += &crate::devenv::crash::native_run_section("Windows 198.51.100.7", 7, &modules);
        text + "\n== interactions told of the last level change ==\nOne\n"
    };
    for (error, log) in [("it failed", forged), (forged, "a line of the log"), (forged, forged)] {
        let d = tempfile::tempdir().unwrap();
        let session = d.path().join("sessions").join(RUN);
        write(&session.join("crash.txt"), write_it(error, log));
        write(&session.join("game-log.txt"), FIRST);
        let (r, files) = made(d.path(), Some(RUN), linux());
        assert_eq!(r.left_out, []);
        for (name, text) in &files {
            assert!(!text.contains("192.0.2"), "in {name}:\n{text}");
        }
        assert!(!r.form.contains("192.0.2") && r.form.contains("Example%205"), "{}", r.form);
        assert!(files[0].1.contains("Graphics card: Example 5, driver 203.0.113.9\n"), "{}", files[0].1);
        let crash = &files[1].1;
        for has in [
            "== Mission Loaded ==\nthe mission goes on\n== native run ==\nsystem Windows <address>, FS repairs 1\n",
            "\nthe log goes on\n", "\"driver\":\"203.0.113.9\"}\n", "\n== build ==\n0.1.0 abc1234\n",
            "\nsystem Windows 198.51.100.7, FS repairs 7\nlibraries:\n10100000 00100000 core.dll\n", "\nOne\n",
        ] {
            assert!(crash.contains(has), "{has:?} is not in\n{crash}");
        }
        assert!(!crash.contains("not known"), "{crash}");
    }
    // The end is missing: all after the log's beginning is the log.
    let text = write_it("it failed", forged);
    let d = tempfile::tempdir().unwrap();
    let cut = &text[..text.rfind("== config ==").unwrap()];
    write(&d.path().join("sessions").join(RUN).join("crash.txt"), cut);
    write(&d.path().join("sessions").join(RUN).join("game-log.txt"), FIRST);
    let (_, files) = made(d.path(), Some(RUN), linux());
    assert!(files[1].1.contains("\nsystem Windows <address>, FS repairs 1\n"), "{}", files[1].1);
    assert!(!files[0].1.contains("192.0.2") && !files[1].1.contains("192.0.2"), "{}", files[1].1);
}

/// A `user.ini` has many spellings, and a name can be written with `%20` or in an event.
#[test]
fn the_names_of_players_are_found_wherever_they_are() {
    let d = tempfile::tempdir().unwrap();
    let (data, game) = (d.path().join("data"), d.path().join("game"));
    crate::setup::state::SetupState::new(game.clone()).save(&data).unwrap();
    write(&game.join("Save/Profiles/User.ini"), "[DefaultPlayer]\nName=Zed Fox\n");
    // On Windows this is the same file as the next one, so that name is in no file there.
    write(&game.join("SYSTEM/USER.INI"), "[DefaultPlayer]\nName=Bo Wren\n");
    write(&game.join("system/user.ini"), "[DefaultPlayer]\nName=Cy Lark\n");
    let session = data.join("sessions").join(RUN);
    let log = "Browse: x?Name=Old%20Tom?team=1\nZed Fox, Bo Wren, Cy Lark, Old Tom and Ann Kite died\n";
    write(&session.join("game-log.txt"), FIRST.to_string() + log);
    write(&session.join("events.jsonl"), "{\"kind\":\"x\",\"msg\":[\"a\",\"Login: Ann Kite\\nmore\"]}\n{\"msg\":\"Logi");
    let (r, files) = made(&data, Some(RUN), linux());
    assert_eq!(r.left_out, []);
    let second = if cfg!(windows) { "Bo Wren" } else { "<player>" };
    assert_eq!(files[1].1, format!("{FIRST}Browse: x?Name=<player>?team=1\n<player>, {second}, <player>, <player> and <player> died\n"));
}

/// A file with more names than can be looked for does not go in, nor does any other that can have
/// them in it.
#[test]
fn too_many_names_of_players() {
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    let lines = |n: usize| (0..n).map(|n| format!("Browse: x?Name=p{n:05}q?team=1\np{n:05}q died\n")).collect::<String>();
    let lines = move |n: usize| FIRST.to_string() + &lines(n);
    write(&d.path().join("launcher.log"), "a line\n");
    write(&d.path().join("settings.toml"), "fov = 90\n");
    write(&session.join("events.jsonl"), "{\"kind\":\"start\"}\n");
    write(&session.join("dt.txt"), "0.5\n");
    write(&d.path().join("last-run.json"), r#"{"run":null,"profile":null,"ok":false,"restart":false,"reached_menu":false,"report":null,
        "error":"p04321q died"}"#);
    let (done, wait) = std::sync::mpsc::channel();
    let data = d.path().to_path_buf();
    std::thread::spawn(move || {
        for n in [100, 50_000] {
            write(&data.join("sessions").join(RUN).join("game-log.txt"), lines(n));
            let _ = done.send(made(&data, Some(RUN), linux()));
        }
    });
    let next = || wait.recv_timeout(Duration::from_secs(60)).expect("it takes over a minute");
    let (r, files) = next();
    assert_eq!(r.left_out, []);
    let log = &files.iter().find(|(n, _)| n == "session/game-log.txt").unwrap().1;
    assert_eq!(*log, FIRST.to_string() + &"Browse: x?Name=<player>?team=1\n<player> died\n".repeat(100));
    let (r, files) = next();
    let left: Vec<&str> = r.left_out.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(left, ["launcher.log", "session/game-log.txt", "session/events.jsonl"]);
    assert!(r.left_out.iter().all(|(_, why)| why == "there are too many names of players to take out"), "{:?}", r.left_out);
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["report.txt", "settings.toml", "session/dt.txt"]);
    assert!(!files[0].1.contains("04321"), "{}", files[0].1);
}

/// As many names as are looked for, in a long log.
#[test]
fn many_names_do_not_take_long() {
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let players = (0..200).map(|n| if n % 2 == 0 { format!("Player {n:05}") } else { format!("{n:05}[x]") }).collect();
        let text = "a line of a log with 12345 numbers and [x] signs, player by player\n".repeat(MB / 64);
        let _ = done.send(Private::new(&Known { players, ..linux() }).text(&text).is_some());
    });
    assert_eq!(wait.recv_timeout(Duration::from_secs(120)), Ok(true));
}

/// The second look knows nothing of how the first one works.
#[test]
fn a_text_that_is_not_clean_is_refused() {
    let p = Private::new(&linux());
    for bad in ["x /mnt/sam's disk//steam/Rainbow Six 3 Gold/x", "%2Fmnt%2Fsam's disk%2Fsteam%2Frainbow six 3 gold%2F"] {
        assert_eq!(p.finish(bad), None, "{bad}");
    }
    let short = Private::new(&Known { game: strings(&["/games"]), ..Known::default() });
    assert_eq!(short.finish("Mods/games and /games2").as_deref(), Some("Mods/games and /games2"));
    // No name of a person is in these: only the folders themselves are known.
    let data = Private::new(&Known { data: strings(&["/srv/rs3data"]), ..Known::default() });
    for (p, bad) in [(&short, "x /games/Maps"), (&short, "%2Fgames%2FMaps"), (&data, "/SRV//rs3data"), (&data, r"in \srv\rs3data\x")] {
        assert_eq!(p.finish(bad), None, "{bad}");
    }
    // An accent as a letter of its own, or a sign that is not seen, behind `%`.
    let accents = Private::new(&Known { players: strings(&["José", "Müller", "Zo\u{eb}"]), ..Known::default() });
    // Names of more than one word without a sign in them, and a letter with a small one of two signs.
    let words = Private::new(&Known { players: strings(&["RedFox", "Bob42", "Al1", "\u{130}sa", "\u{3a3}\u{3a9}\u{3a3}"]), ..Known::default() });
    for bad in ["Red Fox", "x bob_42.", "Al 1", "\u{130}sa", "i\u{307}sa", "\u{3c3}\u{3c9}\u{3c2}"] {
        assert_eq!(words.finish(bad), None, "{bad}");
    }
    for good in ["red foxes", "bob, 42", "al-10"] {
        assert_eq!(words.finish(good).as_deref(), Some(good));
    }
    for bad in ["https://example.org/u/Jose%CC%81", "id=Mu%CC%88ller", "Jose\u{301}", "Z%E2%80%8Bo%C3%AB"] {
        assert_eq!(accents.finish(bad), None, "{bad}");
        assert_eq!(accents.text(&bad.replace("Jose\u{301}", "%4Aose%CC%81")), None, "{bad}");
    }
    for bad in ["samuelfoxworth", "x /homes/sam/x", &["", "home", "tom"].join("\\"), "%2Fhome%2Ftom", "fox%68ole", "f.o.x.h.o.l.e"] {
        assert_eq!(p.finish(bad), None, "{bad}");
    }
    assert_eq!(p.finish("all is well").as_deref(), Some("all is well"));
}

#[test]
fn json_is_cleaned_where_it_is_decoded() {
    let v = serde_json::json!({
        "kind": "start",
        "layers": ["/homes/sam/.local/share/rs3/mods/ECT", r"D:\Anna\x"],
        "user": "somebody",
        "foxhole": 1,
        "msg": "?Name=Old Tom?x\n/srv/anna/x.u",
        "args": ["-log", "ResX=1280", "Name=x", "-diary=dear"],
        "settings": {"exec": "auto", "msaa": 4},
        "id": ACCOUNT,
        "driver": "32.0.15.6094",
        "note": "dear diary",
        "state": "Dear diary\u{e9}",
        "values": {"R6Pawn0.Health": "3.5", "Pawn0.Tag": "dear"},
        "t": 1.5,
        "ok": true,
        "none": null,
    });
    let out: Value = serde_json::from_str(&Private::new(&linux()).json(&v).unwrap()).unwrap();
    let want = serde_json::json!({
        "kind": "start",
        "layers": ["<data>/mods/ECT", "<folder>"],
        "user": "<removed>",
        "<host>": 1,
        "msg": "?Name=<player>?x\n<folder>/x.u",
        "args": ["-log", "ResX=1280", "<removed>", "<removed>"],
        "settings": {"exec": "auto", "msaa": 4},
        "id": "<removed>",
        "driver": "32.0.15.6094",
        "note": "<removed>",
        "state": "<removed>",
        "values": {"R6Pawn0.Health": "3.5", "Pawn0.Tag": "<removed>"},
        "t": 1.5,
        "ok": true,
        "none": null,
    });
    assert_eq!(out, want);
    // What the player watches in the game can be anything.
    let v = serde_json::json!({"kind": "watch", "obj": "Pawn0", "prop": "Tag", "value": "dear"});
    let out = Private::new(&linux()).json(&v).unwrap();
    assert!(out.contains("Pawn0") && !out.contains("dear"), "{out}");
}

/// The time grows with the length and not with its square, whatever is in the file. Each length is
/// tried on a thread of its own with a limit, so that this fails and does not hang.
#[test]
fn a_long_run_of_one_sign_does_not_take_long() {
    let all = [
        "/", "\\", ".", ":", "-", " ", "a", "1", "%", "~", "[", "=", "\"", "@", "a/", "%2f", "/a ", "a@", "a.", "/ ", "1.", "a:", "\\a",
        "~a ", "name=", "token=", "password=", "save/", "http://", "S:", "C:/", ".u ",
        "\u{fffd}", "::", "1:", "a[", "~1", "\u{301}",
    ];
    let within = |sign: &'static str, long: usize, limit: u64| {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let text = sign.repeat(long / sign.len());
            let began = std::time::Instant::now();
            // A name that begins with a letter that a wrong character set can make anything of.
            let players = strings(&["\u{d6}mer Vixen", "Jo", "A[1]"]);
            let _ = Private::new(&Known { players, ..linux() }).text(&text);
            let _ = learned(&text, true);
            let _ = done.send(began.elapsed());
        });
        let took = wait.recv_timeout(Duration::from_secs(limit));
        let took = took.unwrap_or_else(|_| panic!("{long} bytes of {sign:?} take over {limit} s"));
        println!("{long} bytes of {sign:?}: {took:.1?}");
    };
    for sign in all {
        within(sign, 64 * KB, 10);
    }
    for sign in all {
        within(sign, 512 * KB, 30);
    }
    for sign in ["/", "\\", ".", ":", "-", "\u{fffd}"] {
        within(sign, 4 * MB, 120);
    }
}

// ---- The whole zip

fn computer() -> Computer {
    Computer {
        system: "Example Linux 4".into(),
        processor: "Example 5, 8 threads".into(),
        graphics: None,
        platform: Platform::Linux,
    }
}

fn write(at: &Path, text: impl AsRef<[u8]>) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

fn asked(run: Option<&str>) -> Asked {
    Asked { run: run.map(str::to_string), build: "0.1.0 abc1234".into(), screen: Some((1920, 1080)) }
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn made(data: &Path, run: Option<&str>, known: Known) -> (Report, Vec<(String, String)>) {
    let r = make_with(data, &asked(run), known, &computer(), at(1_798_698_027)).unwrap();
    let files = zip::unpack(&std::fs::read(&r.zip).unwrap());
    let files: Vec<_> = files.into_iter().map(|(n, b)| (n, String::from_utf8(b).unwrap())).collect();
    let sizes: Vec<_> = files.iter().map(|(n, t)| (n.clone(), t.len() as u64)).collect();
    assert_eq!(r.files, sizes, "the window says what is in it");
    (r, files)
}

/// One of every kind.
const SECRETS: [&str; 16] = [
    "Samuel Foxworth", "SAMFOX~1", "foxhole", "Red_Vixen", "Old Tom", "Annabel", "tower77", "hunter2",
    "anna(at)example.org", "192.0.2.17", "2001:db8::17", "(account)", "/homes/sam", r"D:\People", "KEY-11-22",
    "TomsPlan",
];

/// Lines with all of them, as the files could have them.
fn planted() -> Vec<String> {
    let out = strings(&[
        "open /homes/sam/.local/share/rs3/mods/ECT/a.u",
        "open /homes/sam/Annabel/Samuel Foxworth/a.u: gone",
        r"open D:\People\SAMFOX~1\Annabel\a.u",
        r"open D:\\People\\Samuel Foxworth\\Annabel\\a.u",
        "open D:/PEOPLE/SAMUEL FOXWORTH/a.u",
        r"open \\tower77\Annabel\a.u",
        "open //tower77/Annabel/a.u",
        "Browse: Entry.rsm?Name=Red_Vixen?team=1?Password=hunter2",
        "ScriptLog: Login: Old Tom",
        "Old_Tom and OLD TOM and old-tom",
        "red vixen redvixen",
        "samuel_foxworth on FOXHOLE.lan",
        "CDKey=KEY-11-22",
        "mail anna(at)example.org from 192.0.2.17 or 2001:db8::17, (account)",
        r"saved ..\Save\Plan\TomsPlan.pln",
        "saved Save/TomsPlan/x.pln",
    ]);
    let mut out: Vec<String> = out.iter().map(|l| shapes(l)).collect();
    let all = out.join("\n").to_lowercase();
    for s in SECRETS.map(shapes) {
        assert!(all.contains(&s.to_lowercase()), "{s} is not planted");
    }
    out.push("a line to keep".into());
    out
}

/// A row of `mem.csv`.
fn row(first: &str) -> String {
    let columns = crate::devenv::hostmem::CSV_HEADER.split(',').count();
    format!("{first}{}\n", ",1".repeat(columns - 1))
}

/// A player folder with everything that a run writes, and a secret of every kind in every file.
fn full(data: &Path) {
    let lines = planted().join("\n") + "\n";
    let session = data.join("sessions").join(RUN);
    write(&data.join("launcher.log"), &lines);
    write(&data.join("launcher.log.old"), &lines);
    let comments: String = lines.lines().map(|l| format!("fov = 90 # {l}\nmy_{l} = 1\n")).collect();
    write(&data.join("settings.toml"), comments + "exec = \"auto\"\n");
    // In the order that the program writes them.
    let mut crash = format!("== error ==\n{lines}\n== recent blocks ==\n(oldest first) 10101010 6d617305\n");
    crash += &format!("== game log (last 80 lines) ==\n{lines}\n");
    crash += "== config ==\nbackend Winit, renderer Wgpu, pad Auto, args [\"-log\", \"Annabel\"]\n";
    crash += "graphics {\"backend\":\"Vulkan\",\"card\":\"Example 5\",\"driver\":\"made 1\",\"software\":false}\n";
    crash += "== fault ==\nread of 0x00000010 at eip 0x10101010\nesi 6d617301  [esi] unmapped\nebp 0012ff00  [ebp] 6d617302\n";
    crash += "== native context ==\nsignal 11 at eip 0x10101010\neax 6d617303  ecx 10101010  edx 00000000  ebx 00000000  esp 0012ff00  ebp 0012ff10  esi 00000000  edi 00000000\n";
    crash += "ebp chain (innermost first):\n  #0  ebp 0012ff10  ret 6d617304\n  #1  ebp 0012ff20  ret 10101010\n";
    crash += "== a new part ==\nNEVER\n== native run ==\nlibraries:\n10101000 00001000 core.dll\n";
    crash += "== cpu at the end ==\neip 10101010 core.dll+0x10\n";
    crash += "eax 0a1b2c3d\neax in heap 0a000000: block 0a1b2c3d\n  0a1b2c3d: 72646552 6e657869 00000000\n";
    crash += "stack:\n  esp+00 72646552\n  esp+04 10101010 core.dll+0x10\n";
    crash += "objects among them:\n  0a1b2c3d R6Pawn R6Pawn0 flags 00000001 vtable 10101010\n";
    write(&session.join("crash.txt"), crash);
    write(&session.join("game-log.txt"), format!("{FIRST}{lines}"));
    let json: Vec<Value> = lines.lines().map(|l| serde_json::json!({"kind": "x", "text": l, "msg": l, l: [l]})).collect();
    let events: String = json.iter().map(|v| format!("{v}\n")).collect();
    write(&session.join("events.jsonl"), format!("{{\"kind\":\"start\",\"t\":0}}\n{events}{lines}"));
    write(&session.join("live.json"), serde_json::json!({"all": json, "user": "Annabel"}).to_string());
    write(&session.join("mem.csv"), format!("{}{}{lines}{}", crate::devenv::hostmem::CSV_HEADER, row("1.5"), row("2.5")));
    write(&session.join("dt.txt"), format!("0.016\n{lines}0.017\n"));

    let profile = serde_json::json!({"name": "Annas", "mod_keyword": "X", "layers": ["ECT"], "title": "Of Samuel Foxworth"});
    write(&data.join("mod-profiles/Annas.json"), profile.to_string());
    write(&data.join("mods/ECT/a.u"), "game bytes");
    let last = serde_json::json!({
        "run": null, "profile": "Old Tom", "ok": false, "restart": false, "reached_menu": false, "report": "/homes/sam/x",
        "error": lines, "exec": "jit", "exec_reason": "no room at /homes/sam/Annabel",
    });
    write(&data.join("last-run.json"), last.to_string());

    // What must never go in.
    for never in [
        "crash.png", "crash.dmp", "input.txt", "replay.json", "seed.txt", "wall.txt", "maps.txt", "stacks.txt",
        "modules.txt", "host_calls.txt", "shot.png", "audio.wav", "draws.jsonl", "features.json", "log.txt",
        "marks/1/shot.png", "start-overlay/Save/Profiles/user.ini", "crash.txt.bak", "secret.key",
    ] {
        write(&session.join(never), format!("NEVER {lines}"));
    }
    for never in ["setup.json.bak", "release.key", "saves.zip", "overlay/Save/Plan/TomsPlan.pln", "last-check.json"] {
        write(&data.join(never), format!("NEVER {lines}"));
    }
    write(&data.join("overlay/Save/Profiles/user.ini"), "[DefaultPlayer]\nName=Red_Vixen\n");
    // The session's files are written now, so this one is of the run too.
    write(&data.join("overlay/system/RavenShield.log"), format!("{FIRST}more\n{lines}"));
}

/// Small letters, and nothing between the letters and digits.
fn squeezed(text: &str) -> String {
    text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

#[test]
fn no_secret_is_in_the_finished_zip() {
    let d = tempfile::tempdir().unwrap();
    full(d.path());
    // The player names are only found in the files.
    let known = Known {
        data: vec![d.path().display().to_string(), "/homes/sam/.local/share/rs3".into()],
        players: Vec::new(),
        ..linux()
    };
    let (r, files) = made(d.path(), Some(RUN), known);
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    let want = [
        "report.txt", "launcher.log", "launcher.log.old", "settings.toml", "session/crash.txt",
        "session/game-log.txt", "session/events.jsonl", "session/live.json", "session/mem.csv", "session/dt.txt",
        "session/RavenShield.log",
    ];
    assert_eq!(names, want, "left out: {:?}", r.left_out);
    for (name, text) in &files {
        for secret in SECRETS.map(shapes) {
            assert!(!squeezed(text).contains(&squeezed(&secret)), "{secret} is in {name}:\n{text}");
        }
        // Memory, the game's files, and what is not on the list.
        for never in ["NEVER", "72646552", "6d6173", "0a1b2c3d", "Annas", "game bytes", "/homes", r"\People"] {
            assert!(!text.contains(never), "{never} is in {name}:\n{text}");
        }
    }
    // The raw bytes have the names of the files in them.
    let raw = std::fs::read(&r.zip).unwrap();
    let raw = squeezed(&String::from_utf8_lossy(&raw));
    assert!(!raw.contains("foxworth") && !raw.contains("foxhole"));
    assert!(!r.form.to_lowercase().contains("fox"), "{}", r.form);

    let text = |n: &str| files.iter().find(|(f, _)| f == n).unwrap().1.as_str();
    for name in ["launcher.log", "session/crash.txt", "session/game-log.txt", "session/events.jsonl", "session/live.json", OWN] {
        assert!(text(name).contains("a line to keep"), "{name}");
        assert!(text(name).contains("<data>/mods/ECT/a.u"), "{name}");
    }
    let crash = text("session/crash.txt");
    for has in [
        "\neip 10101010 core.dll+0x10\n", "  esp+04 core.dll+0x10\n", "\neax not in a library\n",
        "R6Pawn R6Pawn0 flags 00000001 vtable core.dll+0x10\n",
        "read of 0x00000010 at eip 0x10101010 (core.dll+0x10)\n", "esi not in a library, it points to nothing\nebp 0012ff00\n",
        "  ecx core.dll+0x10  ", "  esp 0012ff00  ebp 0012ff10  ", "#0  ebp 0012ff10  ret not in a library\n",
        "#1  ebp 0012ff20  ret core.dll+0x10\n", "(oldest first) core.dll+0x10, not in a library\n",
        "args [\"-log\", \"<removed>\"]\n", "\"card\":\"Example 5\"", "(left out, ",
    ] {
        assert!(crash.contains(has), "{has:?} is not in\n{crash}");
    }
    // No other word of eight digits but those of the places that stay.
    let words = crash.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| w.len() == 8 && w.bytes().all(|b| b.is_ascii_hexdigit()));
    for w in words {
        assert!(["10101010", "10101000", "00001000", "00000001"].contains(&w) || w.starts_with("0012ff"), "{w} in\n{crash}");
    }
    assert_eq!(text("session/mem.csv"), [crate::devenv::hostmem::CSV_HEADER, &row("1.5"), &row("2.5")].concat());
    assert_eq!(text("session/dt.txt"), "0.016\n0.017\n");
    assert!(text("settings.toml").contains("\nfov = 90\n") && text("settings.toml").contains("\nexec = \"auto\"\n"), "{}", text("settings.toml"));
    let first = text("report.txt");
    for has in [
        "Open-R63: 0.1.0 abc1234\n", "System: Example Linux 4\n", "Processor: Example 5, 8 threads\n",
        "Graphics card: Example 5, driver made 1, over Vulkan\n", "Screen: 1920 x 1080\n",
        "Game speed mode, the setting: auto\n", "Last run, game speed mode: safe (jit)\n",
        "Last run, why not the fast mode: no room at <folder>\n", ": ECT\n", "Mods\n  ECT\n",
        "session/dt.txt, ",
        "  profile 1 [X]: ECT\n", "Last run, profile: one that is not there now\n",
    ] {
        assert!(first.contains(has), "{has:?} is not in\n{first}");
    }
}

/// The same with the names and folders of Windows.
#[test]
fn no_secret_of_windows_is_in_the_finished_zip() {
    let d = tempfile::tempdir().unwrap();
    let lines = [
        r"[launcher] D:\People\Sam Foxworth\AppData\Roaming\rs3\mods: full",
        r"[launcher] D:\\People\\SAMFOX~1\\AppData\\Local\\x.dll",
        r"open d:/people/sam foxworth/x y/z.u on Desktop-9QX7ZED",
        "Browse: Entry.rsm?Name=Zo\u{FFFD} Vixen?team=1",
        r"\\DESKTOP-9QX7ZED\Shared by Sam\z.u",
    ]
    .join("\r\n") + "\r\n";
    write(&d.path().join("launcher.log"), &lines);
    let session = d.path().join("sessions").join(RUN);
    write(&session.join("game-log.txt"), format!("{FIRST}{lines}"));
    let event = serde_json::json!({"kind": "start", "layers": [r"D:\People\Sam Foxworth\AppData\Roaming\rs3\mods\ECT"], "msg": lines});
    write(&session.join("events.jsonl"), format!("{event}\n"));
    let (r, files) = made(d.path(), Some(RUN), windows());
    assert_eq!((files.len(), r.left_out.len()), (4, 0), "{r:?}");
    for (name, text) in &files {
        for secret in ["Sam Foxworth", "SAMFOX~1", "DESKTOP-9QX7ZED", "Vixen", "People", "Shared by"] {
            assert!(!squeezed(text).contains(&squeezed(secret)), "{secret} is in {name}:\n{text}");
        }
    }
    assert!(files[3].1.contains(r"<data>\\mods\\ECT"), "{}", files[3].1);
}

#[test]
fn a_report_without_a_run_and_without_a_player_folder() {
    let d = tempfile::tempdir().unwrap();
    let data = d.path().join("not there yet");
    assert_eq!(runs(&data), []);
    let (r, files) = made(&data, None, linux());
    assert_eq!(files.len(), 1);
    assert!(files[0].1.contains("Session in this report: none\n"), "{}", files[0].1);
    assert!(files[0].1.contains("Graphics card: not known\n"));
    assert_eq!(r.zip, data.join("reports/open-r63-report-20261231-062027.zip"));
    // A name from elsewhere is no run.
    write(&d.path().join("crash.txt"), "x");
    let (r, _) = made(&data, Some("../.."), linux());
    assert_eq!(r.files.len(), 1);
}

#[test]
fn a_file_that_cannot_be_cleaned_is_left_out_and_named() {
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    write(&d.path().join("launcher.log"), (0..4000).map(|n| (n * 7 % 251) as u8).collect::<Vec<_>>());
    write(&session.join("game-log.txt"), [1u8, 2, 3, 4].repeat(100));
    write(&session.join("live.json"), "{\"half\": [1, 2");
    std::fs::create_dir_all(session.join("crash.txt")).unwrap();
    let large = std::fs::File::create(session.join("events.jsonl")).unwrap();
    large.set_len(TOO_LARGE + 1).unwrap();
    write(&session.join("dt.txt"), "0.016\n0.0");
    let (r, files) = made(d.path(), Some(RUN), linux());
    let left: Vec<(&str, &str)> = r.left_out.iter().map(|(n, w)| (n.as_str(), w.as_str())).collect();
    let want = [
        ("launcher.log", "it is no text"),
        ("session/crash.txt", "it is no plain file"),
        ("session/game-log.txt", "it is no text"),
        ("session/events.jsonl", "it is over 64.0 MB"),
        ("session/live.json", "it is damaged"),
    ];
    assert_eq!(left, want);
    assert_eq!(files.len(), 2);
    for (name, why) in want {
        assert!(files[0].1.contains(&format!("  {name} was left out: {why}\n")));
    }
}

#[cfg(unix)]
#[test]
fn a_link_is_not_followed() {
    let d = tempfile::tempdir().unwrap();
    write(&d.path().join("elsewhere"), "a diary");
    std::os::unix::fs::symlink(d.path().join("elsewhere"), d.path().join("launcher.log")).unwrap();
    std::fs::create_dir_all(d.path().join("sessions")).unwrap();
    let session = d.path().join("sessions").join(RUN);
    std::fs::create_dir_all(&session).unwrap();
    std::os::unix::fs::symlink(d.path().join("elsewhere"), session.join("game-log.txt")).unwrap();
    write(&session.join("dt.txt"), "0.5\n");
    let (r, files) = made(d.path(), Some(RUN), linux());
    let left: Vec<&str> = r.left_out.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!((files.len(), left), (2, vec!["launcher.log", "session/game-log.txt"]));
    assert!(files.iter().all(|(_, t)| !t.contains("diary")));
}

/// The game writes while the report is made: the last line and the last letter can be cut.
#[test]
fn a_session_in_use() {
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    write(&session.join("events.jsonl"), "{\"kind\":\"start\"}\n{\"kind\":\"gpu\",\"card\":\"Example 6\"}\n{\"ki");
    write(&session.join("mem.csv"), format!("{}{}2,", crate::devenv::hostmem::CSV_HEADER, row("1")));
    write(&session.join("dt.txt"), "0.016\n0.0");
    write(&session.join("game-log.txt"), [FIRST.as_bytes(), &"\u{f6}ne\ntw\u{f6}".as_bytes()[..8]].concat());
    let (r, files) = made(d.path(), Some(RUN), linux());
    assert_eq!(r.left_out, []);
    let text = |n: &str| files.iter().find(|(f, _)| f == n).unwrap().1.as_str();
    let lines: Vec<&str> = text("session/events.jsonl").lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[2].contains("1 damaged lines"));
    assert_eq!(text("session/game-log.txt"), [FIRST, "\u{f6}ne\n"].concat());
    assert_eq!(text("session/dt.txt"), "0.016\n");
    assert_eq!(text("session/mem.csv"), [crate::devenv::hostmem::CSV_HEADER, &row("1")].concat());
    assert!(text("report.txt").contains("Graphics card: Example 6\n"));
}

/// The beginning of [`RUN`].
const BEGAN: u64 = 1_798_698_027;
const OWN: &str = "session/RavenShield.log";

const THE_LOG: &str = "Log: Log file open\nthe log\n";

/// A file that was last written so many seconds after the beginning of [`RUN`].
fn write_at(path: &Path, text: impl AsRef<[u8]>, after: i64) {
    write(path, text);
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(at(BEGAN.strict_add_signed(after))).unwrap();
}

/// A game that dies without a word leaves its log only where it wrote it itself.
#[test]
fn the_log_that_the_game_wrote_itself_goes_in() {
    assert_eq!(began(RUN), Some(at(BEGAN)));
    let d = tempfile::tempdir().unwrap();
    let lines = "\u{feff}Log: Log file open, 12/31/26 06:20:28\r\nInit: Command line: -log Annabel\r\nBrowse: x?Name=Old Tom?team=1\r\nZo\u{eb}, Old Tom at /homes/sam/x y/z.u\r\nthe end\r\n";
    let wide: Vec<u8> = lines.encode_utf16().flat_map(u16::to_le_bytes).collect();
    write(&d.path().join("launcher.log"), "Old Tom was here\n");
    let session = d.path().join("sessions").join(RUN);
    write_at(&session.join("events.jsonl"), "{\"kind\":\"start\",\"t\":0}\n", 60);
    write_at(&d.path().join("overlays/x/System/ravenshield.LOG"), wide, 61);
    // Of the profile that was played before.
    write_at(&d.path().join("overlay/system/RavenShield.log"), "NEVER\n", -9);
    let (r, files) = made(d.path(), Some(RUN), linux());
    assert_eq!(r.left_out, []);
    let text = |n: &str| files.iter().find(|(f, _)| f == n).unwrap_or_else(|| panic!("{n} in {:?}", r.files)).1.as_str();
    let want = "Init: Command line: -log <removed>\nBrowse: x?Name=<player>?team=1\nZo\u{eb}, <player> at <folder>/z.u\nthe end\n";
    assert_eq!(text(OWN), [FIRST, want].concat());
    // Its names are known before anything is cleaned.
    assert_eq!(text("launcher.log"), "<player> was here\n");
    assert!(text("report.txt").contains(&format!("  {OWN}, ")), "{}", text("report.txt"));
}

/// Only the log of the run that was chosen: `None` when it is not there and nothing is said of it.
#[test]
fn the_log_of_another_run_does_not_go_in() {
    const NEXT: &str = "20261231-063027-4712";
    let not_certain = || Some(Err("it is not certain that this run wrote it".to_string()));
    let found = || Some(Ok(THE_LOG.to_string()));
    // When the log was written, the last sign of our run, and the other run's name and last sign.
    let half = "20261231-062057-4712";
    let before = "20261231-062000-4710";
    for (log, last, other, want) in [
        (-1, 60, None, None),
        (0, 60, None, found()),
        (170, 60, None, found()),
        (400, 60, None, not_certain()),
        (700, 60, Some((NEXT, 720)), None),
        (100, 60, Some((NEXT, 720)), found()),
        // Two at a time.
        (50, 60, Some((half, 90)), not_certain()),
        (20, 60, Some((half, 90)), found()),
        (50, 60, Some((before, 55)), not_certain()),
        (50, 60, Some((before, 10)), found()),
        (5, 60, Some((before, -1)), found()),
        (1, 60, Some((before, -1)), found()),
    ] {
        let d = tempfile::tempdir().unwrap();
        let sessions = d.path().join("sessions");
        write_at(&sessions.join(RUN).join("live.json"), "{}", last);
        if let Some((name, last)) = other {
            write_at(&sessions.join(name).join("live.json"), "{}", last);
        }
        write_at(&d.path().join("overlay/system/RavenShield.log"), THE_LOG, log);
        assert_eq!(own_log_of(d.path()), want, "{log} {last} {other:?}");
    }
    // Of a run that ended well the end is known.
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    write_at(&session.join("game-log.txt"), "Log: Log file open\nanother\n", 60);
    write_at(&d.path().join("overlay/system/RavenShield.log"), THE_LOG, 80);
    assert_eq!(own_log_of(d.path()), None);
    write_at(&d.path().join("overlay/system/RavenShield.log"), THE_LOG, 60);
    assert_eq!(own_log_of(d.path()), found());
    // And two profiles in one run are one too many.
    write_at(&d.path().join("overlays/x/system/RavenShield.log"), THE_LOG, 50);
    assert_eq!(own_log_of(d.path()), not_certain());
}

/// What the zip has of the game's own log, or why it was left out.
fn own_log_of(data: &Path) -> Option<Result<String, String>> {
    let (mut r, files) = made(data, Some(RUN), linux());
    let there = files.into_iter().find(|(n, _)| n == OWN).map(|(_, t)| Ok(t));
    there.or_else(|| r.left_out.pop().map(|(name, why)| if name == OWN { Err(why) } else { panic!("{name}: {why}") }))
}

/// The original game writes its log into the game's folder.
#[test]
fn the_log_in_the_games_folder_does_not_go_in() {
    let d = tempfile::tempdir().unwrap();
    let (data, game) = (d.path().join("data"), d.path().join("game"));
    crate::setup::state::SetupState::new(game.clone()).save(&data).unwrap();
    write_at(&data.join("sessions").join(RUN).join("live.json"), "{}", 60);
    write_at(&game.join("system/RavenShield.log"), "NEVER\n", 50);
    assert_eq!(own_log_of(&data), None);
    #[cfg(unix)]
    {
        std::fs::create_dir_all(data.join("overlay")).unwrap();
        std::os::unix::fs::symlink(game.join("system"), data.join("overlay/system")).unwrap();
        assert_eq!(own_log_of(&data), None);
        std::fs::remove_file(data.join("overlay/system")).unwrap();
        std::fs::create_dir_all(data.join("overlay/system")).unwrap();
        // A link has its own time, which is now.
        std::os::unix::fs::symlink(game.join("system/RavenShield.log"), data.join("overlay/system/RavenShield.log")).unwrap();
        assert!(!matches!(own_log_of(&data), Some(Ok(_))));
    }
}

/// The session's copy and the log it was made from go in once.
#[test]
fn the_same_log_does_not_go_in_twice() {
    let d = tempfile::tempdir().unwrap();
    let copy = d.path().join("sessions").join(RUN).join("game-log.txt");
    let own = d.path().join("overlay/system/RavenShield.log");
    // The copy has another sign for a letter that is no UTF-8.
    write_at(&own, b"Log: Log file open\r\nZ\xebro died\r\nthe end\r\n", 60);
    write_at(&copy, "Log: Log file open\r\nZ\u{fffd}ro died\r\nthe end\r\n", 60);
    assert_eq!(own_log_of(d.path()), None);
    write_at(&copy, "Log: Log file open\r\nZ\u{fffd}ro died\r\n", 60);
    assert_eq!(own_log_of(d.path()), Some(Ok("Log: Log file open\nZ\u{eb}ro died\nthe end\n".into())));
}

#[test]
fn the_end_of_a_long_log_of_the_game_goes_in() {
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    let line = |n: usize| format!("{n:07} a line of the log\n");
    let log = FIRST.to_string() + &(0..400_000).map(line).collect::<String>();
    write_at(&session.join("live.json"), "{}", 60);
    write_at(&d.path().join("overlay/system/RavenShield.log"), &log, 60);
    // With the session's copy there is room for less.
    for most in [6 * MB, MB] {
        let text = own_log_of(d.path()).unwrap().unwrap();
        assert!(text.starts_with("# The oldest ") && text.ends_with(&line(399_999)), "{most}");
        assert!(text.len() < most + 100 && text.len() > most - 100, "{} of {most}", text.len());
        write_at(&session.join("game-log.txt"), "another\n", 60);
    }
    // Names that nobody can know all of.
    let names: String = (0..MOST_PLAYERS + 1).map(|n| format!("Browse: x?Name=Al{n}x?team=1\n")).collect();
    write_at(&d.path().join("overlay/system/RavenShield.log"), names, 60);
    let (r, _) = made(d.path(), Some(RUN), linux());
    let left: Vec<&str> = r.left_out.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(left, ["session/game-log.txt", "session/live.json", OWN]);
}

#[test]
fn of_a_long_file_the_oldest_part_is_cut() {
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    let line = |n: usize| format!("{n:07} a line of the log\n");
    let log = FIRST.to_string() + &(0..400_000).map(line).collect::<String>();
    write(&session.join("game-log.txt"), &log);
    let mem: String = (0..100_000).map(|n| row(&n.to_string())).collect();
    write(&session.join("mem.csv"), format!("{}{mem}", crate::devenv::hostmem::CSV_HEADER));
    let dt = "0.0166\n".repeat(600_000);
    write(&session.join("dt.txt"), dt);
    let events: String = (0..200_000).map(|n| format!("{{\"kind\":\"x\",\"n\":{n},\"why\":\"because of that\"}}\n")).collect();
    write(&session.join("events.jsonl"), format!("{{\"kind\":\"start\"}}\n{events}"));
    let (r, files) = made(d.path(), Some(RUN), linux());
    assert_eq!(r.left_out, []);
    let all: usize = files.iter().map(|(_, t)| t.len()).sum();
    assert!(all < 25_000_000 && r.size < 25_000_000, "{all}");
    let text = |n: &str| files.iter().find(|(f, _)| f == n).unwrap().1.as_str();
    let log = text("session/game-log.txt");
    assert!(log.starts_with("# The oldest ") && log.ends_with(&line(399_999)) && log.len() < 6 * MB + 100);
    let mem: Vec<&str> = text("session/mem.csv").lines().take(2).collect();
    assert!(mem[0].starts_with("# The oldest ") && mem[1] == crate::devenv::hostmem::CSV_HEADER.trim_end(), "{mem:?}");
    let events = text("session/events.jsonl");
    assert!(events.starts_with("{\"kind\":\"start\"}\n") && events.contains("\"n\":199999,"));
    assert!(events.lines().last().unwrap().contains("were cut"));
}

#[test]
fn no_report_is_written_over() {
    let d = tempfile::tempdir().unwrap();
    let names: Vec<String> = (0..3)
        .map(|_| made(d.path(), None, linux()).0.zip.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    let want = ["", "-2", "-3"].map(|n| format!("open-r63-report-20261231-062027{n}.zip"));
    assert_eq!(names, want);
    assert_eq!(std::fs::read_dir(d.path().join(FOLDER)).unwrap().count(), 3, "nothing else is left there");
}

#[test]
fn a_folder_that_cannot_be_written_says_so() {
    let d = tempfile::tempdir().unwrap();
    write(&d.path().join(FOLDER), "a file is in the way");
    let r = make_with(d.path(), &asked(None), linux(), &computer(), at(0));
    assert!(r.unwrap_err().starts_with("The zip could not be written to "));
}

#[test]
fn the_runs_are_listed_newest_first() {
    let d = tempfile::tempdir().unwrap();
    let sessions = d.path().join("sessions");
    for name in ["20261230-235959-9", RUN, "20261231-062027-4711.2", "20261231-062027-4711.10", "20261231-062027-4711.9", "notes", "20261399-000000-1", "20261231-0620-1"] {
        std::fs::create_dir_all(sessions.join(name)).unwrap();
    }
    write(&sessions.join(RUN).join("crash.txt"), "x");
    let all = runs(d.path());
    let names: Vec<(&str, bool)> = all.iter().map(|r| (r.name.as_str(), r.crashed)).collect();
    let numbered = [".10", ".9", ".2"].map(|n| format!("{RUN}{n}"));
    let numbered: Vec<(&str, bool)> = numbered.iter().map(|n| (n.as_str(), false)).collect();
    assert_eq!(names, [numbered, vec![(RUN, true), ("20261230-235959-9", false)]].concat());
    for secs in [0, 951_782_400, 1_798_698_027, 4_102_444_799] {
        assert_eq!(began(&format!("{}-1", stamp(at(secs)))), Some(at(secs)));
    }
}

#[test]
fn the_form_has_the_version_and_the_system_and_no_more() {
    let mut c = computer();
    c.system = "Ex & ample=Linux #4 ü".into();
    c.processor = "P".repeat(5000);
    let private = Private::new(&linux());
    let form = form_address("0.1.0 abc1234", &c, "Card\nof sam", Some((1920, 1080)), &private);
    assert!(form.starts_with(&format!("{}&version=0.1.0%20abc1234&platform=Linux%20%28x86-64%20PC%29&", plain_form())));
    assert!(form.contains("platform-details=Linux%20%28x86-64%20PC%29%3A%20Ex%20%26%20ample%3DLinux%20%234%20%C3%BC%2C"));
    assert!(form.len() <= LONGEST_ADDRESS, "{}", form.len());
    assert!(form.bytes().all(|b| b.is_ascii_alphanumeric() || b":/?=&-._~%".contains(&b)), "{form}");
    assert_eq!(form.matches('&').count(), 3);
    // The name of the card comes from its driver.
    c.processor = "P".into();
    let form = form_address("1", &c, &"C".repeat(500), None, &private);
    assert!(form.ends_with(&format!("P%2C%20{}", "C".repeat(80))), "{form}");
    // It is cleaned before it is cut: a half name is not known.
    let form = form_address("1", &c, &("A".repeat(76) + " Foxworth"), None, &private);
    assert!(!form.contains("Fox") && form.contains(&("A".repeat(76) + "%20%3Cus")), "{form}");
    let form = form_address("1", &c, "Card\nof sam", Some((1920, 1080)), &private);
    assert!(form.ends_with("P%2C%20Card%20of%20%3Cuser%3E%2C%20screen%201920%20x%201080"), "{form}");
}

/// The form in the repository has the fields that the address fills in.
#[test]
fn the_form_in_the_repository_has_these_fields() {
    let form = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.github/ISSUE_TEMPLATE/bug_report.yml"));
    // A checkout on Windows can have other line ends.
    let form = form.expect("bug_report.yml").replace("\r\n", "\n");
    for id in ["version", "platform", "platform-details"] {
        assert!(form.contains(&format!("    id: {id}\n")), "{id}");
    }
    for p in [Platform::Linux, Platform::SteamDeck, Platform::Windows, Platform::Other] {
        assert!(form.contains(&format!("        - {}\n", p.in_form())), "{p:?}");
    }
}

/// `RS3_REPORT_DATA=<a copy of a player folder>`: makes a report of each of its runs as the launcher
/// does, and says what is in it. For a look at real files, which never go into the repository.
#[test]
#[ignore = "needs a copy of a player folder"]
fn reports_of_a_real_player_folder() {
    let Some(data) = std::env::var_os("RS3_REPORT_DATA").map(PathBuf::from) else {
        return;
    };
    for run in runs(&data) {
        let began = std::time::Instant::now();
        let r = make(&data, &Asked { run: Some(run.name.clone()), ..asked(None) }).unwrap();
        let took = began.elapsed().as_secs_f64();
        println!("{} crashed {}: {} files, {}, left out {:?}, {took:.1} s", run.name, run.crashed, r.files.len(), r.zip.display(), r.left_out);
    }
}

/// The game writes its log in one byte for each letter on many systems, or in UTF-16.
#[test]
fn a_game_log_that_is_not_utf_8_goes_in_and_is_cleaned() {
    let log = "Log: Log file open\nBrowse: Entry.rsm?Name=Zo\u{eb} Dr\u{f4}le?team=1\r\nzo\u{eb} dr\u{f4}le died\nthe end\n";
    let one: Vec<u8> = log.chars().map(|c| c as u8).collect();
    let wide: Vec<u8> = log.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let big: Vec<u8> = [0xfe, 0xff].into_iter().chain(log.encode_utf16().flat_map(u16::to_be_bytes)).collect();
    let marked = [&[0xff, 0xfe][..], &wide].concat();
    let torn = [log.as_bytes(), &[0; 5000]].concat();
    for bytes in [one.clone(), wide, marked, big, torn, log.as_bytes().to_vec()] {
        let d = tempfile::tempdir().unwrap();
        write(&d.path().join("sessions").join(RUN).join("game-log.txt"), &bytes);
        let (r, files) = made(d.path(), Some(RUN), linux());
        assert_eq!(r.left_out, [], "{:?}", &bytes[..8]);
        let cleaned = "Log: Log file open\nBrowse: Entry.rsm?Name=<player>?team=1\n<player> died\nthe end\n";
        // Of one byte for each letter nobody knows which letters they are, and the name has such.
        let without = "# 2 lines were left out: their letters cannot be read for certain, and a name can be in them.\n\
            Log: Log file open\nthe end\n";
        assert_eq!(files[1].1, if bytes == one { without } else { cleaned });
    }
}

/// A letter of another kind in one line does not spoil the others.
#[test]
fn a_log_with_letters_of_two_kinds() {
    assert_eq!(any_text(b"gr\xc3\xbcn\ngr\xfcn\n"), "gr\u{fc}n\ngr\u{fc}n\n");
}

/// The last letter can be cut in a file that is being written. In one byte for each letter it is whole.
#[test]
fn the_last_letter_of_a_file() {
    assert_eq!(any_text(b"gr\xc3\xbcn\ngr\xc3"), "gr\u{fc}n\ngr");
    assert_eq!(any_text(b"\xc3\xbc\xc3"), "\u{fc}");
    assert_eq!(any_text(b"[DefaultPlayer]\r\nName=Zo\xeb"), "[DefaultPlayer]\r\nName=Zo\u{eb}");
    assert_eq!(any_text(b"gr\xc3\xbcn\ngr\xfcn\nZo\xeb"), "gr\u{fc}n\ngr\u{fc}n\nZo\u{eb}");

    let d = tempfile::tempdir().unwrap();
    write(&d.path().join("overlay/Save/Profiles/user.ini"), b"[DefaultPlayer]\r\nName=Zo\xeb");
    write(&d.path().join("sessions").join(RUN).join("game-log.txt"), "Log: Log file open\nZo\u{eb} died\nthe end\n");
    let (_, files) = made(d.path(), Some(RUN), linux());
    assert_eq!(files[1].1, "Log: Log file open\n<player> died\nthe end\n");
}

/// A zero or two at the end of a short text do not make it UTF-16.
#[test]
fn a_short_text_with_a_zero() {
    for (bytes, want) in [(&b"ok\0"[..], "ok"), (b"o\0", "o"), (b"\0ok", "ok"), (b"o\0k\0", "ok"), (b"\0o\0k", "ok")] {
        assert_eq!(any_text(bytes), want, "{bytes:?}");
    }
}

#[test]
fn a_card_of_another_run_is_not_named() {
    let d = tempfile::tempdir().unwrap();
    let sessions = d.path().join("sessions");
    write(&sessions.join("20261230-000000-1/events.jsonl"), "{\"kind\":\"gpu\",\"card\":\"Old card\"}\n");
    write(&sessions.join(RUN).join("events.jsonl"), "{\"kind\":\"start\"}\n");
    let (_, files) = made(d.path(), Some(RUN), linux());
    assert!(files[0].1.contains("Graphics card: not known\n"), "{}", files[0].1);
}

#[test]
fn a_file_over_its_limit() {
    let d = tempfile::tempdir().unwrap();
    let line = "a line of the launcher\n";
    write(&d.path().join("launcher.log"), line.repeat(40_000));
    let session = d.path().join("sessions").join(RUN);
    write(&session.join("live.json"), format!("{{\"n\":[{}1]}}", "1,".repeat(600_000)));
    // These are read to know something, and are too large for that.
    for name in ["setup.json", "last-run.json", "settings.toml", "mod-profiles/x.json"] {
        write(&d.path().join(name), " ".repeat(2 * MB));
    }
    let (r, files) = made(d.path(), Some(RUN), linux());
    let left: Vec<&str> = r.left_out.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(left, ["settings.toml", "session/live.json"]);
    let log = &files[1].1;
    assert!(log.starts_with("# The oldest ") && log.len() < 257 * KB && log.len() > 255 * KB, "{}", log.len());
    assert!(files[0].1.contains("  profile 1: its file is damaged\n"), "{}", files[0].1);
}

#[test]
fn what_the_player_typed_in_the_settings_and_the_mode_does_not_go_in() {
    let d = tempfile::tempdir().unwrap();
    write(&d.path().join("settings.toml"), "fov = 95\nexec = \"Annabel\"\npad = \"dear\"\nmine = \"diary\"\n");
    write(&d.path().join("mod-profiles/zombies.json"), r#"{"name":"zombies","mod_keyword":"Z","layers":["Zombies"],"title":"Annabel's"}"#);
    let (_, files) = made(d.path(), None, linux());
    for (name, text) in &files {
        for typed in ["Annabel", "dear", "diary", "mine"] {
            assert!(!text.contains(typed), "{typed} is in {name}:\n{text}");
        }
    }
    assert!(files[0].1.contains("  Vanilla [RavenShield]: no mods\n  Zombies [Z]: Zombies\n"), "{}", files[0].1);
    assert!(files[1].1.contains("\nfov = 95\n") && files[1].1.contains("no known settings: "), "{}", files[1].1);
    assert_eq!(forced_mode("JIT"), "jit");
    assert_eq!(forced_mode("/homes/sam"), "not a mode that is known");
}

/// What a run without anybody else writes. A line of these is no mark of a network game.
const ALONE: &str = "Log: Log file open, 12/31/26 06:20:28\n\
    Init: Command line: -log\n\
    Log: Browse: Entry.rsm?Name=Old Tom?team=1\n\
    Log: LoadMap: Oil_Refinery?SpawnNum=0?Name=Old Tom?Class=R6Engine.R6Rainbow\n\
    Log: Bringing Level Oil_Refinery.myLevel up for play (0) appSeconds: 12.5\n\
    ScriptLog: Game class is 'R6TerroristHuntGame'\n\
    ScriptLog: [OpenRVS.OpenHTTPClient] callback: server_list\n\
    ScriptLog: ClientBeaconReceiver initialized\n\
    Warning: using multiplayer mod X in single-player\n\
    ScriptLog: the end\n";

type Pairs = Vec<(String, String)>;

/// The files of a run with these logs: the session's copy, the game's own and the end in the crash
/// report. Says which are in the zip with the log's text, and what was left out for which reason.
fn of_logs(copy: Option<&[u8]>, own: Option<&[u8]>, crash: Option<&str>) -> (Pairs, Pairs) {
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    write_at(&session.join("dt.txt"), "0.5\n", 60);
    if let Some(copy) = copy {
        write_at(&session.join("game-log.txt"), copy, 60);
    }
    if let Some(own) = own {
        write_at(&d.path().join("overlay/system/RavenShield.log"), own, 60);
    }
    if let Some(log) = crash {
        let text = format!("== error ==\nit failed\n== game log (last 80 lines) ==\n{log}\n== config ==\nbackend Winit, renderer Wgpu, pad Auto, args [\"-log\"]\n");
        write_at(&session.join("crash.txt"), text, 60);
    }
    let (r, files) = made(d.path(), Some(RUN), linux());
    (files, r.left_out)
}

/// In a network game the scripts write other players' names, in sentences of every kind.
#[test]
fn the_logs_of_a_network_game_stay_out() {
    let why = |name: &str| (name.to_string(), "other players' names can be in it".to_string());
    let all = [why("session/game-log.txt"), why("session/RavenShield.log"), why("the game's log in session/crash.txt")];
    let end = "ScriptLog: Rook Nine was here\nScriptLog: the end\n";
    for mark in [
        "Log: Browse: 192.0.2.1:7777/Index.rsm?Name=Old Tom",
        "Log: Browse: tower77/Oil_Refinery?Name=Old Tom",
        "Log: LoadMap: tower77:7777/Oil_Refinery?Name=Old Tom",
        "Browse: 192.0.2.1/Index.rsm",
        "Log: Browse: Oil_Refinery?Listen?Name=Old Tom",
        "Log: LoadMap: Oil_Refinery?Name=Old Tom?AuthID1=5?AuthID2=6",
        "Init: Game client on port 7777, rate 20000",
        "Init: TcpNetDriver on port 7777",
        "DevNet: something of the network",
        "DevNetTraffic: something of the network",
        "NetComeGo: Open Oil_Refinery 12/31/26 192.0.2.1",
        "Log: Client netspeed is 20000",
        "Log: Server switch level: Oil_Refinery",
        "ScriptLog: <<KICK>> Rook Nine",
        "ScriptLog: Rook Nine set vote yes to kick",
        "ScriptLog: Rook Nine logged in as an Administrator",
        "ScriptLog: Rook Nine changed password to hunter2",
        "ScriptLog: AutoBalance: Rook Nine",
        "Log: (GSClient) logged on",
    ] {
        // At the beginning, far before what is kept; in the middle; and as the last whole line.
        let far = format!("{FIRST}{mark}\n{}{end}", "ScriptLog: a line\n".repeat(400_000));
        let near = format!("{ALONE}{mark}\r\n{end}");
        let last = format!("{ALONE}{end}{mark}\n");
        for log in if mark.contains("Index.rsm?") { vec![far, near, last] } else { vec![near, last] } {
            let own = format!("{log}more\n");
            let (files, left) = of_logs(Some(log.as_bytes()), Some(own.as_bytes()), Some(end));
            let left: BTreeSet<_> = left.into_iter().collect();
            assert_eq!(left, all.iter().cloned().collect(), "{mark}");
            for (name, text) in &files {
                assert!(!text.contains("Rook Nine") && !text.contains("tower77") && !text.contains("hunter2"), "{mark}: {name}\n{text}");
            }
            let crash = &files.iter().find(|(n, _)| n == "session/crash.txt").unwrap().1;
            assert!(crash.contains("it failed\n") && crash.contains("backend Winit"), "{crash}");
            assert!(crash.contains("(left out: other players' names can be in it)"), "{crash}");
            assert!(files[0].1.contains("  session/game-log.txt was left out: other players' names can be in it\n"), "{}", files[0].1);
        }
        // In UTF-16 too, and one of the logs is enough.
        let wide: Vec<u8> = format!("{ALONE}{mark}\n").encode_utf16().flat_map(u16::to_le_bytes).collect();
        let (_, left) = of_logs(Some(ALONE.as_bytes()), Some(&wide), None);
        assert_eq!(left, all[..2], "{mark}");
        let (_, left) = of_logs(Some(ALONE.as_bytes()), None, Some(mark));
        assert_eq!(left, [all[2].clone(), all[0].clone()], "{mark}");
    }
}

#[test]
fn the_logs_of_a_run_alone_go_in() {
    let own = format!("{ALONE}more\n");
    let (files, left) = of_logs(Some(ALONE.as_bytes()), Some(own.as_bytes()), Some("ScriptLog: the end"));
    assert_eq!(left, []);
    for name in ["session/game-log.txt", OWN, "session/crash.txt"] {
        assert!(files.iter().any(|(n, t)| n == name && t.contains("ScriptLog: the end\n")), "{name}");
    }
}

/// Only a whole log says that nobody else was there.
#[test]
fn a_log_that_is_not_whole_stays_out() {
    let why = "other players' names can be in it";
    let left = |copy: Option<&str>, own: Option<&str>, crash| -> Vec<String> {
        let (_, left) = of_logs(copy.map(str::as_bytes), own.map(str::as_bytes), crash);
        left.into_iter().map(|(n, w)| { assert_eq!(w, why); n }).collect()
    };
    // As the end of a run cuts a very long log.
    let long = ALONE.to_string() + &"ScriptLog: a line\n".repeat(1000);
    let cut = crate::bound_log(&long, 9000, 2000).into_owned();
    assert!(cut.contains("[rs3: "));
    let torn = &ALONE[FIRST.len()..];
    let wide_line = format!("{ALONE}{}\n", "x".repeat(LONGEST_LINE + 1));
    for log in [&cut, torn, &wide_line] {
        assert_eq!(left(Some(log), None, None), ["session/game-log.txt"]);
        // The game's own is there from its beginning.
        assert_eq!(left(Some(log), Some(ALONE), Some("a line")), Vec::<String>::new());
    }
    assert_eq!(left(None, None, Some("a line")), ["the game's log in session/crash.txt"]);
    assert_eq!(left(None, Some(ALONE), Some("a line")), Vec::<String>::new());
}

/// Half a name is not known: a line that is cut goes, at the beginning and at the end.
#[test]
fn half_a_line_does_not_go_in() {
    let d = tempfile::tempdir().unwrap();
    let session = d.path().join("sessions").join(RUN);
    write(&d.path().join("launcher.log"), "a whole line\nRed_Vix");
    write(&session.join("game-log.txt"), format!("{FIRST}a whole line\nBrowse: x?Name=Bobby Q"));
    write(&session.join("crash.txt"), "== error ==\na whole line\nof Red_Vix");
    let (r, files) = made(d.path(), Some(RUN), linux());
    assert_eq!(r.left_out, []);
    let text = |n: &str| files.iter().find(|(f, _)| f == n).unwrap().1.as_str();
    assert_eq!(text("launcher.log"), "a whole line\n");
    assert_eq!(text("session/game-log.txt"), [FIRST, "a whole line\n"].concat());
    assert_eq!(text("session/crash.txt"), "== error ==\na whole line\n");
    // The cut falls into the name.
    let start = "x of Red_Vixen\n";
    let rest = "a line of it\n".repeat(30_000);
    let rest = &rest[rest.len() - (256 * KB - 6)..];
    write(&d.path().join("launcher.log"), format!("{start}{rest}"));
    let (_, files) = made(d.path(), None, linux());
    assert!(!files[1].1.contains("ixen"), "{}", &files[1].1[..200]);
}

/// Names that could not be read are not the same as no names.
#[test]
fn a_user_ini_that_cannot_be_read() {
    let left = |ini: &dyn Fn(&Path)| -> Vec<(String, String)> {
        let d = tempfile::tempdir().unwrap();
        write(&d.path().join("launcher.log"), "Old Tom was here\n");
        write(&d.path().join("settings.toml"), "fov = 90\n");
        write(&d.path().join("last-run.json"), r#"{"run":null,"profile":null,"ok":false,"restart":false,"reached_menu":false,"report":null,
            "error":"Old Tom died"}"#);
        write(&d.path().join("sessions").join(RUN).join("dt.txt"), "0.5\n");
        let at = d.path().join("overlay/Save/Profiles/user.ini");
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        ini(&at);
        let (r, files) = made(d.path(), Some(RUN), linux());
        assert!(files.iter().any(|(n, _)| n == "settings.toml") && files.iter().any(|(n, _)| n == "session/dt.txt"));
        assert!(files.iter().all(|(_, t)| !t.contains("Old Tom")), "{files:?}");
        r.left_out
    };
    let want = [("launcher.log".to_string(), "the names of the players could not be read".to_string())];
    let large = format!("[DefaultPlayer]\n{}Name=Old Tom\n", "; a remark\n".repeat(100_000));
    assert_eq!(left(&|at| write(at, &large)), want);
    assert_eq!(left(&|at| write(at, "[DefaultPlayer]\nName=Old Tom\n")), []);
    #[cfg(unix)]
    {
        assert_eq!(left(&|at| std::os::unix::fs::symlink("/not/there", at).unwrap()), want);
        // A link to a file that can be read says the name.
        assert_eq!(left(&|at| {
            let real = at.with_file_name("other.ini");
            write(&real, "[DefaultPlayer]\nName=Old Tom\n");
            std::os::unix::fs::symlink(real, at).unwrap();
        }), []);
    }
}

/// In a file of an unknown character set a name with other letters cannot be found.
#[test]
fn letters_that_nobody_can_read() {
    let run = |players: &[&str], text: &[u8]| {
        let d = tempfile::tempdir().unwrap();
        write(&d.path().join("launcher.log"), text);
        let known = Known { players: strings(players), ..linux() };
        made(d.path(), None, known).1.remove(1).1
    };
    // The same name in the character set for Cyrillic.
    let log = b"a line\n\xc8\xe2\xe0\xed died\nthe end\n";
    let note = "# 1 lines were left out: their letters cannot be read for certain, and a name can be in them.\n";
    assert_eq!(run(&["\u{418}\u{432}\u{430}\u{43d}"], log), [note, "a line\nthe end\n"].concat());
    // Without such a name nothing is hidden in them.
    assert_eq!(run(&["Jo"], b"a line\ngr\xfcn\n"), "a line\ngr\u{fc}n\n");
    // In UTF-8 the letters are known.
    let name = "\u{418}\u{432}\u{430}\u{43d}";
    assert_eq!(run(&[name], format!("a line\n{name} died \u{fc}\n").as_bytes()), "a line\n<player> died \u{fc}\n");
}

#[test]
fn short_names_with_a_dot() {
    check(
        &Known::default(),
        &[
            ("of TOWER.SAMFOX~1 now", "of TOWER.<file> now"),
            ("of SAMFOX~1.TOW now", "of <file> now"),
            (r"SAMFOX~1.TOW\x", r"<file>\x"),
            ("SAMFOX~1.DLL and SAMFOX~1.", "<file>.DLL and <file>."),
        ],
    );
}

/// Every number that Steam can give, and none beside them.
#[test]
fn the_account_numbers_of_steam() {
    let first = 76_561_197_960_265_728_u64;
    let p = Private::new(&Known::default());
    for id in [first, first + 1, first + 39_734_272, 76_561_200_000_000_000, ACCOUNT - 1, ACCOUNT] {
        assert_eq!(p.text(&format!("id {id}.")).as_deref(), Some("id <address>."), "{id}");
    }
    for id in [first - 1, ACCOUNT + 1] {
        assert_eq!(p.text(&format!("id {id}.")), Some(format!("id {id}.")));
    }
}

/// The names are looked for in the bytes that go in, also when the file is another one a moment later.
#[test]
fn each_file_is_read_once() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("sessions").join(RUN).join("game-log.txt");
    let of = |name: &str| format!("{FIRST}Browse: x?Name={name}?team=1\n{}{name} died\n", "a line of the log\n".repeat(20_000));
    let both = ["Alma Pike", "Bert Rook"];
    let texts = both.map(of);
    write(&log, &texts[0]);
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            for text in texts.iter().cycle() {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                write(&log.with_file_name("next"), text);
                std::fs::rename(log.with_file_name("next"), &log).unwrap();
            }
        });
        let leaks: usize = (0..25)
            .map(|_| made(d.path(), Some(RUN), linux()).1)
            .filter(|files| files.iter().any(|(_, t)| both.iter().any(|name| t.contains(name))))
            .count();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(leaks, 0);
    });
}

/// To look through a line without an end can take very long, and it is no line of a log.
#[test]
fn a_line_that_is_too_long_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let long = |sign: &str, n: usize| sign.repeat(n / sign.len() + 1);
    let lines = ["a line".to_string(), long("/a", 8 * MB), "x".repeat(LONGEST_LINE), long("Name=Old Tom ", 100 * KB), "the end".into()];
    write(&d.path().join("launcher.log"), lines.join("\n") + "\n");
    let (done, wait) = std::sync::mpsc::channel();
    let data = d.path().to_path_buf();
    std::thread::spawn(move || {
        let _ = done.send(made(&data, None, linux()));
    });
    let (r, files) = wait.recv_timeout(Duration::from_secs(60)).expect("it takes over a minute");
    assert_eq!(r.left_out, []);
    let want = format!("# 2 lines over 64 KB were left out.\na line\n{}\nthe end\n", "x".repeat(LONGEST_LINE));
    assert!(files[1].1 == want, "{}", &files[1].1[..100]);
}
