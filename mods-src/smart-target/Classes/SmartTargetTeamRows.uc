//=============================================================================
// SmartTargetTeamRows: the RB TEAM page's lines, targets, greys and chips, decided in one place. Pure functions over the team inputs of a SmartTargetCmdCtx.
//
//   Each line fires for the set: the selection while operators are selected, else the commanded team
//   on LB 9 (bLb, an explicit parameter: no mode lives on the ctx), else the ticked teams. A line
//   greys when no team of the set can take it, with the first set team's reason. Go codes Alpha,
//   Bravo and Charlie are global; Switch names its team.
//   Team slots are the game's: 0 Red, 1 Green, 2 Gold (R6GameColors.TeamHUDColor).
//=============================================================================
class SmartTargetTeamRows extends Object abstract;

const CODE_SEARCH = 7001;
const CODE_CAREFUL = 7002;
const CODE_STOP = 7003;
const CODE_REGROUP = 7004;
const CODE_HOLD = 7005;
const CODE_ROE = 7010;        // + 0 Assault, 1 Infiltrate, 2 Recon
const CODE_SPEED = 7020;      // + 0 Blitz, 1 Normal, 2 Cautious
const CODE_RADIO = 7029;      // ECT's Radio Silence, a toggle (ROE / Speed line 9)
const CODE_GO = 7030;         // + 0 Alpha, 1 Bravo, 2 Charlie, 3 Zulu
const CODE_SWITCH = 7040;     // + slot
const CODE_SEL_TICKED = 7045; // Select Ticked Teams (Switch to Team line 5)
const CODE_SNIP_HOLD = 7050;
const CODE_SNIP_FREE = 7051;
const CODE_SNIP_UP = 7052;
const CODE_SNIP_DOWN = 7053;
const CODE_SUB = 5000;        // SmartTargetCascadeRows' submenu code
const CODE_EXIT = 1;

const CHIP_OFF = 0;
const CHIP_TICKED = 1;
const CHIP_GREY = 2;
const CHIP_HIDDEN = 3;

static function bool IsTeamCode(int c)
{
    return c >= 7000 && c < 7100;
}

static function string TeamName(int ti)
{
    switch (ti)
    {
        case 1: return "Green";
        case 2: return "Gold";
    }
    return "Red";
}

static function string RoeTag(int r)
{
    switch (r)
    {
        case 1: return "INF";
        case 2: return "RCN";
    }
    return "ASLT";
}

// The set a line fires for (slot bits).
static function int Set(SmartTargetCmdCtx X, bool bLb)
{
    if (X.iGroup > 0)
        return X.iGroupMask;
    if (bLb)
        return 1 << X.iPlayerSlot;
    return X.iTicks;
}

// Global orders: the go codes Alpha, Bravo and Charlie (the set does not scope them).
static function bool IsGlobal(int c)
{
    return c >= CODE_GO && c < CODE_GO + 3;
}

static function bool IsSwitch(int c)
{
    return c >= CODE_SWITCH && c < CODE_SWITCH + 3;
}

// ECT's Radio Silence: one toggle for every team, not scoped by the set.
static function bool IsRadio(int c)
{
    return c == CODE_RADIO;
}

