//=============================================================================
// SmartTargetCascadeRows: what the LB command cascade shows, decided in one place
// Pure functions over a
// SmartTargetCmdCtx into SmartTargetCmdPage columns.
//
//   A path names the open submenus: "" the root, "5" HOT, "5.1" HOT's grenade column.
//   Root rule: 0 Exit Menu, direct orders first, then submenus; 7 Search, 8 Deploy (reserved), 9 Team.
//   A missing digit keeps its gap; nothing is renumbered. Unavailable lines stay, greyed with their
//   reason; a greyed line never fires.
//   Door orders keep the 8-way wheel's sectors in their codes (SmartTargetCA.DoorOrder); the query's
//   slots fire through SmartTargetCA.TeamPick; breach methods through SmartTargetCA.BreachOrder.
//=============================================================================
class SmartTargetCascadeRows extends Object abstract;

// The contexts (the same values as SmartTargetCmdCtx's).
const CTX_NONE = 0;
const CTX_CLOSED_DOOR = 1;
const CTX_OPEN_DOOR = 2;
const CTX_WINDOW = 3;
const CTX_LADDER = 4;
const CTX_HOSTAGE = 5;
const CTX_TERRORIST = 6;
const CTX_SURRENDERED = 7;
const CTX_BOMB = 8;
const CTX_DEVICE = 9;
const CTX_FLOOR = 10;
const CTX_MEMBER = 11;
const CTX_DYNOPS = 12;
const CTX_CIVILIAN = 13;

// Line codes.
const CODE_NONE = 0;          // a reserved line ("Not yet available")
const CODE_EXIT = 1;
const CODE_DOOR = 1000;       // + sector * 10 + grenade 1..4 (Frag, Gas, Flash, Smoke)
const CODE_SLOT = 2000;       // + query slot * 10 + sub-slot + 1 (0 for the slot itself)
const CODE_CHECK = 4001;      // Stack & Check
const CODE_TRAP_CHECK = 4002;
const CODE_TRAP_DEFUSE = 4003;
const CODE_COMPLY = 4004;     // Dynamic Ops Compliance
const CODE_TAG = 4005;        // Tag for Snipers
const CODE_SELECT = 4006;     // select / deselect the aimed operative
const CODE_SELECT_TEAM = 4007;
const CODE_SUB = 5000;        // opens a submenu
const CODE_BREACH = 6000;     // + SmartTargetBreach method
const CODE_SEARCH = 7001;     // the TEAM page's codes (SmartTargetTeamRows)
const CODE_CAREFUL = 7002;

const NYA = "Not yet available";
const NOTHING = "Nothing to order here";
const WONT_FOLLOW = "Civilian: won't follow";
const M_PEEK_CLEAR_OPEN = 10; // the open-door Peek & Clear (SmartTargetBreach)

static function int CodeSub()  { return CODE_SUB; }
static function int CodeExit() { return CODE_EXIT; }
static function string WontFollow() { return WONT_FOLLOW; }

// ------------------------------------------------------------------ paths
static function int PathLen(string sPath)
{
    if (sPath == "")
        return 0;
    return (Len(sPath) + 1) / 2;
}

static function int PathDigit(string sPath, int k)
{
    return int(Mid(sPath, 2 * k, 1));
}

static function string PathHead(string sPath, int n)
{
    if (n <= 0)
        return "";
    return Left(sPath, 2 * n - 1);
}

static function string PathJoin(string sPath, int n)
{
    if (sPath == "")
        return string(n);
    return sPath $ "." $ n;
}

// The header's separator, a middle dot.
static function string Dot()
{
    return " " $ Chr(183) $ " ";
}

// ------------------------------------------------------------------ words
static function string CtxName(SmartTargetCmdCtx X)
{
    switch (X.iCtx)
    {
        case CTX_CLOSED_DOOR: return "closed-door";
        case CTX_OPEN_DOOR: return "open-door";
        case CTX_WINDOW: return "window";
        case CTX_LADDER: return "ladder";
        case CTX_HOSTAGE: return "hostage";
        case CTX_TERRORIST: return "terrorist";
        case CTX_SURRENDERED: return "surrendered";
        case CTX_BOMB: return "bomb";
        case CTX_DEVICE: return "device";
        case CTX_FLOOR: return "floor";
        case CTX_MEMBER: return "member";
        case CTX_DYNOPS: return "dynops";
        case CTX_CIVILIAN: return "civilian";
    }
    return "none";
}

