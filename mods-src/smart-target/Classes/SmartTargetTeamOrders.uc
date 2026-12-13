//=============================================================================
// SmartTargetTeamOrders: the TEAM page's lines, fired per team. FillTeams reads the three teams
// into the ctx's team inputs; Fire refills them, asks SmartTargetTeamRows which slots the line fires
// for now, and sends the order to each of them. A selection of operators wins over the ticks, as
// everywhere else. Every line logs `[Cmd] team fire ...` and one `[Cmd] team order ...` per team.
//=============================================================================
class SmartTargetTeamOrders extends Object abstract;

const CODE_SEARCH = 7001;
const CODE_CAREFUL = 7002;
const CODE_STOP = 7003;
const CODE_REGROUP = 7004;
const CODE_HOLD = 7005;
const CODE_ROE = 7010;        // + 0 Assault, 1 Infiltrate, 2 Recon
const CODE_SPEED = 7020;      // + 0 Blitz, 1 Normal, 2 Cautious
const CODE_RADIO = 7029;      // ECT's Radio Silence
const CODE_GO = 7030;         // + 0 Alpha, 1 Bravo, 2 Charlie, 3 Zulu
const CODE_SWITCH = 7040;     // + slot
const CODE_SEL_TICKED = 7045; // Select Ticked Teams
const CODE_SNIP_HOLD = 7050;
const CODE_SNIP_FREE = 7051;
const CODE_SNIP_UP = 7052;
const CODE_SNIP_DOWN = 7053;

static function R6RainbowTeam TeamAt(SmartTargetCA CA, int ti)
{
    if (CA == None || CA.m_Player == None || CA.m_Player.Level == None || R6AbstractGameInfo(CA.m_Player.Level.Game) == None)
        return None;
    return R6RainbowTeam(R6AbstractGameInfo(CA.m_Player.Level.Game).GetRainbowTeam(ti));
}

// Living members, as SmartTargetSearch.TeamUsable counts them.
static function int Living(R6RainbowTeam T)
{
    local int i, n;

    if (T == None)
        return 0;
    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] != None && T.m_Team[i].IsAlive())
            n++;
    return n;
}

// Living snipers of the team (a member whose primary weapon is a sniper rifle).
static function int LivingSnipers(R6RainbowTeam T)
{
    local int i, n;

    if (T == None)
        return 0;
    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] != None && T.m_Team[i].IsAlive() && class'SmartTargetCmds'.static.IsSniper(T.m_Team[i], false))
            n++;
    return n;
}

// The teams' state into X's team inputs (the ticks stay the caller's).
static function FillTeams(SmartTargetCA CA, SmartTargetCmdCtx X)
{
    local int ti, i;
    local R6RainbowTeam T;
    local SmartTargetSearch S;

    if (CA == None || X == None)
        return;
    S = CA.m_Search;
    CA.GroupSync();
    X.iPlayerSlot = 0;
    for (ti = 0; ti < 3; ti++)
    {
        T = TeamAt(CA, ti);
        X.TeamLive[ti] = Living(T);
        X.TeamPlayer[ti] = 0;
        X.TeamEscort[ti] = 0;
        X.TeamSearch[ti] = 0;
        X.TeamHold[ti] = 0;
        X.TeamRoe[ti] = 0;
        X.TeamSpeed[ti] = 1;
        X.TeamSnipHold[ti] = 0;
        X.TeamSnipers[ti] = 0;
        if (T == None)
            continue;
        if (T.m_bLeaderIsAPlayer || T == CA.m_Player.m_TeamManager)
        {
            X.TeamPlayer[ti] = 1;
            X.iPlayerSlot = ti;
        }
        if (S != None)
        {
            if (T.m_iMemberCount > 0 && S.Escorting(T))
                X.TeamEscort[ti] = 1;
            X.TeamSearch[ti] = S.m_TOn[ti];
        }
        if (T.m_bTeamIsHoldingPosition)
            X.TeamHold[ti] = 1;
        X.TeamRoe[ti] = int(T.m_eMovementMode);
        X.TeamSpeed[ti] = int(T.m_eMovementSpeed);
        if (T.m_bSniperHold)
            X.TeamSnipHold[ti] = 1;
        X.TeamSnipers[ti] = LivingSnipers(T);
    }
    X.iRadio = RadioState(CA);
    X.iGroup = 0;
    X.iGroupMask = 0;
    if (CA.GroupActive())
        for (i = 0; i < CA.m_Group.Length; i++)
        {
            if (CA.m_Group[i] == None)
                continue;
            X.iGroup++;
            ti = CA.TeamSlot(CA.m_Group[i].m_TeamManager);
            if (ti >= 0 && ti < 3)
                X.iGroupMask = X.iGroupMask | (1 << ti);
        }
}