// Why team ti cannot take line iCode ("" when it can).
static function string Why(SmartTargetCmdCtx X, int iCode, int ti)
{
    if (IsGlobal(iCode) || IsRadio(iCode))
        return "";
    if (IsSwitch(iCode))
        ti = iCode - CODE_SWITCH;
    if (X.TeamLive[ti] == 0)
        return "Dead";
    switch (iCode)
    {
        case CODE_SEARCH:
        case CODE_CAREFUL:
            if (X.TeamPlayer[ti] != 0)
                return "You lead" @ TeamName(ti);
            if (X.TeamEscort[ti] != 0)
                return "Escorting";
            break;
        case CODE_STOP:
            if (X.TeamSearch[ti] == 0)
                return "Not searching";
            break;
        // Search keeps its teams on Assault (our Search rule): Infiltrate and Recon would be
        // undone the next tick, so the page says why instead.
        case CODE_ROE + 1:
        case CODE_ROE + 2:
            if (X.TeamSearch[ti] != 0)
                return "Searching: Assault";
            break;
        case CODE_REGROUP:
            if (X.TeamPlayer[ti] == 0)
                return "Only your team falls in";
            break;
        case CODE_SNIP_UP:
        case CODE_SNIP_DOWN:
            if (X.TeamSnipers[ti] == 0)
                return "No snipers";
            break;
    }
    if ((IsSwitch(iCode) || iCode == CODE_SEL_TICKED) && X.TeamPlayer[ti] != 0)
        return "You lead" @ TeamName(ti);
    return "";
}

// The slots line iCode fires for now (0 = greyed).
static function int Fires(SmartTargetCmdCtx X, int iCode, bool bLb)
{
    local int ti, s, n;

    if (IsGlobal(iCode))
        return 7;
    if (IsRadio(iCode))
    {
        if (X.iRadio == 0)
            return 0;
        return 7;
    }
    if (IsSwitch(iCode))
    {
        if (Why(X, iCode, 0) == "")
            return 1 << (iCode - CODE_SWITCH);
        return 0;
    }
    // Select Ticked Teams goes over the ticks; while operators are selected it greys (the SEL chip wins).
    if (iCode == CODE_SEL_TICKED)
    {
        if (X.iGroup > 0)
            return 0;
        s = X.iTicks;
    }
    else
        s = Set(X, bLb);
    for (ti = 0; ti < 3; ti++)
        if ((s & (1 << ti)) != 0 && Why(X, iCode, ti) == "")
            n = n | (1 << ti);
    return n;
}

// The reason a line with Fires == 0 is greyed.
static function string GreyWhy(SmartTargetCmdCtx X, int iCode, bool bLb)
{
    local int ti, s;

    if (IsSwitch(iCode))
        return Why(X, iCode, 0);
    if (IsRadio(iCode))
        return "ECT not loaded";
    if (iCode == CODE_SEL_TICKED)
    {
        if (X.iGroup > 0)
            return "Selection active";
        s = X.iTicks;
    }
    else
        s = Set(X, bLb);
    if (s == 0)
        return "No team ticked";
    for (ti = 0; ti < 3; ti++)
        if ((s & (1 << ti)) != 0 && Why(X, iCode, ti) != "")
            return Why(X, iCode, ti);
    return "No team to order";
}

static function string TargetText(SmartTargetCmdCtx X, int iMask)
{
    local int ti;
    local string s;

    if (X.iGroup > 0)
        return "-> SEL" @ X.iGroup;
    if (iMask == 7)
        return "-> ALL";
    for (ti = 0; ti < 3; ti++)
        if ((iMask & (1 << ti)) != 0)
        {
            if (s != "")
                s = s @ "+ ";
            s = s $ Caps(TeamName(ti));
        }
    return "->" @ s;
}

// Line 5: "Hold" while any set team is not holding; else the release: "Resume Plan" (AI teams only),
// "Follow" (the player's team only), "Resume" (both).
static function string HoldLabel(SmartTargetCmdCtx X, bool bLb)
{
    local int ti, s, n;
    local bool bAi, bPlayer;

    s = Set(X, bLb);
    for (ti = 0; ti < 3; ti++)
    {
        if ((s & (1 << ti)) == 0 || X.TeamLive[ti] == 0)
            continue;
        n++;
        if (X.TeamHold[ti] == 0)
            return "Hold";
        if (X.TeamPlayer[ti] != 0)
            bPlayer = true;
        else
            bAi = true;
    }
    if (n == 0 || X.iGroup > 0)
        return "Hold";
    if (bAi && bPlayer)
        return "Resume";
    if (bPlayer)
        return "Follow";
    return "Resume Plan";
}

