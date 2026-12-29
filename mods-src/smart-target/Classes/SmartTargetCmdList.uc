//=============================================================================
// SmartTargetCmdList: the LB command cascade (FR:TE style) on the team key (SmartTeamRose, and the pad's
// LB hold), until the modern radial lands. SmartTargetCA opens it for what
// the crosshair is on (CmdTarget); the columns come from SmartTargetCascadeRows over SmartTargetCmdCtx.
// It stays open after the key goes up (a toggle).
//
//   Keys      a digit is the deepest column's line with that number (one press per key down and up);
//             0 is Exit Menu at the root and Back with a submenu open; a greyed line takes the focus and
//             shows its reason, it never fires; Backspace goes back; Escape closes (with the pad in
//             use, Escape is its B: back in a submenu); Up/Down and the wheel move the focus; Enter
//             activates it; Shift arms Fast; the team key again closes.
//   Mouse     movement shows a cursor; a left click activates the line under it, a right click the same
//             on Zulu (orders the game can queue).
//   Pad       the pad runs its menu mode while the cascade is up (mask bit 4096).
//
// Orders go out through the same functions as the 8-way wheel and the team rose
// (SmartTargetCA.DoorOrder / BreachOrder / TeamPick / StackCheckOrder) and SmartTargetTeamOrders. Every
// open, submenu, back, close, grey focus and fire logs one [Cmd] line (docs/devenv.md).
//=============================================================================
class SmartTargetCmdList extends SmartTargetRoseBase;

var SmartTargetCmdCtx  m_X;
var SmartTargetCmdPage m_P[3];      // the open columns: the root, then each open submenu
var SmartTargetCmdPage m_Sc[7];     // scratch pages for measuring and checking, made once (a page made with new is
                                    // not freed until the level changes: never make one per draw)
var SmartTargetCascadeLayout m_LFit; // the fit check's scratch layout, made once
var string m_sPath;                 // the open submenus ("" the root, "5" HOT, "5.1")
var int    m_iDigitsDown;           // bit per digit key down: one press per down/up pair
var int    m_iPageKeysDown;         // the TEAM page's F1-F4 (bits 0-3), Left (4), Right (5) pressed while it was up
var string m_sNote;                 // a refusal shown in the band for one line (m_iNoteAt of m_sNotePath)
var int    m_iNoteAt;
var string m_sNotePath;
var Actor  m_Target;                // what the cascade orders (CmdTarget), None for nothing
var bool   m_bTeamPage;             // the RB TEAM page is up instead of the LB cascade
var int    m_iTicks;                // the TEAM page's ticked team slots, remembered between openings
var string m_sSig;                  // the context's signature: a change relabels
var int    m_iChip;                 // the TEAM page's chip focus: 0-2 the teams, 3 ALL, 4 SEL
var array<R6InteractionRoseDesVents> m_Claimed;   // roses on digit keys, parked while the list is up
var array<string> m_ClaimedKey;                  // their action key names, given back on close
var bool  m_bFast;            // Fast armed for the next order (Shift, the pad's L3): it goes out with Run held
var R6IORotatingDoor m_Door;
var R6CircumstantialActionQuery m_Q;
var int   m_iFocus;           // the focused line's index in the deepest column, -1 none
var bool  m_bCursor;          // the mouse (or the pad's cursor) moved since the open: show the dart
var float m_fCX, m_fCY;       // the cursor, screen px
var float m_fScale;           // the last draw's viewH / 1080

// The last draw's geometry, for hovering: the panel's x span and each shown line's y span.
var float m_fPX0, m_fPX1, m_fPY0, m_fPY1;
var float m_fRowY0[12], m_fRowY1[12];
var int   m_iRows;
var bool  m_bLoggedDraw;

var float m_fDartX[4], m_fDartY[4];   // the cursor dart's polygon (tip, corner, notch, corner)

var SmartTargetCascadeLayout m_L;  // the last draw's geometry (SmartTargetCascadeRows' numbers file, real fonts)
var bool  m_bMeasured;        // m_L is measured for the columns as they were last built (Rebuild)
var bool  m_bSmall;           // small mode at the last draw: the rail and the short forms
var bool  m_bLoggedGeom;      // the geometry line is logged once per open
var bool  m_bLoggedBand;      // the band's geometry line, once per open
var bool  m_bFitChecked;      // the fit check, once per open (SmartTargetCA.bFitCheck)
var float m_ColX[3], m_ColW[3];   // the last draw's columns, for hovering and clicks
var float m_LineY[36];            // each column's line tops (column * 12 + line)
var int   m_ColLines[3];
var float m_HeadW;
var float m_BandX0, m_BandX1, m_BandY0, m_BandY1;
var float m_ChipX[5], m_ChipW[5], m_ChipY;   // the TEAM page's chips as drawn
var int   m_ChipN;
var bool  m_bLoggedTeam, m_bLoggedCaption;

var Texture m_TexBox;
var bool    m_bArtTried;
var Font    m_Font12, m_Font14, m_Font15, m_Font17, m_Font22;

//-----------------------------------------------------------------------------
// The model
//-----------------------------------------------------------------------------

function SmartTargetCA OrdersCA()
{
    if (m_Player == None)
        return None;
    return SmartTargetCA(m_Player.m_InteractionCA);
}

// The base rose closes when none of its four stock items exists; the cascade's lines are its own.
function bool AnyEntry()
{
    return true;
}

function SetMenuChoice(int iChoice)
{
    m_iCurrentMnuChoice = -1;
}

function int Depth()
{
    return class'SmartTargetCascadeRows'.static.PathLen(m_sPath);
}

function SmartTargetCmdPage Deepest()
{
    return m_P[Depth()];
}

// The context of a target (SmartTargetCmdCtx.CTX_*), by its class.
function int KindOf(Actor T, R6IORotatingDoor D)
{
    if (D != None)
    {
        if (D.m_bIsDoorClosed)
            return 1;
        return 2;
    }
    if (T == None)
        return 0;
    if (T == m_Player)
        return 10;
    if (T.IsA('DynamicDoorTrap') || T.IsA('DynamicTripwire') || T.IsA('DynamicDemolition') || T.IsA('DynamicDevice')
        || T.IsA('DynamicDownedOperator'))
        return 12;
    if (T.IsA('DynamicCivilian'))
        return 13;
    if (R6IORotatingDoor(T) != None)
        return 3;
    if (R6Terrorist(T) != None)
    {
        if (m_Q != None && m_Q.aQueryTarget == T && m_Q.iHasAction == 1 && m_Q.iTeamActionIDList[0] != 0)
            return 7;
        return 6;
    }
    if (R6Rainbow(T) != None)
        return 11;
    if (T.IsA('R6Hostage'))
    {
        if (class'SmartTargetCA'.static.WontFollow(T))
            return 13;
        return 5;
    }
    if (T.IsA('R6LadderVolume'))
        return 4;
    if (T.IsA('R6IOBomb'))
        return 8;
    return 9;
}

// Fills the context from the door, the target and the requested query (SmartTargetCA.PrepareTeamQuery).
function FillCtx()
{
    local SmartTargetCmdCtx X;
    local SmartTargetCA CA;
    local Actor T;
    local R6Rainbow R;
    local int i, Id;

    CA = OrdersCA();
    X = new(None) class'SmartTargetCmdCtx';
    class'SmartTargetTeamOrders'.static.FillTeams(CA, X);
    X.iTicks = m_iTicks;
    X.sTeam = class'SmartTargetTeamRows'.static.TeamName(X.iPlayerSlot);
    X.sTeam = Caps(X.sTeam);
    X.sRoe = class'SmartTargetAdv'.static.RoeText(m_Player);
    X.iGear = TeamGear();
    if (CA != None)
        X.bDynOps = CA.DynOpsOn();
    X.iCtx = KindOf(m_Target, m_Door);
    X.bWontFollow = m_Door == None && class'SmartTargetCA'.static.WontFollow(m_Target);
    if (X.bDynOps && (X.iCtx == 6 || X.iCtx == 13))
        X.sComplyWhy = CA.ComplyWhy();
    if (m_Door != None)
    {
        X.bLocked = m_Door.m_bIsDoorLocked;
        X.iGear = X.iGear | class'SmartTargetBreach'.static.TeamGear(m_Player.m_TeamManager, m_Door);
        for (i = 0; i < class'SmartTargetBreach'.static.MethodCount(); i++)
            if (class'SmartTargetBreach'.static.Gate(m_Player.m_TeamManager, m_Door, i) == "")
                X.iBreach = X.iBreach | (1 << i);
        if (CA != None)
            X.bTrap = CA.DoorHasTrap(m_Door);
    }
    R = R6Rainbow(m_Target);
    if (R != None && CA != None)
    {
        X.bSelected = CA.GroupFind(R6RainbowAI(R.Controller)) >= 0;
        if (R6RainbowAI(R.Controller) != None)
            X.iMemberSlot = CA.TeamSlot(R6RainbowAI(R.Controller).m_TeamManager);
    }
    T = None;
    if (m_Q != None && m_Q.iHasAction == 1)
        T = m_Q.aQueryTarget;
    if (m_Door == None && T != None && (T == m_Target || X.iCtx == 10))
    {
        for (i = 0; i < 4; i++)
        {
            Id = m_Q.iTeamActionIDList[i];
            X.SlotId[i] = Id;
            if (Id == 0)
                continue;
            if (class'SmartTargetAdv'.static.IsOurId(Id))
            {
                X.SlotLabel[i] = class'SmartTargetAdv'.static.Label(Id, m_Player);
                X.SlotOn[i] = 1;
            }
            else
            {
                X.SlotLabel[i] = T.R6GetCircumstantialActionString(Id);
                if (T.R6ActionCanBeExecuted(Id, m_Player))
                    X.SlotOn[i] = 1;
            }
        }
        for (i = 0; i < 16; i++)
        {
            Id = m_Q.iTeamSubActionsIDList[i];
            if (Id == 0 || X.SlotId[i / 4] == 0 || class'SmartTargetAdv'.static.IsOurId(X.SlotId[i / 4]))
                continue;
            if (!T.R6ActionCanBeExecuted(Id, m_Player))
                continue;
            X.SubId[i] = Id;
            X.SubLabel[i] = T.R6GetCircumstantialActionString(Id);
        }
    }
    m_X = X;
}