static function string Context(SmartTargetCmdCtx X)
{
    switch (X.iCtx)
    {
        case CTX_CLOSED_DOOR: return "CLOSED DOOR";
        case CTX_OPEN_DOOR: return "OPEN DOOR";
        case CTX_WINDOW: return "WINDOW";
        case CTX_LADDER: return "LADDER";
        case CTX_HOSTAGE: return "HOSTAGE";
        case CTX_TERRORIST: return "TERRORIST";
        case CTX_SURRENDERED: return "SURRENDERED";
        case CTX_BOMB: return "BOMB";
        case CTX_DEVICE: return "DEVICE";
        case CTX_FLOOR: return "MOVE POINT";
        case CTX_MEMBER: return "OPERATIVE";
        case CTX_DYNOPS: return "OBJECTIVE";
        case CTX_CIVILIAN: return "CIVILIAN";
    }
    return "ORDERS";
}

static function string Header(SmartTargetCmdCtx X)
{
    local string s;

    s = X.sTeam $ Dot() $ Context(X);
    if (X.iCtx == CTX_CLOSED_DOOR && X.bLocked)
        s = s $ Dot() $ "LOCKED";
    return s;
}

// The 480 header with the root shrunk to its rail: the context and the open submenus' titles.
static function string HeaderPath(SmartTargetCmdCtx X, string sPath, SmartTargetCmdPage P)
{
    local string s;
    local int k;

    s = Context(X);
    for (k = 1; k <= PathLen(sPath); k++)
    {
        Build(X, PathHead(sPath, k), false, P);
        if (P.Title != "")
            s = s $ Dot() $ Caps(P.Title);
    }
    return s;
}

// The default box's order: what a tap of LB / F5 does here.
static function string DefaultLabel(SmartTargetCmdCtx X)
{
    local int i;

    switch (X.iCtx)
    {
        case CTX_CLOSED_DOOR:
        case CTX_OPEN_DOOR:
            return "Stack & Check";
        case CTX_FLOOR:
            return "Team Move To";
        case CTX_TERRORIST:
            return "Tag for Snipers";
        case CTX_MEMBER:
            if (X.bSelected)
                return "Deselect";
            return "Select";
        case CTX_NONE:
            return "Fall In";
    }
    i = FirstSlot(X);
    if (i >= 0)
        return X.SlotLabel[i];
    return "Fall In";
}

// The short forms of small mode (numbers file). "Breach" is never dropped.
static function string Short(string sLabel)
{
    switch (sLabel)
    {
        case "Open, Grenade & Clear": return "Grenade & Clear";
        case "Breach Charge, Flash & Clear": return "Breach Charge + Flash";
        case "Breach Charge, Gas & Clear": return "Breach Charge + Gas";
    }
    return sLabel;
}

// A gate's reason in the default box's words.
static function string GreyWhy(string sGate)
{
    switch (sGate)
    {
        case "": return "";
        case "no breach charge": return "No breach charge carried";
        case "no shotgun": return "No shotgun carried";
        case "no flash": return "No flash grenade carried";
        case "no gas": return "No gas grenade carried";
        case "no grenade": return "You carry no grenade";
        case "door open": return "Door is open";
        case "door closed": return "Door is closed";
        case "no team": return "No team to order";
    }
    return Caps(Left(sGate, 1)) $ Mid(sGate, 1);
}

static function string GrenadeWord(int t)
{
    switch (t)
    {
        case 1: return "Frag";
        case 2: return "Gas";
        case 3: return "Flash";
        case 4: return "Smoke";
    }
    return "";
}

// The stock grenade name (R6Menu RDVOrder), t = 1 Frag .. 4 Smoke.
static function string GrenadeStock(int t)
{
    switch (t)
    {
        case 1: return class'SmartTargetCmdEntries'.static.Order("Order_FragGrenade");
        case 2: return class'SmartTargetCmdEntries'.static.Order("Order_GasGrenade");
        case 3: return class'SmartTargetCmdEntries'.static.Order("Order_FlashGrenade");
        case 4: return class'SmartTargetCmdEntries'.static.Order("Order_SmokeGrenade");
    }
    return "";
}

static function string NoGrenade(int t)
{
    switch (t)
    {
        case 1: return "No frag carried";
        case 2: return "No gas carried";
        case 3: return "No flash carried";
        case 4: return "No smoke carried";
    }
    return "No grenade carried";
}

// The breach orders allowed with these gear bits at this door, as bits by method.
static function int BreachBits(int iGear, bool bOpen)
{
    local int m, n;

    for (m = 0; m < class'SmartTargetBreach'.static.MethodCount(); m++)
        if (class'SmartTargetBreach'.static.GateBits(m, iGear, bOpen, false) == "")
            n = n | (1 << m);
    return n;
}

// The reason a breach method is greyed here ("" when allowed).
static function string BreachWhy(SmartTargetCmdCtx X, int m)
{
    local string s;

    if ((X.iBreach & (1 << m)) != 0)
        return "";
    s = GreyWhy(class'SmartTargetBreach'.static.GateBits(m, X.iGear, X.iCtx == CTX_OPEN_DOOR, false));
    if (s == "")
        s = "Not available now";
    return s;
}