// Does a fire line of this code show its target? (lines 1-5, the ROE / speed and sniper leaves)
static function bool ShowsTarget(int c)
{
    return (c >= CODE_SEARCH && c <= CODE_HOLD) || (c >= CODE_ROE && c < CODE_ROE + 3) || (c >= CODE_SPEED && c < CODE_SPEED + 3)
        || (c >= CODE_SNIP_HOLD && c <= CODE_SNIP_DOWN);
}

// Greys and targets the team lines of a page (also the LB 7 Search lines, over the TEAM ticks).
static function Decorate(SmartTargetCmdCtx X, SmartTargetCmdPage P, bool bLb)
{
    local int i, c, m, ti;

    for (i = 0; i < P.Num.Length; i++)
    {
        c = P.Code[i];
        if (!IsTeamCode(c))
            continue;
        m = Fires(X, c, bLb);
        if (m == 0)
        {
            P.Grey[i] = GreyWhy(X, c, bLb);
            P.Target[i] = "";
        }
        else
        {
            P.Grey[i] = "";
            if (ShowsTarget(c))
                P.Target[i] = TargetText(X, m);
        }
        P.Tags[i] = 0;
        for (ti = 0; ti < 3; ti++)
        {
            if (c >= CODE_ROE && c < CODE_ROE + 3 && X.TeamRoe[ti] == c - CODE_ROE)
                P.Tags[i] = P.Tags[i] | (1 << ti);
            if (c >= CODE_SPEED && c < CODE_SPEED + 3 && X.TeamSpeed[ti] == c - CODE_SPEED)
                P.Tags[i] = P.Tags[i] | (1 << ti);
        }
        // Radio Silence on: every team is silent, so it shows the three tags (as an ROE line shows its teams).
        if (IsRadio(c) && X.iRadio == 2)
            P.Tags[i] = 7;
    }
}

// Fills P with the TEAM page column at sPath ("" the root, "6" ROE / Speed, ...).
static function Build(SmartTargetCmdCtx X, string sPath, bool bLb, SmartTargetCmdPage P)
{
    P.Clear();
    switch (sPath)
    {
        case "":
            P.Title = "Team";
            if (!bLb)
                P.Add(0, "Exit Menu", CODE_EXIT, false);
            P.Add(1, "Search", CODE_SEARCH, false);
            P.Add(2, "Search Carefully", CODE_CAREFUL, false);
            P.Add(3, "Stop Search", CODE_STOP, false);
            P.Add(4, "Regroup / Fall In", CODE_REGROUP, false);
            P.Add(5, HoldLabel(X, bLb), CODE_HOLD, false);
            P.Add(6, "ROE / Speed", CODE_SUB, true);
            P.Add(7, "Go Code", CODE_SUB, true);
            P.Add(8, "Switch to Team", CODE_SUB, true);
            P.Add(9, "Snipers", CODE_SUB, true);
            break;
        case "6":
            P.Title = "ROE / Speed";
            P.Add(1, "Assault", CODE_ROE, false);
            P.Add(2, "Infiltrate", CODE_ROE + 1, false);
            P.Add(3, "Recon", CODE_ROE + 2, false);
            P.Add(5, "Blitz", CODE_SPEED, false);
            P.Add(6, "Normal", CODE_SPEED + 1, false);
            P.Add(7, "Cautious", CODE_SPEED + 2, false);
            // ECT's Radio Silence: the TEAM page only; on LB 9 > 6 a ninth label widened the
            // pinned third column at 640x480 until column 2's breach labels overlapped it (fix pass 2 fit check).
            if (!bLb)
                P.Add(9, "Radio Silence", CODE_RADIO, false);
            break;
        case "7":
            P.Title = "Go Code";
            P.Add(1, "Alpha", CODE_GO, false);
            P.Add(2, "Bravo", CODE_GO + 1, false);
            P.Add(3, "Charlie", CODE_GO + 2, false);
            P.Add(4, "Zulu", CODE_GO + 3, false);
            break;
        case "8":
            P.Title = "Switch to Team";
            P.Add(1, "Red", CODE_SWITCH, false);
            P.Add(2, "Green", CODE_SWITCH + 1, false);
            P.Add(3, "Gold", CODE_SWITCH + 2, false);
            // Every ticked AI team into the selection; the TEAM page's ticks, so not on LB 9.
            if (!bLb)
                P.Add(5, "Select Ticked Teams", CODE_SEL_TICKED, false);
            break;
        case "9":
            P.Title = "Snipers";
            P.Add(1, "Hold Fire", CODE_SNIP_HOLD, false);
            P.Add(2, "Free Fire", CODE_SNIP_FREE, false);
            P.Add(3, "Set Up", CODE_SNIP_UP, false);
            P.Add(4, "Stand Down", CODE_SNIP_DOWN, false);
            break;
    }
    Decorate(X, P, bLb);
}