// What a change of would relabel the cascade: the context, the door, the slots, the trap, the selection.
function string Signature()
{
    local int i;
    local string s;

    if (m_bTeamPage)
        return m_X.TeamSignature();
    s = class'SmartTargetCascadeRows'.static.CtxName(m_X) $ "|" $ int(m_X.bLocked) $ int(m_X.bTrap) $ int(m_X.bDynOps)
        $ m_X.sComplyWhy $ int(m_X.bSelected) $ int(m_X.bWontFollow) $ "|" $ m_X.iMemberSlot $ m_X.iPlayerSlot $ "|" $ m_X.iBreach;
    for (i = 0; i < 4; i++)
        s = s $ "," $ m_X.SlotId[i] $ ":" $ m_X.SlotOn[i];
    return s;
}

// Scratch page n (0-6), made on first use and kept.
function SmartTargetCmdPage Sc(int n)
{
    if (m_Sc[n] == None)
        m_Sc[n] = new(None) class'SmartTargetCmdPage';
    return m_Sc[n];
}

// Builds every open column; small mode follows the last draw.
function Rebuild()
{
    local int k;

    for (k = 0; k < 3; k++)
        if (m_P[k] == None)
            m_P[k] = new(None) class'SmartTargetCmdPage';
    m_bMeasured = false;
    m_X.iTicks = m_iTicks;
    for (k = 0; k <= Depth() && k < 3; k++)
    {
        if (m_bTeamPage)
            class'SmartTargetTeamRows'.static.Build(m_X, class'SmartTargetCascadeRows'.static.PathHead(m_sPath, k), false, m_P[k]);
        else
            class'SmartTargetCascadeRows'.static.Build(m_X, class'SmartTargetCascadeRows'.static.PathHead(m_sPath, k), m_bSmall, m_P[k]);
    }
    for (k = Depth() + 1; k < 3; k++)
        m_P[k].Clear();
}

// The digits of a column, "0,1,2,...".
function string Numbers(SmartTargetCmdPage P)
{
    local int i;
    local string S;

    for (i = 0; i < P.Num.Length; i++)
    {
        if (i > 0)
            S = S $ ",";
        S = S $ P.Num[i];
    }
    return S;
}

// The deepest column's line with digit n gets the focus, else its first line that is not Exit.
function FocusNum(int n)
{
    local SmartTargetCmdPage P;

    P = Deepest();
    m_iFocus = P.Find(n);
    if (m_iFocus < 0 && P.Num.Length > 0)
    {
        m_iFocus = 0;
        if (P.Num[0] == 0 && P.Num.Length > 1)
            m_iFocus = 1;
    }
}

// Shows the columns for sPath with line n of the deepest focused.
function ShowPath(string sPath, int n)
{
    m_sPath = sPath;
    Rebuild();
    FocusNum(n);
}

//-----------------------------------------------------------------------------
// Opening and closing
//-----------------------------------------------------------------------------

// Opens the cascade for a door (D, the circumstantial query Q), another target (T, with Q the requested
// query), or nothing.
function OpenFor(R6CircumstantialActionQuery Q, R6IORotatingDoor D, Actor T)
{
    if (m_Player == None || m_Player.m_TeamManager == None || bVisible)
        return;
    m_Q = Q;
    m_Door = D;
    m_Target = T;
    if (D != None)
        m_Target = D;
    m_bTeamPage = false;
    m_iDigitsDown = 0;
    m_sNote = "";
    FillCtx();
    m_sSig = Signature();
    m_bCursor = false;
    m_bLoggedDraw = false;
    m_bLoggedGeom = false;
    m_bLoggedBand = false;
    m_bFitChecked = false;
    m_bLoggedTeam = false;
    m_bLoggedCaption = false;
    DisplayMenu(true);
    ShowPath("", 1);
    log("[Cmd] list open ctx=" $ class'SmartTargetCascadeRows'.static.CtxName(m_X) @ "lines=" $ Numbers(m_P[0]));
}

// Opens the RB TEAM page (single player): the TEAM lines for the ticked teams, the chip bar above them.
function OpenTeam()
{
    if (m_Player == None || m_Player.m_TeamManager == None || bVisible)
        return;
    m_Q = None;
    m_Door = None;
    m_Target = None;
    m_bTeamPage = true;
    m_iDigitsDown = 0;
    m_sNote = "";
    m_iChip = 0;
    FillCtx();
    m_sSig = Signature();
    m_bCursor = false;
    m_bLoggedDraw = false;
    DisplayMenu(true);
    ShowPath("", 1);
    log("[Cmd] team open ticks=" $ class'SmartTargetTeamOrders'.static.Slots(m_iTicks) @ "sel=" $ m_X.iGroup);
}

// A chip toggled (F1-F4, the pad's X on the focused chip, a click): a team flips, ALL ticks all (none
// when all are), SEL clears the selection.
function ToggleChip(int iChip)
{
    if (iChip == 4)
    {
        if (m_X.iGroup <= 0)
            return;
        OrdersCA().GroupClear("SEL chip");
    }
    else
        m_iTicks = class'SmartTargetTeamRows'.static.Toggle(m_iTicks, iChip);
    log("[Cmd] team tick chip=" $ iChip @ "ticks=" $ class'SmartTargetTeamOrders'.static.Slots(m_iTicks));
    FillCtx();
    m_sSig = Signature();
    ShowPath(m_sPath, -1);
}

function MoveChip(int iDir)
{
    local int n;

    n = 4;
    if (m_X != None && m_X.iGroup > 0)
        n = 5;
    m_iChip = Clamp(m_iChip + iDir, 0, n - 1);
}

// While the list is up its number keys are its own. A stock rose on a digit (the inventory rose on 6) would take
// the press first (a rose swallows its action key): its action key is parked on a name no key is bound to,
// and given back on close. The player's binds are not touched.
function DisplayMenu(bool bDisplay, optional bool bOpen)
{
    Super.DisplayMenu(bDisplay, bOpen);
    m_iDigitsDown = 0;
    // A key held when the page opened is the game's: its release goes on.
    m_iPageKeysDown = 0;
    if (bVisible)
        ClaimDigits();
    else
    {
        FreeDigits();
        // The armed state never outlives the list; an order already given keeps its token.
        m_bFast = false;
    }
}

function ClaimDigits()
{
    local int i, k;
    local R6InteractionRoseDesVents R;

    if (m_Claimed.Length > 0 || m_Player == None || m_Player.Player == None)
        return;
    for (i = 0; i < m_Player.Player.LocalInteractions.Length; i++)
    {
        R = R6InteractionRoseDesVents(m_Player.Player.LocalInteractions[i]);
        if (R == None || R == self || R.m_ActionKey == "")
            continue;
        k = int(m_Player.GetKey(R.m_ActionKey));
        if (k < 48 || k > 57)
            continue;
        m_Claimed[m_Claimed.Length] = R;
        m_ClaimedKey[m_ClaimedKey.Length] = R.m_ActionKey;
        R.m_ActionKey = "SmartListParked";
    }
    if (m_Claimed.Length > 0)
        log("[Cmd] list claims digits from" @ m_Claimed.Length @ "rose(s)");
}

function FreeDigits()
{
    local int i;

    for (i = 0; i < m_Claimed.Length; i++)
        if (m_Claimed[i] != None)
            m_Claimed[i].m_ActionKey = m_ClaimedKey[i];
    m_Claimed.Remove(0, m_Claimed.Length);
    m_ClaimedKey.Remove(0, m_ClaimedKey.Length);
}

function ToggleFast()
{
    m_bFast = !m_bFast;
    // player_run: the player's own Run byte, which arming leaves alone.
    if (m_bFast)
        log("[Cmd] list fast on player_run=" $ ViewportOwner.Actor.GetPropertyText("m_bPlayerRun"));
    else
        log("[Cmd] list fast off player_run=" $ ViewportOwner.Actor.GetPropertyText("m_bPlayerRun"));
}

function CloseList(string sWhy)
{
    if (!bVisible)
        return;
    DisplayMenu(false);
    if (sWhy != "")
        log("[Cmd] list close" @ sWhy);
}

// Every tick while open: death, a pause or spectating closes the cascade; a target that changed (deleted,
// dead, become the player, another kind, other query slots, a door opened or closed) relabels it on the
// longest path that still exists.
function Tick(float Delta)
{
    Super.Tick(Delta);
    if (!bVisible || m_Player == None)
        return;
    RefreshContext();
}

// A game window menu or the planning map over the page: "menu" or "map", "" none. Neither
// pauses the game in single player (fix pass 2 spy: the planning map, G, and the operative selector's window come
// up with no Pauser). m_bAMenuIsDisplayed is no witness: the page itself sets it (R6InteractionRoseDesVents).
function string MenuOver()
{
    if (m_Player.Level.m_bInGamePlanningActive)
        return "map";
    if (m_Player.Player != None && m_Player.Player.bShowWindowsMouse)
        return "menu";
    return "";
}

function RefreshContext()
{
    local string sSig, sKeep;
    local Pawn P;

    if (m_Player.m_pawn == None || !m_Player.m_pawn.IsAlive())
    {
        CloseList("dead");
        return;
    }
    if (m_Player.Level.Pauser != None)
    {
        CloseList("paused");
        return;
    }
    if (m_Player.bOnlySpectator)
    {
        CloseList("spectator");
        return;
    }
    if (MenuOver() != "")
    {
        CloseList(MenuOver());
        return;
    }
    if (m_Target != None)
    {
        P = Pawn(m_Target);
        if (m_Target.bDeleteMe || (P != None && (!P.IsAlive() || P == m_Player.Pawn)))
        {
            m_Target = None;
            m_Door = None;
            m_Q = None;
        }
    }
    FillCtx();
    sSig = Signature();
    if (sSig == m_sSig)
        return;
    m_sSig = sSig;
    if (m_bTeamPage)
    {
        ShowPath(m_sPath, -1);
        log("[Cmd] team relabel ticks=" $ class'SmartTargetTeamOrders'.static.Slots(m_iTicks) @ "player=" $ m_X.iPlayerSlot @ "sig=" $ sSig);
        return;
    }
    sKeep = class'SmartTargetCascadeRows'.static.KeepPath(m_X, m_sPath, Sc(0));
    ShowPath(sKeep, 1);
    log("[Cmd] list relabel ctx=" $ class'SmartTargetCascadeRows'.static.CtxName(m_X) @ "path=" $ m_sPath @ "lines=" $ Numbers(Deepest()));
}

//-----------------------------------------------------------------------------
// Moving and picking
//-----------------------------------------------------------------------------