static function string MethodLabel(int m)
{
    return class'SmartTargetBreach'.static.MethodLabel(m);
}

// ------------------------------------------------------------------ query slots
static function int FirstSlot(SmartTargetCmdCtx X)
{
    local int i;

    for (i = 0; i < 4; i++)
        if (X.SlotId[i] != 0)
            return i;
    return -1;
}

static function int SlotWithId(SmartTargetCmdCtx X, int Id)
{
    local int i;

    for (i = 0; i < 4; i++)
        if (X.SlotId[i] == Id)
            return i;
    return -1;
}

static function string SlotWhy(SmartTargetCmdCtx X, int i)
{
    if (i < 0)
        return NOTHING;
    if (X.SlotOn[i] != 1)
        return "Not available now";
    return "";
}

static function AddSlot(SmartTargetCmdCtx X, SmartTargetCmdPage P, int n, int i, string sFallback)
{
    local string L;

    L = sFallback;
    if (i >= 0 && X.SlotLabel[i] != "")
        L = X.SlotLabel[i];
    if (i < 0)
        P.Add(n, L, CODE_NONE, false, NOTHING);
    else
        P.Add(n, L, CODE_SLOT + i * 10, false, SlotWhy(X, i));
}

// ------------------------------------------------------------------ the pages
static function AddLabel(SmartTargetCmdPage P, int n, string L, int c, bool bSub, bool bSmall, optional string sGrey, optional string sSpoken)
{
    if (sSpoken == "")
        sSpoken = L;
    if (bSmall)
        L = Short(L);
    P.Add(n, L, c, bSub, sGrey, sSpoken);
}

static function AddBreach(SmartTargetCmdCtx X, SmartTargetCmdPage P, int n, int m, bool bSmall)
{
    AddLabel(P, n, MethodLabel(m), CODE_BREACH + m, false, bSmall, BreachWhy(X, m));
}

// The grenade leaves of a door grenade order (stock sector iSector); 5 Incendiary only where asked.
static function AddDoorGrenades(SmartTargetCmdCtx X, SmartTargetCmdPage P, int iSector, string sParent, int iIncendiary)
{
    local int t;
    local string sWhy;

    for (t = 1; t <= 4; t++)
    {
        sWhy = "";
        if ((X.iGear & (1 << (t - 1))) == 0)
            sWhy = NoGrenade(t);
        P.Add(t, GrenadeWord(t), CODE_DOOR + iSector * 10 + t, false, sWhy, sParent $ ":" @ GrenadeStock(t));
    }
    if (iIncendiary == 1)
        P.Add(5, "Incendiary", CODE_NONE, false, "No incendiary carried");
    else if (iIncendiary == 2)
        P.Add(5, "Incendiary", CODE_NONE, false, NYA);
}

static function string DoorLabel(int iSector, bool bOpen)
{
    return class'SmartTargetCmdEntries'.static.DoorSector(iSector, bOpen, 15);
}