// The label of line iCode on the TEAM page ("" when no line has it), for logs and captions.
static function string LabelOf(SmartTargetCmdCtx X, int iCode, bool bLb)
{
    local SmartTargetCmdPage P;
    local int k, i;
    local string sPath;

    P = new(None) class'SmartTargetCmdPage';
    for (k = 0; k < 5; k++)
    {
        switch (k)
        {
            case 0: sPath = ""; break;
            case 1: sPath = "6"; break;
            case 2: sPath = "7"; break;
            case 3: sPath = "8"; break;
            case 4: sPath = "9"; break;
        }
        Build(X, sPath, bLb, P);
        for (i = 0; i < P.Num.Length; i++)
            if (P.Code[i] == iCode)
                return P.Label[i];
    }
    return "";
}

// The chip bar: chips 0-2 the teams, 3 ALL, 4 SEL (only while operators are selected). A team chip
// greys with the focused line's reason for that team (its tick stays remembered, just not drawn).
static function Chips(SmartTargetCmdCtx X, int iFocusCode)
{
    local int ti;
    local string w;

    for (ti = 0; ti < 3; ti++)
    {
        if (X.TeamSearch[ti] != 0)
            X.ChipText[ti] = Caps(TeamName(ti)) @ "SRCH";
        else
            X.ChipText[ti] = Caps(TeamName(ti)) @ RoeTag(X.TeamRoe[ti]);
        if (X.iGroup > 0)
            w = "Selection active";
        else if (IsTeamCode(iFocusCode) && !IsGlobal(iFocusCode) && !IsSwitch(iFocusCode))
            w = Why(X, iFocusCode, ti);
        else if (X.TeamLive[ti] == 0)
            w = "Dead";
        else
            w = "";
        X.ChipWhy[ti] = w;
        if (w != "")
            X.ChipState[ti] = CHIP_GREY;
        else if ((X.iTicks & (1 << ti)) != 0)
            X.ChipState[ti] = CHIP_TICKED;
        else
            X.ChipState[ti] = CHIP_OFF;
    }
    X.ChipText[3] = "ALL";
    X.ChipWhy[3] = "";
    if (X.iGroup > 0)
    {
        X.ChipState[3] = CHIP_GREY;
        X.ChipWhy[3] = "Selection active";
    }
    else if (X.iTicks == 7)
        X.ChipState[3] = CHIP_TICKED;
    else
        X.ChipState[3] = CHIP_OFF;
    X.ChipText[4] = "SEL" @ X.iGroup;
    X.ChipWhy[4] = "";
    if (X.iGroup > 0)
        X.ChipState[4] = CHIP_TICKED;
    else
        X.ChipState[4] = CHIP_HIDDEN;
}

// The ticks after toggling chip iChip: a team flips; ALL ticks all unless all are, then none; SEL
// leaves the ticks (the caller clears the selection).
static function int Toggle(int iTicks, int iChip)
{
    if (iChip >= 0 && iChip < 3)
        return iTicks ^ (1 << iChip);
    if (iChip == 3)
    {
        if (iTicks == 7)
            return 0;
        return 7;
    }
    return iTicks;
}