function Step(int iDir)
{
    if (Deepest().Num.Length == 0)
        return;
    m_iFocus = Clamp(m_iFocus + iDir, 0, Deepest().Num.Length - 1);
}

function MoveCursor(float fDX, float fDY)
{
    local int i, k;

    if (!m_bCursor)
    {
        // The cursor starts on the focused line's right end.
        m_bCursor = true;
        k = Depth();
        m_fCX = m_ColX[k] + m_ColW[k] - 20.0 * m_fScale;
        if (m_iFocus >= 0 && m_iFocus < m_ColLines[k] && m_L != None)
            m_fCY = m_LineY[k * 12 + m_iFocus] + m_L.RowH / 2.0;
    }
    m_fCX += fDX * m_fScale;
    m_fCY += fDY * m_fScale;
    if (m_fCX < 0.0) m_fCX = 0.0;
    if (m_fCY < 0.0) m_fCY = 0.0;
    if (HitLine(m_fCX, m_fCY, k, i) && k == Depth())
        m_iFocus = i;
}

// The cursor is over something the cascade drew: a column's line, the header, the band.
function bool CursorOnPanel()
{
    local int k, i;

    if (HitLine(m_fCX, m_fCY, k, i))
        return true;
    if (m_L == None)
        return false;
    if (m_fCX >= m_L.X0 && m_fCX < m_L.X0 + m_HeadW && m_fCY >= m_L.Y0 && m_fCY < m_L.Y0 + m_L.RowH)
        return true;
    return m_fCX >= m_BandX0 && m_fCX < m_BandX1 && m_fCY >= m_BandY0 && m_fCY < m_BandY1;
}

// A click: the line under the cursor in any column (shown cursor), else the focused line.
function ClickAt(bool bZulu)
{
    local int k, i;

    if (m_bCursor && !bZulu && HitChip(m_fCX, m_fCY) >= 0)
    {
        ToggleChip(HitChip(m_fCX, m_fCY));
        return;
    }
    if (!m_bCursor)
    {
        Activate(Depth(), m_iFocus, bZulu);
        return;
    }
    if (HitLine(m_fCX, m_fCY, k, i))
        Activate(k, i, bZulu);
}

// A digit: the deepest column's line with that number; 0 at the root exits, with a submenu open goes back.
function PickNumber(int n)
{
    local int i;

    if (n == 0)
    {
        if (Depth() > 0)
            Back();
        else
            CloseList("exit");
        return;
    }
    i = Deepest().Find(n);
    if (i < 0)
        return;
    Activate(Depth(), i, false);
}

// Line i of column iCol: an ancestor column first pops back to it. Root 0 is Exit Menu (Back with a
// submenu open); a greyed line takes the focus and shows its reason; a submenu opens; anything else fires.
function Activate(int iCol, int i, bool bZulu)
{
    local SmartTargetCmdPage P;
    local string sAt;

    if (iCol < 0 || iCol > Depth() || i < 0 || i >= m_P[iCol].Num.Length)
        return;
    if (iCol == 0 && m_P[0].Num[i] == 0)
    {
        if (Depth() > 0)
            Back();
        else
            CloseList("exit");
        return;
    }
    if (iCol < Depth())
        ShowPath(class'SmartTargetCascadeRows'.static.PathHead(m_sPath, iCol), m_P[iCol].Num[i]);
    P = Deepest();
    m_iFocus = i;
    sAt = class'SmartTargetCascadeRows'.static.PathJoin(m_sPath, P.Num[i]);
    if (P.Grey[i] != "")
    {
        log("[Cmd] list grey line=" $ sAt @ "reason=" $ P.Grey[i]);
        return;
    }
    if (P.IsSub[i] == 1)
    {
        if (Depth() >= 2)
            return;
        ShowPath(sAt, 1);
        log("[Cmd] list sub" @ sAt @ P.Label[i] @ "lines=" $ Numbers(Deepest()));
        return;
    }
    // A right click (the pad's LT) means "wait for Zulu": a line the game cannot queue is refused, the page
    // stays, and the band shows why.
    if (bZulu && !CanWait(P.Code[i]))
    {
        m_sNote = "Cannot wait for Zulu";
        m_iNoteAt = i;
        m_sNotePath = m_sPath;
        log("[Cmd] refused: cannot wait for Zulu line=" $ sAt @ "label=" $ P.Label[i]);
        return;
    }
    FireLine(i, bZulu);
}

// Lines whose order can wait for Zulu: the door and breach orders, the query slots, and the TEAM lines the
// Zulu queue takes (SmartTargetTeamOrders.Queueable). Not Stack & Check, Tag, Select, Select His Team, the
// trap rows, Comply, the go codes, Switch, Select Ticked Teams or Radio Silence: those go out at once.
function bool CanWait(int iCode)
{
    if (iCode >= 1000 && iCode < 3000)
        return true;
    if (iCode >= 6000 && iCode < 6100)
        return true;
    return class'SmartTargetTeamOrders'.static.Queueable(iCode);
}

// The reason the band shows for the focused line: its grey, or a refusal it just got ("" none).
function string BandReason(SmartTargetCmdPage P)
{
    if (m_iFocus < 0 || m_iFocus >= P.Num.Length)
        return "";
    if (P.Grey[m_iFocus] != "")
        return P.Grey[m_iFocus];
    if (m_sNote != "" && m_iNoteAt == m_iFocus && m_sNotePath == m_sPath)
        return m_sNote;
    return "";
}

function Back()
{
    local int n;

    if (Depth() <= 0)
        return;
    n = class'SmartTargetCascadeRows'.static.PathDigit(m_sPath, Depth() - 1);
    ShowPath(class'SmartTargetCascadeRows'.static.PathHead(m_sPath, Depth() - 1), n);
    log("[Cmd] list back");
}

function string TargetName()
{
    if (m_Door != None)
        return string(m_Door.Name);
    if (m_Target != None)
        return string(m_Target.Name);
    if (m_Q != None && m_Q.aQueryTarget != None)
        return string(m_Q.aQueryTarget.Name);
    return "none";
}

// A line that moves the team to a door: a door order but ROE (sector 7), Stack & Check, a breach order.
static function bool IsApproachCode(int iCode)
{
    if (iCode >= 1000 && iCode < 2000)
        return (iCode - 1000) / 10 != 7;
    return iCode == 4001 || (iCode >= 6000 && iCode < 6100);
}

// Fires line i of the deepest column through the order's own path. Every fire closes the cascade.
function FireLine(int i, bool bZulu)
{
    local SmartTargetCA CA;
    local SmartTargetCmdPage P;
    local int iCode, iSector, t, iSlot, iSub;
    local string sLabel, sWhy;
    local bool bFast;

    CA = OrdersCA();
    bFast = m_bFast;
    P = Deepest();
    iCode = P.Code[i];
    sLabel = P.Spoken[i];
    if (m_bTeamPage)
    {
        log("[Cmd] list fire line=" $ class'SmartTargetCascadeRows'.static.PathJoin(m_sPath, P.Num[i]) @ "label=" $ P.Label[i] @ "zulu=" $ bZulu @ "fast=False");
        if (CA == None || iCode == class'SmartTargetCascadeRows'.static.CodeExit())
        {
            CloseList("");
            return;
        }
        FireMore(CA, P, i, iCode, bZulu, sLabel);
        return;
    }
    log("[Cmd] list fire line=" $ class'SmartTargetCascadeRows'.static.PathJoin(m_sPath, P.Num[i]) @ "label=" $ P.Label[i]
        @ "zulu=" $ bZulu @ "fast=" $ m_bFast);
    // Fast: every line that gives an order reads the armed state and makes the team's Fast token
    // (SmartTargetFast) before it is dispatched, below, whatever the line's label: the route is its code.
    if (CA == None || iCode == class'SmartTargetCascadeRows'.static.CodeExit())
    {
        CloseList("");
        return;
    }
    if (iCode >= 6000 && iCode < 6100)
    {
        // A breach order (SmartTargetBreach): its one entry point.
        sWhy = CA.DoorRefusal(m_Door);
        CloseList("");
        if (sWhy != "")
        {
            log("[Cmd] refused:" @ sWhy);
            return;
        }
        // The gate may refuse, and a refusal must leave the team's running order (and its token) alone: the token is
        // made once the runner has started (its first step is taken on the next frame).
        if (CA.BreachOrder(m_Player.m_TeamManager, m_Door, iCode - 6000, bZulu))
        {
            CA.FastBegin(m_Player.m_TeamManager, "breach", bFast, bZulu);
            CA.ApproachStart(m_Player.m_TeamManager, sLabel, bFast);
        }
        return;
    }
    if ((iCode >= 1000 && iCode < 2000) || iCode == 4001)
    {
        sWhy = CA.DoorRefusal(m_Door);
        CloseList("");
        if (sWhy != "")
        {
            log("[Cmd] refused:" @ sWhy);
            return;
        }
        if (iCode == 4001)
        {
            CA.FastBegin(m_Player.m_TeamManager, "stack_check", bFast, false);
            CA.StackCheckOrder(m_Q, m_Door);
            CA.ApproachStart(m_Player.m_TeamManager, sLabel, bFast);
            return;
        }
        iSector = (iCode - 1000) / 10;
        t = (iCode - 1000) % 10;
        iSub = -1;
        if (t > 0)
            iSub = t + 8;
        if (IsApproachCode(iCode))
            CA.FastBegin(m_Player.m_TeamManager, "door", bFast, bZulu);
        CA.DoorOrder(m_Q, m_Door, iSector, m_X.iCtx == 2, iSub, bZulu, sLabel);
        // The approach watch: every door order but ROE moves the team to the door.
        if (IsApproachCode(iCode))
            CA.ApproachStart(m_Player.m_TeamManager, sLabel, bFast);
        return;
    }
    if (!m_Player.CanIssueTeamOrder() || m_Player.m_pawn == None || !m_Player.m_pawn.IsAlive())
    {
        log("[Cmd] refused: cannot issue team orders");
        CloseList("");
        return;
    }
    if (iCode >= 2000 && iCode < 3000)
    {
        iSlot = (iCode - 2000) / 10;
        iSub = (iCode - 2000) % 10 - 1;
        CloseList("");
        CA.FastBegin(m_Player.m_TeamManager, "move", bFast, bZulu);
        CA.TeamPick(iSlot, iSub, bZulu, sLabel);
        return;
    }
    FireMore(CA, P, i, iCode, bZulu, sLabel);
}