// ECT's Radio Silence (its player controller's bRadioSilence, ECTPlayerController.uc:4): 0 without ECT (no
// such property), 1 off, 2 on.
static function int RadioState(SmartTargetCA CA)
{
    local string s;

    if (CA == None || CA.m_Player == None)
        return 0;
    s = CA.m_Player.GetPropertyText("bRadioSilence");
    if (s == "")
        return 0;
    if (s ~= "True")
        return 2;
    return 1;
}

static function string Slots(int iMask)
{
    local int ti;
    local string s;

    for (ti = 0; ti < 3; ti++)
        if ((iMask & (1 << ti)) != 0)
        {
            if (s != "")
                s = s $ ",";
            s = s $ ti;
        }
    return s;
}

static function OrderLog(int ti, string sLabel, string sResult)
{
    log("[Cmd] team order team=" $ ti @ "order=" $ sLabel @ "result=" $ sResult);
}

// Fires line iCode for the teams it reaches now. False when nothing went out (logged as a refusal).
// Lines that can wait for Zulu (RMB / LT on a line): the team lines and leaves. The go codes, Switch, Select
// Ticked Teams and Radio Silence cannot: the cascade refuses a right click on them (fix pass 2, M4).
static function bool Queueable(int c)
{
    return (c >= CODE_SEARCH && c <= CODE_HOLD) || (c >= CODE_ROE && c < CODE_ROE + 3) || (c >= CODE_SPEED && c < CODE_SPEED + 3)
        || (c >= CODE_SNIP_HOLD && c <= CODE_SNIP_DOWN);
}