//-----------------------------------------------------------------------------
// The self-test (crates/rs3-launch/tests/game_smart_cascade.rs). No world state.
//-----------------------------------------------------------------------------

// Banking House's start: the player leads Red (slot 0), every team alive and ticked, ROE A / I / R,
// speed Normal, nobody holding or searching, one sniper each.
static function SampleTeams(SmartTargetCmdCtx X)
{
    local int ti;

    for (ti = 0; ti < 3; ti++)
    {
        X.TeamLive[ti] = 2;
        X.TeamPlayer[ti] = 0;
        X.TeamEscort[ti] = 0;
        X.TeamSearch[ti] = 0;
        X.TeamHold[ti] = 0;
        X.TeamRoe[ti] = ti;
        X.TeamSpeed[ti] = 1;
        X.TeamSnipHold[ti] = 0;
        X.TeamSnipers[ti] = 1;
    }
    X.TeamPlayer[X.iPlayerSlot] = 1;
    X.iTicks = 7;
    X.iGroup = 0;
    X.iGroupMask = 0;
    X.iRadio = 0;
}

static function SmartTargetCmdCtx Bank(optional int iPlayer)
{
    local SmartTargetCmdCtx X;

    X = new(None) class'SmartTargetCmdCtx';
    X.sTeam = Caps(TeamName(iPlayer));
    X.iPlayerSlot = iPlayer;
    SampleTeams(X);
    return X;
}

static function string Row(SmartTargetCmdCtx X, string sPath, bool bLb)
{
    local SmartTargetCmdPage P;

    P = new(None) class'SmartTargetCmdPage';
    Build(X, sPath, bLb, P);
    return class'SmartTargetCascadeRows'.static.PageRow(P);
}

static function string ChipRow(SmartTargetCmdCtx X, int iFocusCode)
{
    local int i;
    local string s, st;

    Chips(X, iFocusCode);
    for (i = 0; i < 5; i++)
    {
        if (X.ChipState[i] == CHIP_HIDDEN)
            continue;
        switch (X.ChipState[i])
        {
            case CHIP_TICKED: st = "ticked"; break;
            case CHIP_GREY: st = "greyed:" $ X.ChipWhy[i]; break;
            default: st = "off";
        }
        if (s != "")
            s = s $ " ";
        s = s $ X.ChipText[i] $ "=" $ st;
    }
    return s;
}

static function string TagRow(SmartTargetCmdCtx X, string sPath)
{
    local SmartTargetCmdPage P;
    local int i, ti;
    local string s, t;

    P = new(None) class'SmartTargetCmdPage';
    Build(X, sPath, false, P);
    for (i = 0; i < P.Num.Length; i++)
    {
        if (P.Tags[i] == 0)
            continue;
        t = "";
        for (ti = 0; ti < 3; ti++)
            if ((P.Tags[i] & (1 << ti)) != 0)
            {
                if (t != "")
                    t = t $ ",";
                t = t $ Caps(TeamName(ti));
            }
        if (s != "")
            s = s $ " ";
        s = s $ P.Num[i] $ "=" $ t;
    }
    return s;
}

// The whole TEAM page, "path=Label" "|"-separated, submenus followed.
static function string Tree(SmartTargetCmdCtx X, string sPath)
{
    local SmartTargetCmdPage P;
    local int i;
    local string S, sAt;

    P = new(None) class'SmartTargetCmdPage';
    Build(X, sPath, false, P);
    for (i = 0; i < P.Num.Length; i++)
    {
        if (P.Code[i] == CODE_EXIT)
            continue;
        sAt = class'SmartTargetCascadeRows'.static.PathJoin(sPath, P.Num[i]);
        if (S != "")
            S = S $ "|";
        S = S $ sAt $ "=" $ P.Label[i];
        if (P.IsSub[i] == 1)
            S = S $ "|" $ Tree(X, sAt);
    }
    return S;
}