static function BuildRoot(SmartTargetCmdCtx X, SmartTargetCmdPage P, bool bSmall)
{
    local int i;
    local bool bOpen;

    P.Add(0, "Exit Menu", CODE_EXIT, false);
    bOpen = X.iCtx == CTX_OPEN_DOOR;
    switch (X.iCtx)
    {
        case CTX_CLOSED_DOOR:
            P.Add(1, "Stack Up", CODE_DOOR + 10, false);
            P.Add(2, DoorLabel(0, false), CODE_DOOR, false);
            P.Add(3, "Investigate", CODE_SUB, true);
            P.Add(4, "Covert", CODE_SUB, true);
            P.Add(5, "Hot", CODE_SUB, true);
            P.Add(6, "Grenade", CODE_SUB, true);
            P.Add(7, "Search", CODE_SUB, true);
            P.Add(8, "Deploy", CODE_SUB, true, NYA);
            break;
        case CTX_OPEN_DOOR:
            P.Add(1, DoorLabel(0, true), CODE_DOOR, false);
            P.Add(2, "Stack Up", CODE_DOOR + 10, false);
            P.Add(4, "Covert", CODE_SUB, true);
            P.Add(5, "Hot", CODE_SUB, true);
            P.Add(6, "Grenade", CODE_SUB, true);
            P.Add(7, "Search", CODE_SUB, true);
            break;
        case CTX_WINDOW:
        case CTX_LADDER:
        case CTX_HOSTAGE:
        case CTX_SURRENDERED:
        case CTX_BOMB:
        case CTX_DEVICE:
        case CTX_DYNOPS:
            AddSlot(X, P, 1, FirstSlot(X), "Order");
            break;
        case CTX_TERRORIST:
            P.Add(1, "Tag for Snipers", CODE_TAG, false);
            if (X.bDynOps)
                P.Add(2, "Comply", CODE_COMPLY, false, X.sComplyWhy);
            break;
        case CTX_CIVILIAN:
            if (X.bWontFollow)
            {
                // The hostage's line keeps its place, greyed: the game takes the order and drops it.
                i = Max(FirstSlot(X), 0);
                if (X.SlotLabel[i] != "")
                    P.Add(1, X.SlotLabel[i], CODE_SLOT + i * 10, false, WONT_FOLLOW);
                else
                    P.Add(1, "Come With Me", CODE_NONE, false, WONT_FOLLOW);
            }
            else if (X.bDynOps)
            {
                AddSlot(X, P, 1, FirstSlot(X), "Restrain");
                P.Add(2, "Comply", CODE_COMPLY, false, X.sComplyWhy);
            }
            break;
        case CTX_FLOOR:
            AddSlot(X, P, 1, SlotWithId(X, 2), "Team Move To");
            AddSlot(X, P, 2, SlotWithId(X, class'SmartTargetAdv'.static.CoverId()), "Cover Here");
            i = SlotWithId(X, 3);
            if (i >= 0 && FloorGrenades(X, i) > 0)
                P.Add(4, "Move & Grenade", CODE_SUB, true, SlotWhy(X, i));
            else
                P.Add(4, "Move & Grenade", CODE_SUB, true, "No grenade carried");
            P.Add(7, "Search", CODE_SUB, true);
            break;
        case CTX_MEMBER:
            if (X.bSelected)
                P.Add(1, "Deselect", CODE_SELECT, false);
            else
                P.Add(1, "Select", CODE_SELECT, false);
            if (X.iMemberSlot == X.iPlayerSlot)
                P.Add(2, "Select His Team", CODE_SELECT_TEAM, false, "You lead his team");
            else
                P.Add(2, "Select His Team", CODE_SELECT_TEAM, false);
            break;
        default:
            P.Add(7, "Search", CODE_SUB, true);
    }
    P.Add(9, "Team", CODE_SUB, true);
}

static function int FloorGrenades(SmartTargetCmdCtx X, int i)
{
    local int k, n;

    for (k = 0; k < 4; k++)
        if (X.SubId[i * 4 + k] >= 4 && X.SubId[i * 4 + k] <= 7)
            n++;
    return n;
}

static function BuildFloorGrenades(SmartTargetCmdCtx X, SmartTargetCmdPage P)
{
    local int i, k, t, Id;
    local int bHave[5];

    i = SlotWithId(X, 3);
    if (i < 0)
        return;
    for (k = 0; k < 4; k++)
    {
        Id = X.SubId[i * 4 + k];
        if (Id < 4 || Id > 7)
            continue;
        t = Id - 3;
        bHave[t] = 1;
        P.Add(t, GrenadeWord(t), CODE_SLOT + i * 10 + k + 1, false, "", X.SlotLabel[i] $ ":" @ X.SubLabel[i * 4 + k]);
    }
    // The types the team does not carry keep their number, greyed.
    for (t = 1; t <= 4; t++)
        if (bHave[t] == 0)
            P.Add(t, GrenadeWord(t), CODE_NONE, false, NoGrenade(t));
    SortPage(P);
}

// Lines in digit order (insertion sort; pages are at most 10 lines).
static function SortPage(SmartTargetCmdPage P)
{
    local int i, j, n, c, s;
    local string L, sp, g, tg;

    for (i = 1; i < P.Num.Length; i++)
    {
        for (j = i; j > 0 && P.Num[j - 1] > P.Num[j]; j--)
        {
            n = P.Num[j]; P.Num[j] = P.Num[j - 1]; P.Num[j - 1] = n;
            L = P.Label[j]; P.Label[j] = P.Label[j - 1]; P.Label[j - 1] = L;
            sp = P.Spoken[j]; P.Spoken[j] = P.Spoken[j - 1]; P.Spoken[j - 1] = sp;
            c = P.Code[j]; P.Code[j] = P.Code[j - 1]; P.Code[j - 1] = c;
            s = P.IsSub[j]; P.IsSub[j] = P.IsSub[j - 1]; P.IsSub[j - 1] = s;
            g = P.Grey[j]; P.Grey[j] = P.Grey[j - 1]; P.Grey[j - 1] = g;
            tg = P.Target[j]; P.Target[j] = P.Target[j - 1]; P.Target[j - 1] = tg;
            s = P.Tags[j]; P.Tags[j] = P.Tags[j - 1]; P.Tags[j - 1] = s;
        }
    }
}