// bNoGroup: the set is X's ticks even with operators selected (a queued line releasing on Zulu).
static function bool Fire(SmartTargetCA CA, SmartTargetCmdCtx X, int iCode, bool bZulu, bool bLb, string sLabel, optional bool bNoGroup)
{
    local int m, ti;
    local R6RainbowTeam T;
    local bool bWas;

    if (CA == None || X == None || CA.m_Player == None)
        return false;
    // A TEAM line is an order (Search, regroup, hold...) with no token of its own: the Fast tokens end.
    CA.FastDropAll();
    FillTeams(CA, X);
    if (bNoGroup)
    {
        X.iGroup = 0;
        X.iGroupMask = 0;
    }
    m = class'SmartTargetTeamRows'.static.Fires(X, iCode, bLb);
    if (m == 0)
    {
        log("[Cmd] refused:" @ class'SmartTargetTeamRows'.static.GreyWhy(X, iCode, bLb));
        return false;
    }
    if (bZulu && Queueable(iCode))
    {
        if (!CA.QueueOnZulu(iCode, m, sLabel))
            return false;
        log("[Cmd] team queued code=" $ iCode @ "teams=" $ Slots(m));
        return true;
    }
    log("[Cmd] team fire code=" $ iCode @ "label=" $ sLabel @ "teams=" $ Slots(m) @ "zulu=" $ bZulu);
    if (iCode == CODE_GO + 3)
    {
        Zulu(CA, m, "menu");
        return true;
    }
    switch (iCode)
    {
        case CODE_SEARCH:
        case CODE_CAREFUL:
            if (CA.m_Search == None)
                CA.m_Search = class'SmartTargetSearch'.static.Get(CA);
            if (CA.m_Search == None)
                return false;
            if (X.iGroup > 0)
                CA.m_Search.Order(iCode == CODE_CAREFUL);
            else
                CA.m_Search.Order(iCode == CODE_CAREFUL, m);
            for (ti = 0; ti < 3; ti++)
                if ((m & (1 << ti)) != 0)
                    OrderLog(ti, sLabel, "ok");
            return true;
        case CODE_STOP:
            if (CA.m_Search != None)
                CA.m_Search.StopTeams(m);
            for (ti = 0; ti < 3; ti++)
                if ((m & (1 << ti)) != 0)
                    OrderLog(ti, sLabel, "ok");
            return true;
        case CODE_REGROUP:
            CA.BreachCancel(CA.m_Player.m_TeamManager, "order");
            CA.m_Player.RegroupOnMe();
            OrderLog(X.iPlayerSlot, sLabel, "ok");
            return true;
        case CODE_HOLD:
            Hold(CA, X, m, bLb);
            return true;
        case CODE_SNIP_HOLD:
        case CODE_SNIP_FREE:
            for (ti = 0; ti < 3; ti++)
            {
                if ((m & (1 << ti)) == 0)
                    continue;
                T = TeamAt(CA, ti);
                if (T == None)
                    continue;
                T.m_bSniperHold = iCode == CODE_SNIP_HOLD;
                OrderLog(ti, sLabel, "ok");
            }
            // One voice, the stock sniper order's, on the player's team (it reads that team's flag).
            T = CA.m_Player.m_TeamManager;
            if (T != None && T.m_PlayerVoicesMgr != None && T.m_TeamLeader != None)
            {
                bWas = T.m_bSniperHold;
                T.m_bSniperHold = iCode == CODE_SNIP_HOLD;
                T.PlaySniperOrder();
                T.m_bSniperHold = bWas;
            }
            return true;
        case CODE_SNIP_UP:
        case CODE_SNIP_DOWN:
            class'SmartTargetCmds'.static.SnipersPost(CA, m, iCode == CODE_SNIP_UP);
            for (ti = 0; ti < 3; ti++)
                if ((m & (1 << ti)) != 0)
                    OrderLog(ti, sLabel, "ok");
            return true;
        case CODE_GO:
        case 7031:
        case 7032:
            CA.BreachCancel(CA.m_Player.m_TeamManager, "order");
            if (iCode == CODE_GO)
                CA.m_Player.GoCodeAlpha();
            else if (iCode == CODE_GO + 1)
                CA.m_Player.GoCodeBravo();
            else
                CA.m_Player.GoCodeCharlie();
            OrderLog(-1, sLabel, "ok");
            return true;
        case CODE_SWITCH:
        case 7041:
        case 7042:
            SwitchTo(CA, iCode - CODE_SWITCH);
            OrderLog(iCode - CODE_SWITCH, sLabel, "ok");
            return true;
        case CODE_SEL_TICKED:
            return SelectTicked(CA, m, sLabel);
        case CODE_RADIO:
            // The command the NumPad8 key runs (ECT's exec), then the state it left.
            CA.m_Player.ConsoleCommand("ToggleRadioSilence");
            if (RadioState(CA) == 2)
                OrderLog(-1, sLabel, "on");
            else
                OrderLog(-1, sLabel, "off");
            return true;
    }
    if (iCode >= CODE_ROE && iCode < CODE_ROE + 3)
    {
        for (ti = 0; ti < 3; ti++)
        {
            if ((m & (1 << ti)) == 0)
                continue;
            T = TeamAt(CA, ti);
            if (T == None)
                continue;
            class'SmartTargetSearch'.static.SetRoe(T, iCode - CODE_ROE);
            if (CA.m_Search != None)
                CA.m_Search.SetSaved(ti, iCode - CODE_ROE, -1);
            OrderLog(ti, sLabel, "ok");
        }
        return true;
    }
    if (iCode >= CODE_SPEED && iCode < CODE_SPEED + 3)
    {
        for (ti = 0; ti < 3; ti++)
        {
            if ((m & (1 << ti)) == 0)
                continue;
            T = TeamAt(CA, ti);
            if (T == None)
                continue;
            class'SmartTargetSearch'.static.SetSpeed(T, iCode - CODE_SPEED);
            if (CA.m_Search != None)
                CA.m_Search.SetSaved(ti, -1, iCode - CODE_SPEED);
            OrderLog(ti, sLabel, "ok");
        }
        return true;
    }
    return false;
}

// Select Ticked Teams: each ticked AI team joins one selection through the stock team select
// (SmartTargetCmds.SelectTeam, the old go rose's Select Red / Green / Gold), the first replacing it. A selection
// that ends empty is a refusal.
static function bool SelectTicked(SmartTargetCA CA, int iMask, string sLabel)
{
    local int ti;
    local bool bAdd;

    for (ti = 0; ti < 3; ti++)
    {
        if ((iMask & (1 << ti)) == 0)
            continue;
        class'SmartTargetCmds'.static.SelectTeam(CA, ti + 1, bAdd);
        bAdd = true;
        OrderLog(ti, sLabel, "ok");
    }
    if (CA.m_Group.Length == 0)
    {
        log("[Cmd] refused: nobody to select");
        CA.ShowHud("Nobody to select");
        return false;
    }
    return true;
}

