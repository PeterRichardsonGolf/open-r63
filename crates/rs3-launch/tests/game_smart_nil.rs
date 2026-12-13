//! "Can't do that": the team's spoken reply `RMV_TeamOrderFromLeadNil` (played by `R6RainbowTeam.ActionCompleted(false)`,
//! when a team order fails). Players hear it far more often after LB (the mod's SmartCommand) than after the
//! stock rose's Team Move To to the same spot. One Banking House run orders eight floor spots with LB and then with the
//! stock rose call (`StockMove_EX`), the voice spy (`bVoiceSpy`) logging every member voice. The tests pair each LB
//! order with the stock order to the same aim. Game-gated.

mod common;

use std::sync::OnceLock;

const BINDS: &[(&str, &str)] = &[("F5", "SmartCommand"), ("F4", "SmartAim"), ("V", "StockMove_EX")];
const SPY: &str = "[SmartTarget.SmartTargetCA]\r\nbVoiceSpy=True\r\n";

fn mission() -> Option<&'static common::Run> {
    static RUN: OnceLock<Option<common::Run>> = OnceLock::new();
    RUN.get_or_init(|| {
        if let Some(why) = common::skip_reason(false) {
            common::skipped("game_smart_nil", &why);
            return None;
        }
        Some(common::run_full_ini("smart-nil", include_str!("scripts/smart_nil.txt"), false, (640, 480), BINDS, None, Some(SPY)))
    })
    .as_ref()
}

/// Each order of the run, in order: (kind, whether a Nil voice followed before the next order, the order's line).
fn orders(r: &common::Run) -> Vec<(&'static str, bool, String)> {
    let mut out: Vec<(&'static str, bool, String)> = Vec::new();
    for l in r.lines("[SmartTarget]") {
        if l.contains("] smart command: move to") {
            out.push(("lb", false, l.to_owned()));
        } else if l.contains("] stock move to") {
            out.push(("stock", false, l.to_owned()));
        } else if l.contains("voice member RMV_TeamOrderFromLeadNil")
            && let Some(o) = out.last_mut()
        {
            o.1 = true;
        }
    }
    out
}

#[test]
fn the_spy_sees_the_teams_voices_and_both_kinds_of_order_were_sent() {
    let Some(r) = mission() else { return };
    let o = orders(r);
    assert!(!r.lines("voice guard on the player").is_empty(), "the voice guard never installed");
    assert!(!r.lines("voice member RMV_TeamMoveOut").is_empty(), "no move was acknowledged:\n{}", r.lines("[SmartTarget]").join("\n"));
    let lb = o.iter().filter(|x| x.0 == "lb").count();
    let st = o.iter().filter(|x| x.0 == "stock").count();
    assert!(lb >= 4 && st >= 4, "orders sent: lb {lb}, stock {st}:\n{}", r.lines("[SmartTarget]").iter().filter(|l| l.contains("move to") || l.contains("stock move")).cloned().collect::<Vec<_>>().join("\n"));
}

#[test]
fn an_lb_move_the_team_rejects_is_retried_and_draws_cant_do_that_only_when_every_fallback_failed() {
    let Some(r) = mission() else { return };
    let o = orders(r);
    let nil_lb: Vec<&String> = o.iter().filter(|x| x.0 == "lb" && x.1).map(|x| &x.2).collect();
    let nil_stock = o.iter().filter(|x| x.0 == "stock" && x.1).count();
    // The first run (before the guard) had LB drawing the Nil reply 3 times of 8 and the stock rose just as often at the same
    // spots. The guard retries a rejected move at the nearest navigation floor and back toward the player, and plays the Nil
    // only when that fails too.
    assert!(!r.lines("move retry").is_empty(), "the guard never retried a move:\n{}", r.lines("[SmartTarget]").iter().filter(|l| l.contains("voice") || l.contains("retry")).cloned().collect::<Vec<_>>().join("\n"));
    assert!(!r.lines("voice swallowed: can't do that").is_empty(), "the rejected move's Nil was held back");
    assert!(
        nil_lb.len() <= 1,
        "LB still drew {} Nil replies after its retries (the stock rose {nil_stock}):\n{}",
        nil_lb.len(),
        nil_lb.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")
    );
}
