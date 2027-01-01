//! Other people in the game's log. In a network game its scripts write the names of all who play, who
//! was kicked and even a changed password, in sentences of every kind. The text of such a run does not
//! go in, and in doubt neither does any other.

/// Why the text does not go in.
pub(super) const WHY: &str = "other players' names can be in it";

/// What the engine writes in its first line. Without it the log is not whole, and what its beginning
/// said is not known.
const FIRST: &str = "log: log file open";
/// In the line where the session's copy of a very long log was cut in the middle ([`crate::bound_log`]).
const CUT: [&str; 2] = ["[rs3: ", " bytes of the game log cut here"];

/// What is only written in a network game, in small letters: by the engine's network driver, by the
/// login of the game's online service, and by the game's scripts to or about the others.
const MARKS: [&str; 32] = [
    // The address of a map that others can join, and what a player says who joins.
    "?listen", "?authid",
    "netcomego:", "devnet:", "devnettraffic:", "tcpnetdriver on port", "game client on port", "client netspeed is",
    "failed to listen:", "failed challenge.", "unwanted channel of type", "port unreachable from",
    "corrupted packet data from", "server switch level:",
    "egs_client", "egs_server", "(gsclient)", "gsclientspw", "msclient_", "lobbyserver",
    "<<kick>>", "<<changemap>>", "<adminkick>", "set vote yes to", "set vote no to", "logged in as an administrator",
    "changed password to", "admin command", "autobalance:", "refreshmplayerinfo", "votemessage displaying:", " bspectator=",
];

/// Whether someone else can be named in these logs of one run, each with whether all its lines are here,
/// and in the end of its log that stands in `crash`. Only a whole log without a mark says that nobody
/// was there.
pub(super) fn can_be_named(logs: &[(&str, bool)], crash: &str) -> bool {
    let marked = |text: &str| text.lines().any(is_marked);
    let is_whole = |text: &str| {
        let first = text.trim_start_matches('\u{feff}').lines().next().unwrap_or_default().to_ascii_lowercase();
        first.starts_with(FIRST) && !text.lines().any(|l| l.starts_with(CUT[0]) && l.contains(CUT[1]))
    };
    logs.iter().any(|(l, _)| marked(l)) || marked(crash) || !logs.iter().any(|(l, all)| *all && is_whole(l))
}

fn is_marked(line: &str) -> bool {
    let low = line.to_ascii_lowercase();
    MARKS.iter().any(|m| low.contains(m)) || goes_to_a_host(&low)
}

/// `Log: Browse: 192.0.2.1:7777/Index?Name=x`: the address of a map on this computer has only the map.
fn goes_to_a_host(low: &str) -> bool {
    let rest = low.strip_prefix("log: ").unwrap_or(low);
    let address = rest.strip_prefix("browse: ").or_else(|| rest.strip_prefix("loadmap: "));
    address.is_some_and(|a| a.split('?').next().unwrap_or_default().contains(['/', ':']))
}