// The cascade's own routes: tag, select, traps, Comply and the TEAM lines (LB 7 Search over the TEAM
// page's ticks, LB 9 for the commanded team). Every fire closes the cascade, except the ROE / speed and
// the snipers' fire-hold leaves, which relabel and stay.
function FireMore(SmartTargetCA CA, SmartTargetCmdPage P, int i, int iCode, bool bZulu, string sLabel)
{
    local bool bLb, bStay;

    switch (iCode)
    {
        case 4005:    // Tag for Snipers
            CloseList("");
            class'SmartTargetCmds'.static.SnipersTag(CA, R6Terrorist(m_Target));
            return;
        case 4006:    // Select / Deselect the aimed operative
            CloseList("");
            CA.GroupToggle(R6Rainbow(m_Target));
            return;
        case 4007:    // Select His Team (SelectTeam's 1-based team number)
            CloseList("");
            class'SmartTargetCmds'.static.SelectTeam(CA, m_X.iMemberSlot + 1);
            return;
        case 4002:    // Check for Traps
            CloseList("");
            CA.TrapCheckOrder(m_Q, m_Door);
            return;
        case 4003:    // Defuse Trap
            CloseList("");
            CA.DefuseTrapOrder(m_Door);
            return;
        case 4004:    // Comply (Dynamic Ops): sent once the cascade is down
            CloseList("");
            CA.ComplyOrder();
            return;
    }
    if (iCode >= 7000 && iCode < 7100)
    {
        // Under 9 TEAM the line orders the commanded team; 7 SEARCH goes over the TEAM page's ticks (Q5).
        bLb = !m_bTeamPage && class'SmartTargetCascadeRows'.static.PathDigit(m_sPath, 0) == 9;
        bStay = (iCode >= 7010 && iCode < 7030) || iCode == 7050 || iCode == 7051;
        if (!bStay)
            CloseList("");
        m_X.iTicks = m_iTicks;
        class'SmartTargetTeamOrders'.static.Fire(CA, m_X, iCode, bZulu, bLb, sLabel);
        if (bStay)
        {
            FillCtx();
            m_sSig = Signature();
            ShowPath(m_sPath, P.Num[i]);
        }
        return;
    }
    CloseList("");
    log("[Cmd] refused: no route for code" @ iCode);
}

function bool PadInUse()
{
    local SmartTargetCA CA;

    CA = OrdersCA();
    return CA != None && CA.m_bPadHint;
}

state MenuDisplayed
{
    function bool KeyEvent(EInputKey eKey, EInputAction eAction, FLOAT fDelta)
    {
        local int k, iBit;

        if (Orphaned())
            ForgetPlayer();
        if (m_Player == None)
            return false;
        // A menu or the map came up over the page since its last tick: the page goes, the key is theirs.
        if (MenuOver() != "")
        {
            CloseList(MenuOver());
            return false;
        }
        if (eKey == IK_F24 || eKey == m_Player.GetKey("SmartRoseCancel"))
        {
            if (eAction == IST_Press)
                CloseList("cancel");
            return true;
        }
        if (eAction == IST_Axis)
        {
            if (eKey == IK_MouseX)
            {
                MoveCursor(fDelta, 0.0);
                return true;
            }
            if (eKey == IK_MouseY)
            {
                MoveCursor(0.0, -fDelta);   // the engine's mouse Y is up-positive; the screen's is down
                return true;
            }
            return false;
        }
        // Shift (the pad's L3 taps it): Fast for the next order, toggled.
        // The TEAM page has no Fast: there the Shift press is consumed and does nothing.
        if (eKey == IK_Shift)
        {
            // Only the press is the list's: a release goes on, so a Run or sprint bound to Shift is let go
            //.
            if (eAction != IST_Press)
                return false;
            if (!m_bTeamPage)
                ToggleFast();
            return true;
        }
        if (m_bTeamPage && (eKey == IK_F1 || eKey == IK_F2 || eKey == IK_F3 || eKey == IK_F4 || eKey == IK_Left || eKey == IK_Right))
        {
            // Only a key the page took the press of is the page's to the release: one held when
            // the page opened is let go in the game (F1 held for the full HUD: the console hides it on the release).
            switch (eKey)
            {
                case IK_F1: iBit = 1; break;
                case IK_F2: iBit = 2; break;
                case IK_F3: iBit = 4; break;
                case IK_F4: iBit = 8; break;
                case IK_Left: iBit = 16; break;
                default: iBit = 32;
            }
            if (eAction == IST_Release)
            {
                if ((m_iPageKeysDown & iBit) == 0)
                    return false;
                m_iPageKeysDown = m_iPageKeysDown & ~iBit;
                return true;
            }
            if (eAction != IST_Press)
                return (m_iPageKeysDown & iBit) != 0;
            m_iPageKeysDown = m_iPageKeysDown | iBit;
            if (eKey == IK_F1)
                ToggleChip(0);
            else if (eKey == IK_F2)
                ToggleChip(1);
            else if (eKey == IK_F3)
                ToggleChip(2);
            else if (eKey == IK_F4)
                ToggleChip(3);
            else if (eKey == IK_Left)
                MoveChip(-1);
            else
                MoveChip(1);
            return true;
        }
        k = int(eKey);   // IK_0..IK_9 are 48..57 (the key codes of the digits)
        if (k >= 48 && k <= 57)
        {
            // One press per key down/up pair: a repeat or a bounce before the release never fires into the
            // submenu the first press opened (Review Focus 1). Every release clears its bit and goes on.
            iBit = 1 << (k - 48);
            if (eAction == IST_Release)
            {
                m_iDigitsDown = m_iDigitsDown & ~iBit;
                return false;
            }
            if (eAction != IST_Press)
                return true;
            if ((m_iDigitsDown & iBit) != 0)
                return true;
            m_iDigitsDown = m_iDigitsDown | iBit;
            PickNumber(k - 48);
            return true;
        }
        if (eKey != IK_Backspace && eKey != IK_Escape && eKey != IK_Up && eKey != IK_Down && eKey != IK_Enter
            && eKey != IK_LeftMouse && eKey != IK_RightMouse && eKey != IK_MouseWheelUp && eKey != IK_MouseWheelDown)
            return false;
        // Releases (and anything but a press) go on: a button held when the list opened (fire, the pad's
        // RT) must be let go in the game too.
        if (eAction != IST_Press)
            return false;
        if (eKey == IK_Backspace)
            Back();
        else if (eKey == IK_Escape)
        {
            if (class'SmartTargetCascadeRows'.static.EscapeGoesBack(PadInUse(), Depth() > 0))
                Back();
            else
                CloseList("escape");
        }
        else if (eKey == IK_Up || eKey == IK_MouseWheelUp)
            Step(-1);
        else if (eKey == IK_Down || eKey == IK_MouseWheelDown)
            Step(1);
        else if (eKey == IK_Enter)
        {
            // On the TEAM page Enter (the pad's X) toggles the focused chip; lines go by digit, A or a click (Q17).
            if (m_bTeamPage)
                ToggleChip(m_iChip);
            else
                Activate(Depth(), m_iFocus, false);
        }
        else if (eKey == IK_LeftMouse || eKey == IK_RightMouse)
        {
            // A click with the cursor shown off the lines does nothing (a reflex click is no order).
            ClickAt(eKey == IK_RightMouse);
        }
        return true;
    }
}

//-----------------------------------------------------------------------------
// Measurement: the widest label of each column in the real fonts, then the layout class.
//-----------------------------------------------------------------------------

function Font LabelFont()  { return FontFor(22.0); }
function Font KeyFont()    { return FontFor(15.0); }
function Font HeadFont()   { return FontFor(17.0); }

// A line's label as drawn: caps, " >>" on a submenu.
function string Shown(SmartTargetCmdPage P, int i)
{
    local string s;

    s = Caps(P.Label[i]);
    if (P.IsSub[i] == 1)
        s = s $ " >>";
    return s;
}

// The width a team tag takes ("RED" in the key font, padded), and a row's tags stacked right to left.
function float TagW(Canvas C, string sWord)
{
    C.Font = KeyFont();
    return class'SmartTargetCascadeArt'.static.Width(C, sWord, true) + 2 * Px(7);
}

function float TagsW(Canvas C, int iTags)
{
    local int ti;
    local float W;

    for (ti = 0; ti < 3; ti++)
        if ((iTags & (1 << ti)) != 0)
            W += TagW(C, Caps(class'SmartTargetTeamRows'.static.TeamName(ti))) + Px(6);
    return W;
}

// The widest line of page P: label (the wider of normal and bold), plus its target and tags (labels only
// with bLabelsOnly: an LB third column, which draws no target).
function float NeedOf(Canvas C, SmartTargetCmdPage P, optional bool bLabelsOnly)
{
    local int i;
    local float W, fNeed;

    for (i = 0; i < P.Num.Length; i++)
    {
        C.Font = LabelFont();
        W = class'SmartTargetCascadeArt'.static.Width(C, Shown(P, i), true);
        if (P.Num[i] == 0)
            W = FMax(W, class'SmartTargetCascadeArt'.static.Width(C, "BACK", true));
        if (!bLabelsOnly && !Captioned(P, i) && (P.Target[i] != "" || (m_bTeamPage && class'SmartTargetTeamRows'.static.ShowsTarget(P.Code[i]))))
        {
            C.Font = KeyFont();
            // The TEAM page sizes for the worst case (its targets follow the ticks while it is up); an LB
            // line's own target (the commanded team, or the ticks under 7 SEARCH) is fixed for the open.
            if (m_bTeamPage)
                W += Px(16) + class'SmartTargetCascadeArt'.static.Width(C, "-> RED + GREEN + GOLD", false);
            else
                W += Px(16) + class'SmartTargetCascadeArt'.static.Width(C, P.Target[i], false);
        }
        if (m_bTeamPage && P.Code[i] >= 7010 && P.Code[i] < 7030)
            W += Px(16) + TagsW(C, 7);
        fNeed = FMax(fNeed, W);
    }
    return fNeed;
}