// 7 SEARCH: the TEAM page's Search lines over its ticks, greyed and targeted the same way.
static function BuildSearch(SmartTargetCmdCtx X, SmartTargetCmdPage P)
{
    P.Title = "Search";
    P.Add(1, "Search", CODE_SEARCH, false);
    P.Add(2, "Search Carefully", CODE_CAREFUL, false);
    class'SmartTargetTeamRows'.static.Decorate(X, P, false);
}

// Fills P with the column at sPath ("" = the root). A path that does not exist gives an empty page.
static function Build(SmartTargetCmdCtx X, string sPath, bool bSmall, SmartTargetCmdPage P)
{
    local bool bClosed, bOpen, bDoor;

    P.Clear();
    if (sPath == "")
    {
        BuildRoot(X, P, bSmall);
        P.Title = Context(X);
        return;
    }
    if (PathDigit(sPath, 0) == 9)
    {
        // The TEAM page's lines for the commanded team (keep both).
        class'SmartTargetTeamRows'.static.Build(X, Mid(sPath, 2), true, P);
        if (sPath == "9")
            P.Title = "Team";
        return;
    }
    bClosed = X.iCtx == CTX_CLOSED_DOOR;
    bOpen = X.iCtx == CTX_OPEN_DOOR;
    bDoor = bClosed || bOpen;
    if (sPath == "7" && (bDoor || X.iCtx == CTX_FLOOR || X.iCtx == CTX_NONE))
    {
        BuildSearch(X, P);
        return;
    }
    if (X.iCtx == CTX_FLOOR && sPath == "4")
    {
        P.Title = "Move & Grenade";
        BuildFloorGrenades(X, P);
        return;
    }
    if (bClosed)
    {
        switch (sPath)
        {
            case "3":
                P.Title = "Investigate";
                P.Add(1, "Stack & Check", CODE_CHECK, false);
                AddBreach(X, P, 2, 8, bSmall);    // Peek
                if (X.bTrap)
                    P.Add(3, "Defuse Trap", CODE_TRAP_DEFUSE, false);
                else
                    P.Add(3, "Check for Traps", CODE_TRAP_CHECK, false);
                P.Add(4, "Snake Cam", CODE_NONE, false, NYA);
                P.Add(5, "Pick Lock", CODE_NONE, false, NYA);
                return;
            case "4":
                P.Title = "Covert";
                P.Add(1, DoorLabel(2, false), CODE_DOOR + 20, false);
                AddBreach(X, P, 2, 6, bSmall);    // Peek & Clear
                AddBreach(X, P, 3, 7, bSmall);    // Ease Open
                return;
            case "5":
                P.Title = "Hot";
                AddLabel(P, 1, DoorLabel(6, false), CODE_SUB, true, bSmall);
                AddBreach(X, P, 2, 0, bSmall);
                AddBreach(X, P, 3, 1, bSmall);
                AddBreach(X, P, 4, 2, bSmall);
                AddBreach(X, P, 5, 3, bSmall);
                AddBreach(X, P, 6, 4, bSmall);
                AddBreach(X, P, 7, 5, bSmall);
                P.Add(8, "Breaching Round & Clear", CODE_NONE, false, NYA);
                P.Add(9, "Ram & Clear", CODE_NONE, false, NYA);
                return;
            case "5.1":
                P.Title = DoorLabel(6, false);
                AddDoorGrenades(X, P, 6, DoorLabel(6, false), 1);
                return;
            case "6":
                P.Title = "Grenade";
                P.Add(1, DoorLabel(4, false), CODE_SUB, true);
                AddBreach(X, P, 2, 9, bSmall);    // On My Grenade
                return;
            case "6.1":
                P.Title = DoorLabel(4, false);
                AddDoorGrenades(X, P, 4, DoorLabel(4, false), 0);
                return;
        }
        return;
    }
    if (bOpen)
    {
        switch (sPath)
        {
            case "4":
                P.Title = "Covert";
                P.Add(1, DoorLabel(2, true), CODE_DOOR + 20, false);
                AddBreach(X, P, 2, M_PEEK_CLEAR_OPEN, bSmall);
                return;
            case "5":
                P.Title = "Hot";
                AddLabel(P, 1, DoorLabel(6, true), CODE_SUB, true, bSmall);
                return;
            case "5.1":
                P.Title = DoorLabel(6, true);
                AddDoorGrenades(X, P, 6, DoorLabel(6, true), 2);
                return;
            case "6":
                P.Title = "Grenade";
                P.Add(1, DoorLabel(4, true), CODE_SUB, true);
                AddBreach(X, P, 2, 9, bSmall);    // On My Grenade
                return;
            case "6.1":
                P.Title = DoorLabel(4, true);
                AddDoorGrenades(X, P, 4, DoorLabel(4, true), 0);
                return;
        }
    }
}