// Zulu for the teams in iMask only: each releases its orders waiting on Zulu (its breach, the stock
// rose's queued order, its plan's Zulu go code), then the TEAM lines queued on Zulu for those teams go
// out. One go-code voice on the player's team.
static function Zulu(SmartTargetCA CA, int iMask, string sSource)
{
    local int ti, n, iWas;
    local R6RainbowTeam T;
    local R6AbstractPlanningInfo Plan;

    for (ti = 0; ti < 3; ti++)
    {
        if ((iMask & (1 << ti)) == 0)
            continue;
        T = TeamAt(CA, ti);
        if (T == None)
            continue;
        if (T.m_bCAWaitingForZuluGoCode)
            iWas = iWas | (1 << ti);
        CA.BreachZuluTeam(ti);
        T.ReceivedZuluGoCode();
        // The team's plan: planning index ti is team slot ti (R6GameInfo builds team ti from
        // m_TeamInfo[ti]; R6Console.SendGoCode notifies all three the same way).
        Plan = None;
        if (CA.Master != None && CA.Master.m_StartGameInfo != None && CA.Master.m_StartGameInfo.m_TeamInfo[ti] != None)
            Plan = CA.Master.m_StartGameInfo.m_TeamInfo[ti].m_pPlanning;
        if (Plan != None)
            Plan.NotifyActionPoint(NODEMSG_GoCodeLaunched, GOCODE_Zulu);
    }
    n = CA.ZuluRelease(iMask);
    if (CA.m_Player.m_TeamManager != None)
        CA.m_Player.m_TeamManager.PlayGoCode(GOCODE_Zulu);
    log("[Cmd] team zulu source=" $ sSource @ "teams=" $ Slots(iMask) @ "released=" $ Slots(iWas) @ "fired=" $ n);
}

// The stock Zulu (the Zulu key or RB tap): the stock exec releases every team; the queued TEAM lines go
// out for every team.
static function ZuluStock(SmartTargetCA CA)
{
    local int ti, n, iWas;
    local R6RainbowTeam T;

    for (ti = 0; ti < 3; ti++)
    {
        T = TeamAt(CA, ti);
        if (T != None && T.m_bCAWaitingForZuluGoCode)
            iWas = iWas | (1 << ti);
    }
    n = CA.ZuluRelease(7);
    log("[Cmd] team zulu source=stock teams=" $ Slots(7) @ "released=" $ Slots(iWas) @ "fired=" $ n);
}

// Switch to Team: the player takes the named team (R6GameInfo.ChangeTeams with that team); both the
// team left and the team taken hold, as Next Team does.
static function SwitchTo(SmartTargetCA CA, int ti)
{
    local R6RainbowTeam Old, T;

    T = TeamAt(CA, ti);
    Old = CA.m_Player.m_TeamManager;
    if (T == None || T == Old || R6GameInfo(CA.m_Player.Level.Game) == None)
        return;
    R6GameInfo(CA.m_Player.Level.Game).ChangeTeams(CA.m_Player, , T);
    CA.HoldTeam(Old);
    CA.HoldTeam(CA.m_Player.m_TeamManager);
    log("[SmartTarget] player now" @ CA.m_Player.Pawn @ "team" @ CA.m_Player.m_TeamManager);
}

// Line 5: with operators selected, Hold_EX's group hold. Otherwise each team of the set holds, or, when
// every one of them already holds, is released: the player's team follows its lead again, an AI team
// resumes its plan. Each cancels that team's search and breach.
static function Hold(SmartTargetCA CA, SmartTargetCmdCtx X, int m, bool bLb)
{
    local int ti;
    local bool bHold;
    local R6RainbowTeam T;

    if (X.iGroup > 0)
    {
        class'SmartTargetCmds'.static.Hold(CA);
        OrderLog(-1, "Hold (selection)", "ok");
        return;
    }
    bHold = class'SmartTargetTeamRows'.static.HoldLabel(X, bLb) == "Hold";
    for (ti = 0; ti < 3; ti++)
    {
        if ((m & (1 << ti)) == 0)
            continue;
        T = TeamAt(CA, ti);
        if (T == None)
            continue;
        if (CA.m_Search != None)
            CA.m_Search.CancelTeam(T, "hold");
        CA.BreachCancel(T, "order");
        if (bHold)
        {
            if (X.TeamPlayer[ti] != 0)
                T.InstructPlayerTeamToHoldPosition(false);
            else
                T.AITeamHoldPosition();
            OrderLog(ti, "Hold", "ok");
        }
        else
        {
            if (X.TeamPlayer[ti] != 0)
            {
                T.InstructPlayerTeamToFollowLead(false);
                OrderLog(ti, "Follow", "ok");
            }
            else
            {
                T.AITeamFollowPlanning();
                OrderLog(ti, "Resume Plan", "ok");
            }
        }
    }
}

defaultproperties
{
}