// The widest column 2 and 3 over every submenu the root can open (the geometry never jumps as columns open).
function MeasurePaths(Canvas C, bool bSmall, out float fNeed2, out float fNeed3)
{
    local SmartTargetCmdPage R, P, Q;
    local int i, j;
    local string s1, s2;

    R = Sc(0);
    P = Sc(1);
    Q = Sc(2);
    BuildAt("", bSmall, R);
    for (i = 0; i < R.Num.Length; i++)
    {
        if (R.IsSub[i] != 1)
            continue;
        s1 = string(R.Num[i]);
        BuildAt(s1, bSmall, P);
        fNeed2 = FMax(fNeed2, NeedOf(C, P));
        for (j = 0; j < P.Num.Length; j++)
        {
            if (P.IsSub[j] != 1)
                continue;
            s2 = s1 $ "." $ P.Num[j];
            BuildAt(s2, bSmall, Q);
            // An LB third column (under 9 TEAM: the commanded team's ROE, go codes, switch, snipers) is sized
            // by its labels: its target is the commanded team, which the header chip already names.
            fNeed3 = FMax(fNeed3, NeedOf(C, Q, !m_bTeamPage));
        }
    }
}

// The column at sPath of the page that is up.
function BuildAt(string sPath, bool bSmall, SmartTargetCmdPage P)
{
    m_X.iTicks = m_iTicks;
    if (m_bTeamPage)
        class'SmartTargetTeamRows'.static.Build(m_X, sPath, false, P);
    else
        class'SmartTargetCascadeRows'.static.Build(m_X, sPath, bSmall, P);
}

// The layout of the page that is up (or of the fit check's sample) at this canvas.
function MeasureLayout(Canvas C, SmartTargetCascadeLayout L)
{
    local float fNeed2, fNeed3;
    local SmartTargetCmdPage R;

    R = Sc(3);
    BuildAt("", false, R);
    L.fW = C.SizeX;
    L.fH = C.SizeY;
    L.bTeam = m_bTeamPage;
    L.bMeasured = true;
    L.fNeed1 = NeedOf(C, R);
    MeasurePaths(C, false, fNeed2, fNeed3);
    L.fNeed2 = fNeed2;
    L.fNeed3 = fNeed3;
    L.fCapLabel = class'SmartTargetCascadeLayout'.static.CapFor(LabelFont());
    L.fCapDigit = L.fCapLabel;
    L.fCapFoot = class'SmartTargetCascadeLayout'.static.CapFor(KeyFont());
    L.Solve();
    if (L.bSmall)
    {
        // Small mode: the short forms (never "Breach" dropped) set columns 2 and 3.
        fNeed2 = 0;
        fNeed3 = 0;
        MeasurePaths(C, true, fNeed2, fNeed3);
        L.fNeed2 = fNeed2;
        L.fNeed3 = fNeed3;
        L.Solve();
        L.bSmall = true;
    }
}

// The geometry of the page that is up: every submenu's rows are built and measured for it, more than a frame's
// time, so only when the columns were built anew or the canvas has another size.
function MeasureView(Canvas C)
{
    if (m_L == None)
        m_L = new(None) class'SmartTargetCascadeLayout';
    if (!m_bMeasured || m_L.fW != C.SizeX || m_L.fH != C.SizeY)
    {
        MeasureLayout(C, m_L);
        if (m_bSmall != m_L.bSmall)
        {
            m_bSmall = m_L.bSmall;
            Rebuild();
        }
        m_bMeasured = true;
    }
    if (!m_bLoggedGeom)
    {
        m_bLoggedGeom = true;
        log("[Cmd] cascade drawn size=" $ C.SizeX $ "x" $ C.SizeY @ "page=" $ PageWord() @ "small=" $ m_L.bSmall
            @ "x0=" $ m_L.X0 @ "y0=" $ m_L.Y0 @ "w1=" $ m_L.W1 @ "w2=" $ m_L.W2 @ "w3=" $ m_L.W3 @ "x2=" $ m_L.X2(m_L.bSmall)
            @ "x3=" $ m_L.X3(m_L.bSmall) @ "rows_top=" $ m_L.RowsTop @ "pitch=" $ m_L.Pitch @ "band_y=" $ m_L.BandY @ "right=" $ m_L.RightMax);
    }
}

function string PageWord()
{
    if (m_bTeamPage)
        return "team";
    return "lb";
}

function LoadArt()
{
    if (m_bArtTried)
        return;
    m_bArtTried = true;
    m_TexBox = Texture(DynamicLoadObject("Engine.WhiteSquareTexture", class'Texture', true));
    m_Font12 = Font(DynamicLoadObject("R6Font.Rainbow6_12pt", class'Font', true));
    m_Font14 = Font(DynamicLoadObject("R6Font.Rainbow6_14pt", class'Font', true));
    m_Font15 = Font(DynamicLoadObject("R6Font.Rainbow6_15pt", class'Font', true));
    m_Font17 = Font(DynamicLoadObject("R6Font.Rainbow6_17pt", class'Font', true));
    m_Font22 = Font(DynamicLoadObject("R6Font.Rainbow6_22pt", class'Font', true));
}

// The game font for a size designed at 1080 lines: the largest of 12/14/15/17/22 not above the
// scaled size, never under 12.
function Font FontFor(float fPx1080)
{
    local float f;

    f = fPx1080 * m_fScale;
    if (f >= 22.0 && m_Font22 != None) return m_Font22;
    if (f >= 17.0 && m_Font17 != None) return m_Font17;
    if (f >= 15.0 && m_Font15 != None) return m_Font15;
    if (f >= 14.0 && m_Font14 != None) return m_Font14;
    return m_Font12;
}

// A 1080-line length at this view height, whole px, at least 1.
function float Px(float f)
{
    return Max(1, int(f * m_fScale + 0.5));
}

function FillBox(Canvas C, float X, float Y, float W, float H, byte R, byte G, byte B, byte A)
{
    if (m_TexBox == None || W <= 0 || H <= 0)
        return;
    C.SetDrawColor(R, G, B, A);
    C.SetPos(int(X), int(Y));
    C.DrawTile(m_TexBox, W, H, 0, 0, 2, 2);
}


// Fills the dart polygon m_fDartX/Y (tip, corner, notch, corner) by scanlines, offset by (fOX, fOY).
function FillDart(Canvas C, float fOX, float fOY, byte R, byte G, byte B)
{
    local int i, j, n, y, y0, y1;
    local float XS[4], yc, t;

    y0 = int(FMin(FMin(m_fDartY[0], m_fDartY[1]), FMin(m_fDartY[2], m_fDartY[3])));
    y1 = int(FMax(FMax(m_fDartY[0], m_fDartY[1]), FMax(m_fDartY[2], m_fDartY[3]))) + 1;
    for (y = y0; y <= y1; y++)
    {
        yc = y + 0.5;
        n = 0;
        for (i = 0; i < 4; i++)
        {
            j = (i + 1) % 4;
            if ((m_fDartY[i] <= yc && yc < m_fDartY[j]) || (m_fDartY[j] <= yc && yc < m_fDartY[i]))
            {
                XS[n] = m_fDartX[i] + (yc - m_fDartY[i]) * (m_fDartX[j] - m_fDartX[i]) / (m_fDartY[j] - m_fDartY[i]);
                n++;
            }
        }
        // sort (at most 4)
        for (i = 0; i < n; i++)
            for (j = i + 1; j < n; j++)
                if (XS[j] < XS[i])
                {
                    t = XS[i];
                    XS[i] = XS[j];
                    XS[j] = t;
                }
        for (i = 0; i + 1 < n; i += 2)
            FillBox(C, int(XS[i] + fOX + 0.5), y + fOY, FMax(1.0, int(XS[i + 1] - XS[i] + 0.5)), 1, R, G, B, 255);
    }
}

// The cursor: a dart in the team colour with a dark outline, its tip at the hotspot, pointing up-left
// (its axis runs down-right at 55 deg below horizontal). Length 20 at 1080 lines, at least 12.
function DrawDart(Canvas C, Color Team)
{
    local float L, DX, DY, NX, NY;

    L = FMax(12.0, int(20.0 * m_fScale + 0.5));
    DX = 0.5736;   // cos 55
    DY = 0.8192;   // sin 55
    NX = -DY;
    NY = DX;
    m_fDartX[0] = m_fCX;                                   m_fDartY[0] = m_fCY;
    m_fDartX[1] = m_fCX + DX * L + NX * 0.30 * L;          m_fDartY[1] = m_fCY + DY * L + NY * 0.30 * L;
    m_fDartX[2] = m_fCX + DX * 0.72 * L;                   m_fDartY[2] = m_fCY + DY * 0.72 * L;
    m_fDartX[3] = m_fCX + DX * L - NX * 0.30 * L;          m_fDartY[3] = m_fCY + DY * L - NY * 0.30 * L;
    FillDart(C, -1, 0, 11, 15, 18);
    FillDart(C, 1, 0, 11, 15, 18);
    FillDart(C, 0, -1, 11, 15, 18);
    FillDart(C, 0, 1, 11, 15, 18);
    FillDart(C, 0, 0, Team.R, Team.G, Team.B);
}

//-----------------------------------------------------------------------------
// Drawing. One row
// grid for every column; the root anchored top left; submenus level with their parent row, moved up only
// past row 11; the bottom band at column 2's x. LB chrome is the team's colour; the TEAM page's is neutral.
//-----------------------------------------------------------------------------

const RGB_RED = 0xC41F09;
const RGB_GREEN = 0x3CC83C;
const RGB_GOLD = 0xD8A508;
const RGB_PLATE = 0x3A5560;
const RGB_EDGE = 0x5C5E5D;
const RGB_TEXT = 0xEEF1EE;
const RGB_MUTED = 0xC4CED2;
const RGB_INK = 0x0B0F12;
const RGB_WHITE = 0xFFFFFF;
const RGB_AMBER = 0xF2BE62;
const RGB_PATH = 0xB9C4C8;
const RGB_NEUTRAL = 0x8FA3AB;
const RGB_FOCUS_TEAM = 0xF2F4F2;
const A_PLATE = 199;          // 78 %
const A_SEP = 51;             // 20 %
const A_DIVIDER = 89;         // 35 %
const A_GREY = 135;           // 53 %

function Color Hex(int iRGB, optional byte A)
{
    if (A == 0)
        A = 255;
    return class'SmartTargetCascadeArt'.static.Hex(iRGB, A);
}

function int TeamRGB(int ti)
{
    switch (ti)
    {
        case 1: return RGB_GREEN;
        case 2: return RGB_GOLD;
    }
    return RGB_RED;
}

// The accent of this page: the commanded team's colour (LB), the neutral focus plate (TEAM).
function Color Accent()
{
    if (m_bTeamPage)
        return Hex(RGB_FOCUS_TEAM);
    return Hex(TeamRGB(m_X.iPlayerSlot));
}