// Does every digit of sPath name a submenu (an open column) here?
static function bool HasPath(SmartTargetCmdCtx X, string sPath, SmartTargetCmdPage P)
{
    local int k, i;

    if (sPath == "")
        return true;
    for (k = 0; k < PathLen(sPath); k++)
    {
        Build(X, PathHead(sPath, k), false, P);
        i = P.Find(PathDigit(sPath, k));
        if (i < 0 || P.IsSub[i] != 1 || P.Grey[i] != "")
            return false;
    }
    return true;
}

// The longest prefix of sPath that still exists (after the target changed under the cascade).
static function string KeepPath(SmartTargetCmdCtx X, string sPath, SmartTargetCmdPage P)
{
    local int n;

    for (n = PathLen(sPath); n > 0; n--)
        if (HasPath(X, PathHead(sPath, n), P))
            return PathHead(sPath, n);
    return "";
}

// The footer's hints for the active input (pad: the pad hint key is held) and the level; in small mode
// Backspace is "Bksp". sSep goes between the hints (the header's dot on screen).
static function string Footer(bool bPad, bool bSub, bool bSmall, string sSep)
{
    if (bPad)
    {
        if (bSub)
            return "B Back" $ sSep $ "A Select" $ sSep $ "LT Zulu" $ sSep $ "L3 Fast";
        return "B Close" $ sSep $ "A Select" $ sSep $ "LT Zulu" $ sSep $ "L3 Fast";
    }
    if (!bSub)
        return "Esc close" $ sSep $ "RMB Zulu" $ sSep $ "Shift Fast";
    if (bSmall)
        return "Bksp back" $ sSep $ "Esc close" $ sSep $ "RMB Zulu" $ sSep $ "Shift Fast";
    return "Backspace back" $ sSep $ "Esc close" $ sSep $ "RMB Zulu" $ sSep $ "Shift Fast";
}

// Escape goes back only from a submenu with the pad in use (the pad's B); the keyboard's Escape closes.
static function bool EscapeGoesBack(bool bPad, bool bSub)
{
    return bPad && bSub;
}

//-----------------------------------------------------------------------------
// The self-test (crates/rs3-launch/tests/game_smart_cascade.rs). No world state.
//-----------------------------------------------------------------------------

// "n=Label" per line, ">>" on submenus, "[target]" on fire lines, "!reason" on greyed lines.
static function string Row(SmartTargetCmdCtx X, string sPath, bool bSmall)
{
    local SmartTargetCmdPage P;

    P = new(None) class'SmartTargetCmdPage';
    Build(X, sPath, bSmall, P);
    return PageRow(P);
}

static function string PageRow(SmartTargetCmdPage P)
{
    local int i;
    local string S;

    for (i = 0; i < P.Num.Length; i++)
    {
        if (S != "")
            S = S $ " ";
        S = S $ P.Num[i] $ "=" $ P.Label[i];
        if (P.IsSub[i] == 1)
            S = S $ ">>";
        if (P.Target[i] != "")
            S = S $ "[" $ P.Target[i] $ "]";
        if (P.Grey[i] != "")
            S = S $ "!" $ P.Grey[i];
    }
    return S;
}

// Every line under root digit sRoot, greyed lines included, "path=Label" "|"-separated, submenus followed.
static function string Tree(SmartTargetCmdCtx X, string sRoot)
{
    local SmartTargetCmdPage P;
    local int i;

    P = new(None) class'SmartTargetCmdPage';
    Build(X, "", false, P);
    i = P.Find(int(sRoot));
    if (i < 0)
        return "";
    if (P.IsSub[i] == 1)
        return sRoot $ "=" $ P.Label[i] $ TreeUnder(X, sRoot);
    return sRoot $ "=" $ P.Label[i];
}

static function string TreeUnder(SmartTargetCmdCtx X, string sPath)
{
    local SmartTargetCmdPage P;
    local int i;
    local string S, sAt;

    P = new(None) class'SmartTargetCmdPage';
    Build(X, sPath, false, P);
    for (i = 0; i < P.Num.Length; i++)
    {
        sAt = PathJoin(sPath, P.Num[i]);
        S = S $ "|" $ sAt $ "=" $ P.Label[i];
        if (P.IsSub[i] == 1)
            S = S $ TreeUnder(X, sAt);
    }
    return S;
}

// The line at a full path ("5.1.4"): its page (the parent column) and index.
static function int LineAt(SmartTargetCmdCtx X, string sPath, SmartTargetCmdPage P)
{
    local int n;

    n = PathLen(sPath);
    Build(X, PathHead(sPath, n - 1), false, P);
    return P.Find(PathDigit(sPath, n - 1));
}