static function LogRow(string sKey, string sVal)
{
    log("[SmartTarget] team-test" @ sKey $ ":" @ sVal);
}

static function SelfTest()
{
    local SmartTargetCmdCtx X;
    local SmartTargetCmdPage P;
    local string sLb;

    X = Bank();
    LogRow("bank root", Row(X, "", false));
    LogRow("bank chips 7001", ChipRow(X, CODE_SEARCH));
    LogRow("bank 6", Row(X, "6", false));
    LogRow("bank tags 6", TagRow(X, "6"));
    P = new(None) class'SmartTargetCmdPage';
    Build(X, "6", false, P);
    LogRow("lastnum bank 6", string(P.LastNum));
    LogRow("bank 7", Row(X, "7", false));
    LogRow("bank 8", Row(X, "8", false));
    LogRow("bank 9", Row(X, "9", false));
    LogRow("tree", Tree(X, ""));
    LogRow("toggle", "7,0=" $ Toggle(7, 0) @ "6,3=" $ Toggle(6, 3) @ "7,3=" $ Toggle(7, 3) @ "5,1=" $ Toggle(5, 1) @ "0,4=" $ Toggle(0, 4));

    X = Bank();
    X.iTicks = 1;
    LogRow("only-player root", Row(X, "", false));
    LogRow("only-player 8", Row(X, "8", false));

    X = Bank();
    X.TeamLive[2] = 0;
    X.iTicks = 4;
    LogRow("gold-dead-only 8", Row(X, "8", false));

    X = Bank();
    X.iRadio = 1;
    LogRow("ect-radio-off 6", Row(X, "6", false));
    X.iRadio = 2;
    LogRow("ect-radio-on tags 6", TagRow(X, "6"));

    X = Bank();
    X.TeamLive[2] = 0;
    LogRow("gold-dead root", Row(X, "", false));
    LogRow("gold-dead chips 7005", ChipRow(X, CODE_HOLD));

    X = Bank(1);
    LogRow("switched root", Row(X, "", false));

    X = Bank();
    X.iGroup = 3;
    X.iGroupMask = 2;
    LogRow("sel root", Row(X, "", false));
    LogRow("sel chips 7001", ChipRow(X, CODE_SEARCH));
    LogRow("sel 8", Row(X, "8", false));

    X = Bank();
    X.iTicks = 0;
    LogRow("none-ticked root", Row(X, "", false));
    LogRow("none-ticked 8", Row(X, "8", false));

    X = Bank();
    X.iTicks = 6;
    X.TeamHold[1] = 1;
    X.TeamHold[2] = 1;
    LogRow("all-holding-ai root", Row(X, "", false));

    X = Bank();
    X.TeamHold[0] = 1;
    X.TeamHold[1] = 1;
    X.TeamHold[2] = 1;
    LogRow("mixed-holding root", Row(X, "", false));

    // Green and Gold searching (Search forces Assault, our Search rule Q3): the ROE page shows it
    // instead of taking an Infiltrate or Recon order that Search undoes.
    X = Bank();
    X.TeamSearch[1] = 1;
    X.TeamSearch[2] = 1;
    X.TeamRoe[1] = 0;
    X.TeamRoe[2] = 0;
    LogRow("searching 6", Row(X, "6", false));
    LogRow("searching chips 7011", ChipRow(X, CODE_ROE + 1));
    X.iTicks = 6;
    LogRow("searching-only 6", Row(X, "6", false));

    // The LB 9 TEAM column orders the commanded team; the same ctx built for RB afterwards is the
    // ticks' page again (no mode left on the ctx).
    X = Bank();
    sLb = Row(X, "", true);
    LogRow("lb-team root", sLb);
    LogRow("lb-team 8", Row(X, "8", true));
    LogRow("lb-then-rb root", Row(X, "", false));
}

defaultproperties
{
}