// Ink on a fill: INK where it reaches 7:1, else white Bold (red, the recorded exception).
function Color InkOn(Color Fill, out byte bBold)
{
    if (class'SmartTargetCascadeLayout'.static.InkOnFill(Fill))
    {
        bBold = 0;
        return Hex(RGB_INK);
    }
    bBold = 1;
    return Hex(RGB_WHITE);
}

function bool RailView()
{
    return m_L != None && m_L.bSmall && Depth() > 0;
}

function float ColX(int k)
{
    if (k == 0)
        return m_L.X0;
    if (k == 1)
        return m_L.X2(RailView());
    return m_L.X3(RailView());
}

function float ColW(int k)
{
    if (k == 0)
    {
        if (RailView())
            return m_L.Rail;
        return m_L.W1;
    }
    if (k == 1)
        return m_L.W2;
    return m_L.W3;
}

// The grid row of digit n in column k: the root's digits are its rows; a submenu starts level with its parent.
function int RowOf(int k, int n)
{
    local int iParent;

    if (k == 0)
        return n;
    iParent = RowOf(k - 1, class'SmartTargetCascadeRows'.static.PathDigit(m_sPath, k - 1));
    return class'SmartTargetCascadeLayout'.static.SubStart(iParent, m_P[k].LastNum) + n - 1;
}

// A label cut with "..." to fit fSpace (a long mod label).
function string Fit(Canvas C, string s, float fSpace)
{
    local string t;
    local int n;

    if (class'SmartTargetCascadeArt'.static.Width(C, s, true) <= fSpace)
        return s;
    for (n = Len(s) - 1; n > 0; n--)
    {
        t = Left(s, n) $ "...";
        if (class'SmartTargetCascadeArt'.static.Width(C, t, true) <= fSpace)
            return t;
    }
    return "...";
}

function DrawColumn(Canvas C, int k)
{
    local SmartTargetCmdPage P;
    local int i, n, r;
    local float X, W, Y, BX, BY, TX, TW, TH, LX, fSpace, RX;
    local bool bActive, bRoot, bRail, bFocus, bPath, bGrey, bBack;
    local Color Acc, Ink, Col, Edge;
    local byte bBold, bInkBold;
    local string s;

    P = m_P[k];
    X = ColX(k);
    W = ColW(k);
    bActive = k == Depth();
    bRoot = k == 0;
    bRail = bRoot && RailView();
    Acc = Accent();
    Edge = Hex(RGB_EDGE);
    m_ColX[k] = X;
    m_ColW[k] = W;
    for (i = 0; i < P.Num.Length && i < 12; i++)
    {
        n = P.Num[i];
        r = RowOf(k, n);
        Y = m_L.RowTop(r);
        m_LineY[k * 12 + i] = Y;
        bFocus = bActive && i == m_iFocus;
        bPath = !bActive && n == class'SmartTargetCascadeRows'.static.PathDigit(m_sPath, k);
        bGrey = P.Grey[i] != "";
        bBack = bRoot && n == 0 && Depth() > 0;
        // The plate, the outer edges, the separator under the row.
        class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, W, m_L.RowH, Hex(RGB_PLATE), A_PLATE);
        class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X + W - m_L.Edge, Y, m_L.Edge, m_L.Pitch, Edge, 255);
        if (bRoot)
        {
            if (m_bTeamPage)
                Col = Hex(RGB_NEUTRAL);
            else
                Col = Acc;
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, m_L.Spine, m_L.Pitch, Col, 255);
        }
        else
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, m_L.Edge, m_L.Pitch, Edge, 255);
        class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y + m_L.RowH, W, m_L.Sep, Hex(RGB_TEXT), A_SEP);
        // The bars: the focus (accent) and the path (the parent of the open submenu).
        if (bFocus && !bGrey && !bRail)
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X + m_L.Inner(bRoot), Y, W - m_L.Inner(bRoot) - m_L.Edge, m_L.RowH, Acc, 255);
        else if (bPath && !bRail)
        {
            Col = Hex(RGB_PATH);
            if (m_bTeamPage)
                Col = Hex(RGB_NEUTRAL);
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X + m_L.Inner(bRoot), Y, W - m_L.Inner(bRoot) - m_L.Edge, m_L.RowH, Col, 255);
        }
        else if (bFocus && bGrey)
            class'SmartTargetCascadeArt'.static.Outline(C, m_TexBox, X + m_L.Inner(bRoot) + 1, Y + 1, W - m_L.Inner(bRoot) - m_L.Edge - 2, m_L.RowH - 2, Hex(RGB_TEXT), 255, m_L.Ring);
        // The key box and its digit.
        BX = X + m_L.Inner(bRoot) + m_L.PadL;
        BY = Y + ((m_L.RowH - m_L.Box) / 2);
        bBold = 0;
        if (bGrey)
        {
            class'SmartTargetCascadeArt'.static.Outline(C, m_TexBox, BX, BY, m_L.Box, m_L.Box, Hex(RGB_TEXT), A_GREY, m_L.Ring);
            Col = Hex(RGB_TEXT, A_GREY);
        }
        else if (bFocus || bPath)
        {
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, BX, BY, m_L.Box, m_L.Box, Hex(RGB_INK), 255);
            if (bPath)
                Col = Hex(RGB_TEXT);
            else if (!m_bTeamPage && m_X.iPlayerSlot == 0)
            {
                Col = Hex(RGB_WHITE);
                bBold = 1;
            }
            else
                Col = Acc;
        }
        else if (!bActive && !bBack)
        {
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, BX, BY, m_L.Box, m_L.Box, Hex(RGB_NEUTRAL), 255);
            Col = Hex(RGB_INK);
        }
        else
        {
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, BX, BY, m_L.Box, m_L.Box, Acc, 255);
            Col = InkOn(Acc, bBold);
        }
        C.Font = LabelFont();
        if (bBack && bRail)
            class'SmartTargetCascadeArt'.static.Chevron(C, m_TexBox, BX + m_L.Box * 0.35, BY + m_L.Box * 0.25, m_L.Box * 0.3, m_L.Box * 0.5, Col, FMax(1, m_L.Ring));
        else
        {
            C.StrLen(string(n), TW, TH);
            class'SmartTargetCascadeArt'.static.Text(C, string(n), BX + int((m_L.Box - TW) / 2), BY + int((m_L.Box - TH) / 2), Col, bBold == 1);
        }
        if (bRail)
            continue;
        // The label (and the TEAM page's target and tags).
        LX = m_L.LabelX(X, bRoot);
        fSpace = m_L.LabelSpace(W, bRoot);
        RX = X + W - m_L.Edge - m_L.PadR;
        if ((P.Target[i] != "" || P.Tags[i] != 0) && (m_bTeamPage || k < 2))
            fSpace -= DrawExtras(C, P, i, RX, Y, bFocus, bGrey);
        bInkBold = 0;
        if (bGrey)
            Col = Hex(RGB_TEXT, A_GREY);
        else if (bFocus)
            Col = InkOn(Acc, bInkBold);
        else if (bPath)
            Col = Hex(RGB_INK);
        else
            Col = Hex(RGB_TEXT);
        s = Shown(P, i);
        if (bBack)
            s = "BACK";
        C.Font = LabelFont();
        s = Fit(C, s, fSpace);
        C.StrLen(s, TW, TH);
        class'SmartTargetCascadeArt'.static.Text(C, s, LX, Y + int((m_L.RowH - TH) / 2), Col, bInkBold == 1);
    }
    m_ColLines[k] = Min(P.Num.Length, 12);
}

// The TEAM page's target ("-> RED + GREEN", the key font, right-aligned) and ROE / speed tags. Returns
// the width they take from the label space.
// A TEAM page ROE / speed line: its target is the caption above the column,
// so the line carries only its tags.
function bool Captioned(SmartTargetCmdPage P, int i)
{
    return m_bTeamPage && P.Code[i] >= 7010 && P.Code[i] < 7030;
}

function float DrawExtras(Canvas C, SmartTargetCmdPage P, int i, float RX, float Y, bool bFocus, bool bGrey)
{
    local float W, TW, TH, X, TagTW;
    local int ti;
    local Color Col, Fill, Ink;
    local byte bBold;
    local string s;

    C.Font = KeyFont();
    if (P.Target[i] != "" && !Captioned(P, i))
    {
        s = Mid(P.Target[i], 3);
        if (bGrey)
            Col = Hex(RGB_TEXT, A_GREY);
        else if (bFocus)
            Col = Hex(RGB_INK);
        else
            Col = Hex(RGB_MUTED);
        C.StrLen(s, TW, TH);
        X = RX - TW;
        class'SmartTargetCascadeArt'.static.Text(C, s, X, Y + int((m_L.RowH - TH) / 2), Col, false);
        class'SmartTargetCascadeArt'.static.Arrow(C, m_TexBox, X - Px(4) - TH, Y + int((m_L.RowH - TH) / 2), TH, TH, Col, 1);
        W = TW + Px(4) + TH + Px(16);
    }
    for (ti = 2; ti >= 0; ti--)
    {
        if ((P.Tags[i] & (1 << ti)) == 0)
            continue;
        s = Caps(class'SmartTargetTeamRows'.static.TeamName(ti));
        TW = TagW(C, s);
        X = RX - W - TW;
        Fill = Hex(TeamRGB(ti));
        class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y + ((m_L.RowH - m_L.Box) / 2), TW, m_L.Box, Fill, 255);
        Ink = InkOn(Fill, bBold);
        C.StrLen(s, TagTW, TH);
        class'SmartTargetCascadeArt'.static.Text(C, s, X + Px(7), Y + int((m_L.RowH - TH) / 2), Ink, bBold == 1);
        W += TagW(C, s) + Px(6);
    }
    return W;
}