static function int CodeAt(SmartTargetCmdCtx X, string sPath)
{
    local SmartTargetCmdPage P;
    local int i;

    P = new(None) class'SmartTargetCmdPage';
    i = LineAt(X, sPath, P);
    if (i < 0)
        return -1;
    return P.Code[i];
}

static function string SpokenAt(SmartTargetCmdCtx X, string sPath)
{
    local SmartTargetCmdPage P;
    local int i;

    P = new(None) class'SmartTargetCmdPage';
    i = LineAt(X, sPath, P);
    if (i < 0)
        return "";
    return P.Spoken[i];
}

static function SmartTargetCmdCtx NewCtx(int iCtx)
{
    local SmartTargetCmdCtx X;

    X = new(None) class'SmartTargetCmdCtx';
    X.iCtx = iCtx;
    X.sTeam = "RED";
    X.sRoe = "Assault";
    X.iPlayerSlot = 0;
    class'SmartTargetTeamRows'.static.SampleTeams(X);
    return X;
}

static function SmartTargetCmdCtx DoorSample(bool bOpen, int iGear)
{
    local SmartTargetCmdCtx X;

    if (bOpen)
        X = NewCtx(CTX_OPEN_DOOR);
    else
        X = NewCtx(CTX_CLOSED_DOOR);
    X.iGear = iGear;
    X.iBreach = BreachBits(iGear, bOpen);
    return X;
}

static function SlotSample(SmartTargetCmdCtx X, int i, int Id, string L)
{
    X.SlotId[i] = Id;
    X.SlotLabel[i] = L;
    X.SlotOn[i] = 1;
}

static function SmartTargetCmdCtx FloorSample(bool bGrenades)
{
    local SmartTargetCmdCtx X;
    local int t;

    X = NewCtx(CTX_FLOOR);
    SlotSample(X, 0, 2, "Team Move To");
    SlotSample(X, 1, 3, "Move & Grenade");
    SlotSample(X, 2, class'SmartTargetAdv'.static.CoverId(), "Cover Here");
    SlotSample(X, 3, class'SmartTargetAdv'.static.RoeId(), "ROE: Assault");
    if (bGrenades)
        for (t = 0; t < 4; t++)
        {
            X.SubId[4 + t] = 4 + t;
            X.SubLabel[4 + t] = GrenadeStock(t + 1);
        }
    return X;
}

static function int SampleCount()
{
    return 20;
}

// The self-test's synthetic contexts, by the coverage fixture's `where` names.
static function SmartTargetCmdCtx Sample(int i, out string sName)
{
    local SmartTargetCmdCtx X;
    local int All;

    All = 15 | 16 | 32 | 256;
    switch (i)
    {
        case 0: sName = "closed-door"; return DoorSample(false, All);
        case 1: sName = "closed-door-trap"; X = DoorSample(false, All); X.bTrap = true; return X;
        case 2: sName = "locked-door"; X = DoorSample(false, All); X.bLocked = true; return X;
        case 3: sName = "open-door"; return DoorSample(true, All);
        case 4: sName = "window"; X = NewCtx(CTX_WINDOW); SlotSample(X, 0, 1, "Open"); return X;
        case 5: sName = "ladder"; X = NewCtx(CTX_LADDER); SlotSample(X, 0, 1, "Climb"); return X;
        case 6: sName = "hostage"; X = NewCtx(CTX_HOSTAGE); SlotSample(X, 0, 1, "Come With Me"); return X;
        case 7: sName = "terrorist"; return NewCtx(CTX_TERRORIST);
        case 8: sName = "terrorist-dynops"; X = NewCtx(CTX_TERRORIST); X.bDynOps = true; return X;
        case 9: sName = "surrendered"; X = NewCtx(CTX_SURRENDERED); SlotSample(X, 0, 1, "Secure"); return X;
        case 10: sName = "bomb"; X = NewCtx(CTX_BOMB); SlotSample(X, 0, 1, "Disarm Bomb"); return X;
        case 11: sName = "device"; X = NewCtx(CTX_DEVICE); SlotSample(X, 0, 3, "Keypad"); return X;
        case 12: sName = "floor"; return FloorSample(true);
        case 13: sName = "member"; X = NewCtx(CTX_MEMBER); X.iMemberSlot = 1; return X;
        case 14: sName = "dynops"; X = NewCtx(CTX_DYNOPS); X.bDynOps = true; SlotSample(X, 0, 1, "Plant Wall Charge"); return X;
        case 15: sName = "civilian-dynops"; X = NewCtx(CTX_CIVILIAN); X.bDynOps = true; SlotSample(X, 0, 1, "Restrain"); return X;
        case 16: sName = "none"; return NewCtx(CTX_NONE);
        case 17: sName = "closed-door-nogear"; return DoorSample(false, 0);
        case 18: sName = "floor-nogear"; return FloorSample(false);
        case 19: sName = "civilian"; return NewCtx(CTX_CIVILIAN);
    }
    sName = "";
    return None;
}