// The LB header above the root: the team chip, the context (the open path on the 480 rail), FAST.
function DrawHeader(Canvas C)
{
    local float X, Y, W, TW, TH, CW, fTrack;
    local Color Acc, Ink;
    local byte bBold;
    local string sCtx;

    Acc = Accent();
    X = m_L.X0;
    Y = m_L.Y0;
    fTrack = 2;
    if (m_L.bSmall)
        fTrack = 1;
    C.Font = HeadFont();
    if (RailView())
        sCtx = class'SmartTargetCascadeRows'.static.HeaderPath(m_X, m_sPath, Sc(0));
    else
    {
        sCtx = class'SmartTargetCascadeRows'.static.Context(m_X);
        if (m_X.iCtx == 1 && m_X.bLocked)
            sCtx = sCtx $ class'SmartTargetCascadeRows'.static.Dot() $ "LOCKED";
    }
    CW = class'SmartTargetCascadeArt'.static.Width(C, m_X.sTeam, true, fTrack) + 2 * m_L.ChipPX;
    W = m_L.Spine + m_L.PadL + CW + m_L.PadL + class'SmartTargetCascadeArt'.static.Width(C, sCtx, false, fTrack) + m_L.PadR;
    if (m_bFast)
        W += m_L.PadL + class'SmartTargetCascadeArt'.static.Width(C, "FAST", false) + 2 * m_L.ChipPX;
    W = FMax(W, ColW(0));
    m_HeadW = W;
    class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, W, m_L.RowH, Hex(RGB_PLATE), A_PLATE);
    class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, m_L.Spine, m_L.RowH, Acc, 255);
    class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X + m_L.Spine + m_L.PadL, Y + m_L.ChipPY, CW, m_L.RowH - 2 * m_L.ChipPY, Acc, 255);
    Ink = InkOn(Acc, bBold);
    C.StrLen("A", TW, TH);
    class'SmartTargetCascadeArt'.static.Text(C, m_X.sTeam, X + m_L.Spine + m_L.PadL + m_L.ChipPX, Y + int((m_L.RowH - TH) / 2), Ink, bBold == 1, fTrack);
    class'SmartTargetCascadeArt'.static.Text(C, sCtx, X + m_L.Spine + m_L.PadL + CW + m_L.PadL, Y + int((m_L.RowH - TH) / 2), Hex(RGB_TEXT), false, fTrack);
    if (m_bFast)
    {
        C.StrLen("FAST", TW, TH);
        class'SmartTargetCascadeArt'.static.Outline(C, m_TexBox, X + W - m_L.PadR - TW - 2 * m_L.ChipPX, Y + m_L.ChipPY, TW + 2 * m_L.ChipPX, m_L.RowH - 2 * m_L.ChipPY, Hex(RGB_TEXT), 255, m_L.Ring);
        class'SmartTargetCascadeArt'.static.Text(C, "FAST", X + W - m_L.PadR - TW - m_L.ChipPX, Y + int((m_L.RowH - TH) / 2), Hex(RGB_TEXT), false);
    }
}

// The bottom band at column 2's x: the default box (TAP [key] | order), or the focused grey line's reason
// in amber; the footer plate under it.
function DrawBand(Canvas C)
{
    local float X, Y, W, TW, TH, KX, KW, LX;
    local Color Acc, Ink;
    local byte bBold;
    local string sKey, sLabel, sFoot;
    local SmartTargetCmdPage P;

    Acc = Accent();
    X = m_L.X2(RailView());
    Y = m_L.BandY;
    W = FMax(m_L.W2, Px(390));
    if (m_L.W2 > 0)
        W = m_L.W2;
    m_BandX0 = X;
    m_BandX1 = X + W;
    m_BandY0 = Y;
    class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, W, m_L.RowH, Hex(RGB_PLATE), A_PLATE);
    class'SmartTargetCascadeArt'.static.Outline(C, m_TexBox, X, Y, W, m_L.RowH, Hex(RGB_EDGE), 255, m_L.Edge);
    P = Deepest();
    C.Font = KeyFont();
    C.StrLen("TAP", TW, TH);
    KX = X + m_L.Edge + m_L.PadL + TW + m_L.TapGap;
    if (BandReason(P) != "")
    {
        // Reason mode: "!" and the reason, mixed case, in amber; no box, no key.
        C.Font = LabelFont();
        C.StrLen("!", TW, TH);
        class'SmartTargetCascadeArt'.static.Text(C, "!", X + m_L.Edge + m_L.PadL + int((KX - X - m_L.Edge - m_L.PadL - TW) / 2), Y + int((m_L.RowH - TH) / 2), Hex(RGB_AMBER), true);
        LX = KX + m_L.Box + m_L.BoxGap;
        class'SmartTargetCascadeArt'.static.Text(C, BandReason(P), LX, Y + int((m_L.RowH - TH) / 2), Hex(RGB_AMBER), false);
    }
    else
    {
        class'SmartTargetCascadeArt'.static.Text(C, "TAP", X + m_L.Edge + m_L.PadL, Y + int((m_L.RowH - TH) / 2), Hex(RGB_MUTED), false);
        if (m_bTeamPage)
        {
            sKey = "=";
            if (PadInUse())
                sKey = "RB";
            sLabel = "ZULU";
        }
        else
        {
            sKey = "F5";
            if (PadInUse())
                sKey = "LB";
            sLabel = Caps(class'SmartTargetCascadeRows'.static.DefaultLabel(m_X));
        }
        C.StrLen(sKey, TW, TH);
        KW = FMax(m_L.Box, TW + 2 * m_L.ChipPX);
        class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, KX, Y + ((m_L.RowH - m_L.Box) / 2), KW, m_L.Box, Acc, 255);
        if (!m_bLoggedBand)
        {
            m_bLoggedBand = true;
            log("[Cmd] cascade band key=" $ int(KX) $ "," $ int(Y + ((m_L.RowH - m_L.Box) / 2)) $ "," $ int(KW) $ "," $ m_L.Box
                @ "box=" $ int(X) $ "," $ int(Y) $ "," $ int(W) $ "," $ m_L.RowH @ "rowh=" $ m_L.RowH @ "edge=" $ m_L.Edge
                @ "padl=" $ m_L.PadL @ "keybox=" $ m_L.Box @ "spine=" $ m_L.Spine);
        }
        Ink = InkOn(Acc, bBold);
        class'SmartTargetCascadeArt'.static.Text(C, sKey, KX + int((KW - TW) / 2), Y + int((m_L.RowH - TH) / 2), Ink, bBold == 1);
        LX = KX + KW + m_L.BoxGap;
        class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, KX + KW + (m_L.BoxGap / 2), Y + Px(6), 1, m_L.RowH - 2 * Px(6), Hex(RGB_TEXT), A_DIVIDER);
        C.Font = LabelFont();
        C.StrLen(sLabel, TW, TH);
        class'SmartTargetCascadeArt'.static.Text(C, sLabel, LX, Y + int((m_L.RowH - TH) / 2), Hex(RGB_TEXT), false);
    }
    // The footer plate, directly under the default box.
    Y += m_L.RowH + Px(4);
    sFoot = FooterText();
    C.Font = KeyFont();
    C.StrLen(sFoot, TW, TH);
    class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, TW + 2 * m_L.FootPX, m_L.FootH, Hex(RGB_PLATE), A_PLATE);
    class'SmartTargetCascadeArt'.static.Text(C, sFoot, X + m_L.FootPX, Y + int((m_L.FootH - TH) / 2), Hex(RGB_MUTED), false);
    m_BandX1 = FMax(m_BandX1, X + TW + 2 * m_L.FootPX);
    m_BandY1 = Y + m_L.FootH;
}

function string FooterText()
{
    local string sDot;

    sDot = class'SmartTargetCascadeRows'.static.Dot();
    if (m_bTeamPage)
    {
        if (PadInUse())
            return "D-pad Team" $ sDot $ "X Toggle" $ sDot $ "A Select" $ sDot $ "B Close";
        return "F1-F3 Team" $ sDot $ "F4 All" $ sDot $ "Esc close";
    }
    return class'SmartTargetCascadeRows'.static.Footer(PadInUse(), Depth() > 0, m_L.bSmall, sDot);
}

// The line under (x, y): its column and index, false when none (the deepest column wins where columns overlap).
function bool HitLine(float x, float y, out int k, out int i)
{
    for (k = Depth(); k >= 0; k--)
    {
        if (x < m_ColX[k] || x >= m_ColX[k] + m_ColW[k])
            continue;
        for (i = 0; i < m_ColLines[k]; i++)
            if (y >= m_LineY[k * 12 + i] && y < m_LineY[k * 12 + i] + m_L.RowH)
                return true;
    }
    return false;
}

function DrawCascade(Canvas C)
{
    local int k;

    MeasureView(C);
    if (!m_bTeamPage)
        DrawHeader(C);
    else
        DrawChips(C);
    for (k = 0; k <= Depth() && k < 3; k++)
        DrawColumn(C, k);
    DrawBand(C);
    if (m_bTeamPage && Depth() > 0)
        DrawCaption(C);
}


// The fit check, once per open with the test aid SmartTargetCA.bFitCheck (it takes many times a frame's time, so never
// in play): over every self-test context and every path with a third
// column at this canvas, every label fits its label space, and every column-2 label on a row under
// column 3 ends left of it. Logs `[Cmd] cascade fit ...` and one `[Cmd] cascade overlap ...` per failing label.
function FitCheck(Canvas C)
{
    local SmartTargetCmdCtx Keep, X;
    local SmartTargetCmdPage R, P2, P3;
    local SmartTargetCascadeLayout Save;
    local string sName, sWorst, s1, s2;
    local int iS, i, j, l, nViews, r0, r1, rr, iPar2;
    local float fGap, fWorst, fRight;
    local bool bWasTeam;
    local int iOk;

    if (m_bTeamPage)
        return;
    Keep = m_X;
    Save = m_L;
    bWasTeam = m_bTeamPage;
    fWorst = 100000;
    iOk = 1;
    R = Sc(4);
    P2 = Sc(5);
    P3 = Sc(6);
    if (m_LFit == None)
        m_LFit = new(None) class'SmartTargetCascadeLayout';
    for (iS = 0; iS < class'SmartTargetCascadeRows'.static.SampleCount(); iS++)
    {
        X = class'SmartTargetCascadeRows'.static.Sample(iS, sName);
        if (X == None)
            continue;
        m_X = X;
        m_L = m_LFit;
        MeasureLayout(C, m_L);
        BuildAt("", m_L.bSmall, R);
        C.Font = LabelFont();
        for (i = 0; i < R.Num.Length; i++)
            CheckLabel(C, Shown(R, i), m_L.LabelSpace(m_L.W1, true), 1, fWorst, sWorst, iOk);
        for (i = 0; i < R.Num.Length; i++)
        {
            if (R.IsSub[i] != 1)
                continue;
            s1 = string(R.Num[i]);
            BuildAt(s1, m_L.bSmall, P2);
            C.Font = LabelFont();
            for (j = 0; j < P2.Num.Length; j++)
                CheckLabel(C, Shown(P2, j), m_L.LabelSpace(m_L.W2, false), 2, fWorst, sWorst, iOk);
            for (j = 0; j < P2.Num.Length; j++)
            {
                if (P2.IsSub[j] != 1)
                    continue;
                s2 = s1 $ "." $ P2.Num[j];
                BuildAt(s2, m_L.bSmall, P3);
                nViews++;
                C.Font = LabelFont();
                for (l = 0; l < P3.Num.Length; l++)
                    CheckLabel(C, Shown(P3, l), m_L.LabelSpace(m_L.W3, false), 3, fWorst, sWorst, iOk);
                // Column 3's rows; column-2 labels on them must end left of it.
                iPar2 = class'SmartTargetCascadeLayout'.static.SubStart(R.Num[i], P2.LastNum) + P2.Num[j] - 1;
                r0 = class'SmartTargetCascadeLayout'.static.SubStart(iPar2, P3.LastNum);
                r1 = r0 + P3.LastNum - 1;
                for (l = 0; l < P2.Num.Length; l++)
                {
                    rr = class'SmartTargetCascadeLayout'.static.SubStart(R.Num[i], P2.LastNum) + P2.Num[l] - 1;
                    if (rr < r0 || rr > r1 || l == j)
                        continue;
                    fRight = m_L.LabelX(m_L.X2(m_L.bSmall), false) + class'SmartTargetCascadeArt'.static.Width(C, Shown(P2, l), true);
                    fGap = m_L.X3(m_L.bSmall) - fRight;
                    if (fGap < fWorst)
                    {
                        fWorst = fGap;
                        sWorst = Shown(P2, l);
                    }
                    if (!m_L.Clears(fRight, m_L.bSmall))
                    {
                        iOk = 0;
                        log("[Cmd] cascade overlap label=" $ Shown(P2, l) @ "col=2 right=" $ int(fRight) @ "limit=" $ m_L.X3(m_L.bSmall));
                    }
                }
            }
        }
    }
    m_X = Keep;
    m_L = Save;
    m_bTeamPage = bWasTeam;
    if (OrdersCA() != None)
        OrdersCA().CaptionFit(C);
    log("[Cmd] cascade fit size=" $ C.SizeX $ "x" $ C.SizeY @ "views=" $ nViews @ "worst=" $ class'SmartTargetBreach'.static.Underscore(sWorst)
        @ "gap=" $ int(fWorst) @ "ok=" $ (iOk == 1));
}

function CheckLabel(Canvas C, string s, float fSpace, int iCol, out float fWorst, out string sWorst, out int iOk)
{
    local float W;

    W = class'SmartTargetCascadeArt'.static.Width(C, s, true);
    if (fSpace - W < fWorst)
    {
        fWorst = fSpace - W;
        sWorst = s;
    }
    if (W > fSpace)
    {
        iOk = 0;
        log("[Cmd] cascade overlap label=" $ s @ "col=" $ iCol @ "right=" $ int(W) @ "limit=" $ int(fSpace));
    }
}

//-----------------------------------------------------------------------------
// The TEAM page's own parts: the chip bar in the header band and the caption strip of a
// submenu column. Team colour only on the chips and the ROE / speed tags.
//-----------------------------------------------------------------------------

// The chip bar: RED <ROE> · GREEN <ROE> · GOLD <ROE> · ALL (· SEL n while operators are selected). Ticked:
// team fill, a tick and the team ink; unticked: a team outline; greyed: a greyed outline, no tick; ALL is
// neutral; the focused chip has a TEXT underline.
function DrawChips(Canvas C)
{
    local int i, n, iFocus;
    local float X, Y, H, W, TW, TH, TickS, fTrack;
    local Color Fill, Ink, Col;
    local byte bBold;
    local string s, sChips;

    iFocus = -1;
    if (m_iFocus >= 0 && m_iFocus < Deepest().Num.Length)
        iFocus = Deepest().Code[m_iFocus];
    class'SmartTargetTeamRows'.static.Chips(m_X, iFocus);
    X = m_L.X0;
    Y = m_L.Y0;
    H = m_L.RowH;
    fTrack = 1;
    C.Font = KeyFont();
    C.StrLen("A", TW, TH);
    TickS = TH;
    class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, FMax(m_L.W1, m_HeadW), H, Hex(RGB_PLATE), A_PLATE);
    X += m_L.Spine + m_L.PadL;
    n = 4;
    if (m_X.ChipState[4] != 3)
        n = 5;
    for (i = 0; i < n; i++)
    {
        s = m_X.ChipText[i];
        W = class'SmartTargetCascadeArt'.static.Width(C, s, true, fTrack) + TickS + Px(6) + 2 * Px(10);
        m_ChipX[i] = X;
        m_ChipW[i] = W;
        if (i < 3)
            Fill = Hex(TeamRGB(i));
        else
            Fill = Hex(RGB_TEXT);
        if (m_X.ChipState[i] == 1)
        {
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y + Px(4), W, H - 2 * Px(4), Fill, 255);
            Ink = InkOn(Fill, bBold);
            class'SmartTargetCascadeArt'.static.Tick(C, m_TexBox, X + Px(10), Y + int((H - TickS) / 2), TickS, Ink, FMax(1, m_L.Ring));
            class'SmartTargetCascadeArt'.static.Text(C, s, X + Px(10) + TickS + Px(6), Y + int((H - TH) / 2), Ink, bBold == 1, fTrack);
        }
        else if (m_X.ChipState[i] == 2)
        {
            Col = Hex(RGB_TEXT, A_GREY);
            class'SmartTargetCascadeArt'.static.Outline(C, m_TexBox, X, Y + Px(4), W, H - 2 * Px(4), Col, A_GREY, m_L.Ring);
            class'SmartTargetCascadeArt'.static.Text(C, s, X + Px(10) + TickS + Px(6), Y + int((H - TH) / 2), Col, false, fTrack);
        }
        else
        {
            class'SmartTargetCascadeArt'.static.Outline(C, m_TexBox, X, Y + Px(4), W, H - 2 * Px(4), Fill, 255, m_L.Ring);
            class'SmartTargetCascadeArt'.static.Text(C, s, X + Px(10) + TickS + Px(6), Y + int((H - TH) / 2), Hex(RGB_TEXT), false, fTrack);
        }
        if (i == m_iChip)
            class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y + H - Px(4) + 1, W, m_L.Ring, Hex(RGB_TEXT), 255);
        if (sChips != "")
            sChips = sChips $ ";";
        sChips = sChips $ int(X) $ "," $ int(Y + Px(4)) $ "," $ int(W) $ "," $ int(H - 2 * Px(4));
        X += W + Px(8);
    }
    m_HeadW = X - m_L.X0;
    m_ChipN = n;
    m_ChipY = Y;
    if (!m_bLoggedTeam)
    {
        m_bLoggedTeam = true;
        log("[Cmd] team drawn size=" $ C.SizeX $ "x" $ C.SizeY @ "chips=" $ sChips @ "caption=" $ CaptionText());
        for (i = 0; i < 3; i++)
        {
            Fill = Hex(TeamRGB(i));
            log("[Cmd] team chip" @ i @ "rgb=" $ Fill.R $ "," $ Fill.G $ "," $ Fill.B);
        }
    }
}

// The chip under (x, y), -1 none.
function int HitChip(float x, float y)
{
    local int i;

    if (!m_bTeamPage || y < m_ChipY || y >= m_ChipY + m_L.RowH)
        return -1;
    for (i = 0; i < m_ChipN; i++)
        if (x >= m_ChipX[i] && x < m_ChipX[i] + m_ChipW[i])
            return i;
    return -1;
}

// The caption strip of the open submenu column (x, y, w, h), "" with none.
function string CaptionText()
{
    local int k;
    local float Y;

    k = Depth();
    if (k == 0)
        return "none";
    Y = m_L.CaptionY(RowOf(k, 1), m_P[k].LastNum);
    return int(ColX(k)) $ "," $ int(Y) $ "," $ int(ColW(k)) $ "," $ m_L.FootH;
}

// Under the open submenu: "-> RED + GREEN", the line's targets, right-aligned in MUTED; above the column
// when under it would reach the band.
function DrawCaption(Canvas C)
{
    local int k;
    local float X, Y, W, TW, TH;
    local string s;

    k = Depth();
    X = ColX(k);
    W = ColW(k);
    Y = m_L.CaptionY(RowOf(k, 1), m_P[k].LastNum);
    s = class'SmartTargetTeamRows'.static.TargetText(m_X, class'SmartTargetTeamRows'.static.Set(m_X, false));
    class'SmartTargetCascadeArt'.static.Fill(C, m_TexBox, X, Y, W, m_L.FootH, Hex(RGB_PLATE), A_PLATE);
    C.Font = KeyFont();
    C.StrLen(s, TW, TH);
    class'SmartTargetCascadeArt'.static.Text(C, s, X + W - m_L.Edge - m_L.PadR - TW, Y + int((m_L.FootH - TH) / 2), Hex(RGB_MUTED), false);
    if (!m_bLoggedCaption)
    {
        m_bLoggedCaption = true;
        log("[Cmd] team caption=" $ CaptionText() @ "column=" $ int(X) $ "," $ m_L.RowTop(RowOf(k, 1)));
    }
}

function PostRender(Canvas C)
{
    local float fClipX, fClipY;
    local Color Team;

    if (Orphaned())
        ForgetPlayer();
    CheckContact();   // under fire the cascade closes, as the roses do
    if (!bVisible || m_Player == None || m_Player.m_TeamManager == None || m_X == None)
        return;
    LoadArt();
    C.UseVirtualSize(false);
    C.OrgX = 0;
    C.OrgY = 0;
    // Text clips to ClipX/ClipY, which stay at the game's virtual 800x600: open them while the cascade draws.
    fClipX = C.ClipX;
    fClipY = C.ClipY;
    C.ClipX = C.SizeX;
    C.ClipY = C.SizeY;
    C.Style = 5;   // STY_Alpha
    m_fScale = C.SizeY / 1080.0;
    DrawCascade(C);
    if (!m_bFitChecked && OrdersCA() != None && OrdersCA().bFitCheck)
    {
        m_bFitChecked = true;
        FitCheck(C);
    }
    if (m_bCursor)
    {
        Team = Accent();
        DrawDart(C, Team);
    }
    C.ClipX = fClipX;
    C.ClipY = fClipY;
}

defaultproperties
{
    m_ActionKey="SmartCmdListUnbound"
    m_iFocus=-1
    m_fScale=1.0
    m_iTicks=7
}