static function SmartTargetCmdCtx Named(string sWant)
{
    local int i;
    local string s;
    local SmartTargetCmdCtx X;

    for (i = 0; i < SampleCount(); i++)
    {
        X = Sample(i, s);
        if (s == sWant)
            return X;
    }
    return None;
}

static function LogRow(string sKey, string sVal)
{
    log("[SmartTarget] cascade-test" @ sKey $ ":" @ sVal);
}

static function SelfTest()
{
    local SmartTargetCmdCtx X, Y;
    local SmartTargetCmdPage P;
    local int i, d;
    local string s, t;

    X = Named("closed-door");
    LogRow("closed-door root", Row(X, "", false));
    LogRow("closed-door 3", Row(X, "3", false));
    LogRow("closed-door 4", Row(X, "4", false));
    LogRow("closed-door 5", Row(X, "5", false));
    LogRow("closed-door 5.1", Row(X, "5.1", false));
    LogRow("closed-door 6", Row(X, "6", false));
    LogRow("closed-door 6.1", Row(X, "6.1", false));
    LogRow("closed-door 7", Row(X, "7", false));
    LogRow("small closed-door 5", Row(X, "5", true));
    LogRow("headerpath closed-door 5", HeaderPath(X, "5", new(None) class'SmartTargetCmdPage'));
    LogRow("spoken closed-door 5.1.4", SpokenAt(X, "5.1.4"));
    LogRow("code closed-door 5.2", string(CodeAt(X, "5.2")));
    LogRow("code closed-door 2", string(CodeAt(X, "2")));
    LogRow("default closed-door", DefaultLabel(X));
    P = new(None) class'SmartTargetCmdPage';
    Build(X, "5", false, P);
    LogRow("lastnum closed-door 5", string(P.LastNum));
    X = Named("closed-door-nogear");
    LogRow("closed-door-nogear 5", Row(X, "5", false));
    LogRow("closed-door-nogear 5.1", Row(X, "5.1", false));
    LogRow("closed-door-nogear 6", Row(X, "6", false));
    LogRow("closed-door-trap 3", Row(Named("closed-door-trap"), "3", false));
    LogRow("locked-door header", Header(Named("locked-door")));
    X = Named("open-door");
    LogRow("open-door root", Row(X, "", false));
    LogRow("open-door 4", Row(X, "4", false));
    LogRow("open-door 5", Row(X, "5", false));
    LogRow("open-door 5.1", Row(X, "5.1", false));
    LogRow("open-door 6", Row(X, "6", false));
    LogRow("code open-door 4.2", string(CodeAt(X, "4.2")));
    for (i = 0; i < SampleCount(); i++)
    {
        X = Sample(i, s);
        if (X.iCtx != CTX_CLOSED_DOOR && X.iCtx != CTX_OPEN_DOOR)
            LogRow(s $ " root", Row(X, "", false));
        if (X.iCtx == CTX_FLOOR)
            LogRow(s $ " 4", Row(X, "4", false));
        for (d = 0; d <= 9; d++)
        {
            t = Tree(X, string(d));
            if (t != "")
                LogRow("tree" @ s @ d, t);
        }
    }
    // Comply greys when Dynamic Ops binds no Compliance key or its Compliance rule is off (fix pass 2, M2).
    X = Named("terrorist-dynops");
    X.sComplyWhy = "No key bound to Compliance";
    LogRow("terrorist-dynops-nokey root", Row(X, "", false));
    X.sComplyWhy = "Compliance rule off";
    LogRow("terrorist-dynops-off root", Row(X, "", false));
    // An ordinary civilian (R6Hostage.m_bCivilian): the hostage's line, greyed, under the civilian's title.
    X = NewCtx(CTX_CIVILIAN);
    X.bWontFollow = true;
    SlotSample(X, 0, 1, "Come With Me");
    LogRow("civilian-ordinary root", Row(X, "", false));
    LogRow("civilian-ordinary header", Header(X));
    // A target that changes under the cascade keeps the longest path that still exists.
    Y = Named("open-door");
    LogRow("keep closed->open 5.2", KeepPath(Y, "5.2", new(None) class'SmartTargetCmdPage'));
    LogRow("keep closed->open 3.1", KeepPath(Y, "3.1", new(None) class'SmartTargetCmdPage'));
    LogRow("footer pad sub", Footer(true, true, false, " / "));
    LogRow("footer kb top", Footer(false, false, false, " / "));
    LogRow("escape pad sub", string(EscapeGoesBack(true, true)));
}

defaultproperties
{
}
