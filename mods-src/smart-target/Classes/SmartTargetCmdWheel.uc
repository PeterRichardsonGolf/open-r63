//=============================================================================
// SmartTargetCmdWheel: the 8-way command wheel (modern commands, phase 1: the door context). It
// has no key of its own. SmartTargetCA opens it when the team key is held on a door and hands it
// the key's release, so the stock team rose keeps every other target.
//
//   Pointer   mouse travel (the pad's flicks arrive as mouse travel) moves a virtual pointer from
//             the hub; SmartTargetWheelRules picks the sector (8 x 45 deg, clockwise from up).
//   Release   fires the focused entry, or opens its submenu (the wheel stays open); nothing focused
//             cancels. In a submenu, release on the hub goes back.
//   Clicks    left: as a release; right: the same order queued on Zulu (the stock rose's right
//             click, and the pad's RB in the team rose).
//   Cancel    the alias "SmartRoseCancel" closes it with no order.
//
// Entries come from SmartTargetCmdEntries; geometry from SmartTargetWheelLayout; art from
// SmartTargetWheelArt (draft look).
// Every open, focus, order, cancel and refusal logs one [Cmd] line (docs/devenv.md).
//=============================================================================
class SmartTargetCmdWheel extends SmartTargetRoseBase;

var R6IORotatingDoor m_Door;
var R6CircumstantialActionQuery m_Q;
var bool  m_bDoorOpen;
var int   m_iGear;
var float m_fPX, m_fPY;       // the virtual pointer, px at 1080 lines, Y down
var int   m_iFocus;           // focused sector, -1 none
var int   m_iSub;             // -1 the top ring, else the sector whose submenu is open
var bool  m_bLoggedDraw;

var Texture m_TexSeg[3], m_TexSegF[3], m_TexDart[3], m_TexDisc, m_TexRing, m_TexBox;
var bool  m_bArtTried;
var Font  m_FontL, m_FontS;

//-----------------------------------------------------------------------------
// Opening and closing
//-----------------------------------------------------------------------------

function SmartTargetCA OrdersCA()
{
    if (m_Player == None)
        return None;
    return SmartTargetCA(m_Player.m_InteractionCA);
}

function OpenAt(R6IORotatingDoor D, R6CircumstantialActionQuery Q)
{
    if (m_Player == None || D == None || Q == None || bVisible)
        return;
    m_Door = D;
    m_Q = Q;
    m_bDoorOpen = !D.m_bIsDoorClosed;
    m_iGear = TeamGear();
    m_fPX = 0.0;
    m_fPY = 0.0;
    m_iFocus = -1;
    m_iSub = -1;
    DisplayMenu(true);
    log("[Cmd] wheel open door=" $ D.Name @ "closed=" $ !m_bDoorOpen @ "gear=" $ m_iGear @ "labels=" $ class'SmartTargetCmdEntries'.static.Row(m_bDoorOpen, m_iGear, 0, 7));
}

// The base rose closes when none of its four stock items exists; the wheel's entries are its own.
function bool AnyEntry()
{
    local int i;

    for (i = 0; i < 8; i++)
        if (TopLabel(i) != "")
            return true;
    return false;
}

// Every tick while open:
// - death, a pause (a menu) or spectating closes the wheel, so a later release sends nothing;
// - a door that changed state relabels the wheel to the live door's orders, dropping focus.
function Tick(float Delta)
{
    Super.Tick(Delta);
    if (!bVisible || m_Player == None)
        return;
    if (m_Player.m_pawn == None || !m_Player.m_pawn.IsAlive())
    {
        CloseWheel("closed: dead");
        return;
    }
    if (m_Player.Level.Pauser != None)
    {
        CloseWheel("closed: paused");
        return;
    }
    if (m_Player.bOnlySpectator)
    {
        CloseWheel("closed: spectator");
        return;
    }
    if (m_Door != None && m_Door.m_bIsDoorClosed == m_bDoorOpen)
    {
        m_bDoorOpen = !m_Door.m_bIsDoorClosed;
        m_iFocus = -1;
        m_iSub = -1;
        m_fPX = 0.0;
        m_fPY = 0.0;
        log("[Cmd] wheel relabel door=" $ m_Door.Name @ "closed=" $ !m_bDoorOpen @ "labels=" $ class'SmartTargetCmdEntries'.static.Row(m_bDoorOpen, m_iGear, 0, 7));
    }
}

function SetMenuChoice(int iChoice)
{
    m_iCurrentMnuChoice = -1;
}

function CloseWheel(string sHow)
{
    if (!bVisible)
        return;
    DisplayMenu(false);
    if (sHow != "")
        log("[Cmd] wheel" @ sHow);
}

//-----------------------------------------------------------------------------
// Entries
//-----------------------------------------------------------------------------

function string RoeText()
{
    if (m_Player == None)
        return "";
    return class'SmartTargetAdv'.static.RoeText(m_Player);
}

// The label shown for top-ring sector i ("" when empty).
function string TopLabel(int i)
{
    local string L;

    L = class'SmartTargetCmdEntries'.static.DoorSector(i, m_bDoorOpen, m_iGear);
    if (i == 7 && L != "")
        L = class'SmartTargetCmdEntries'.static.RoeLabel(RoeText());
    return L;
}

function int SubCount(int i)
{
    return class'SmartTargetCmdEntries'.static.DoorSubCount(i, m_bDoorOpen, m_iGear);
}

// Submenu entries take the stock rose's sub-positions: the k-th carried grenade sits at the
// direction of its type (Frag up, Gas right, Flash down, Smoke left).
function int SubAt(int iSector)
{
    local int k, Id;

    for (k = 0; k < SubCount(m_iSub); k++)
    {
        Id = class'SmartTargetCmdEntries'.static.DoorSubAction(m_iSub, k, m_bDoorOpen, m_iGear);
        if ((Id - 9) * 2 == iSector)
            return k;
    }
    return -1;
}

// The label at sector i of the ring now shown.
function string LabelAt(int i)
{
    local int k;

    if (m_iSub < 0)
        return TopLabel(i);
    k = SubAt(i);
    if (k < 0)
        return "";
    return class'SmartTargetCmdEntries'.static.DoorSub(m_iSub, k, m_bDoorOpen, m_iGear);
}

function bool HasSubAt(int i)
{
    return m_iSub < 0 && SubCount(i) >= 2;
}

//-----------------------------------------------------------------------------
// Pointing and firing
//-----------------------------------------------------------------------------

function MovePointer(float fDX, float fDY)
{
    local int iNew;

    m_fPX += fDX;
    m_fPY += fDY;
    class'SmartTargetWheelRules'.static.ClampPointer(m_fPX, m_fPY);
    iNew = class'SmartTargetWheelRules'.static.SectorAt(m_fPX, m_fPY, m_iFocus);
    if (iNew >= 0 && LabelAt(iNew) == "")
        iNew = -1;
    if (iNew != m_iFocus)
    {
        m_iFocus = iNew;
        if (m_iFocus >= 0)
            log("[Cmd] wheel focus" @ m_iFocus @ LabelAt(m_iFocus));
    }
}

function Release()
{
    Pick(false);
}

function Pick(bool bZulu)
{
    if (m_iFocus < 0)
    {
        if (m_iSub >= 0 && Sqrt(m_fPX * m_fPX + m_fPY * m_fPY) < class'SmartTargetWheelRules'.static.FocusMinPx())
        {
            m_iSub = -1;
            log("[Cmd] wheel back");
            return;
        }
        CloseWheel("cancel");
        return;
    }
    if (m_iSub < 0)
    {
        if (HasSubAt(m_iFocus))
        {
            m_iSub = m_iFocus;
            m_iFocus = -1;
            m_fPX = 0.0;
            m_fPY = 0.0;
            log("[Cmd] wheel sub" @ m_iSub @ TopLabel(m_iSub));
            return;
        }
        if (SubCount(m_iFocus) == 1)
            FireOrder(m_iFocus, 0, bZulu);
        else
            FireOrder(m_iFocus, -1, bZulu);
        return;
    }
    FireOrder(m_iSub, SubAt(m_iFocus), bZulu);
}

function FireOrder(int iSector, int k, bool bZulu)
{
    local SmartTargetCA CA;
    local int iSubAction;
    local string sLabel, sWhy;

    CA = OrdersCA();
    sLabel = TopLabel(iSector);
    if (k >= 0 && SubCount(iSector) > 0)
        sLabel = sLabel $ ":" @ class'SmartTargetCmdEntries'.static.DoorSub(iSector, k, m_bDoorOpen, m_iGear);
    sWhy = "door changed";
    if (CA != None)
        sWhy = CA.DoorRefusal(m_Door);
    if (sWhy != "")
    {
        log("[Cmd] refused:" @ sWhy);
        CloseWheel("");
        return;
    }
    iSubAction = -1;
    if (k >= 0)
        iSubAction = class'SmartTargetCmdEntries'.static.DoorSubAction(iSector, k, m_bDoorOpen, m_iGear);
    // ROE is a one-flick toggle: the wheel stays open and relabels. Every other order closes it.
    if (iSector != 7)
        CloseWheel("");
    CA.DoorOrder(m_Q, m_Door, iSector, m_bDoorOpen, iSubAction, bZulu, sLabel);
}

state MenuDisplayed
{
    function bool KeyEvent(EInputKey eKey, EInputAction eAction, FLOAT fDelta)
    {
        if (Orphaned())
            ForgetPlayer();
        if (m_Player == None)
            return false;
        if (eKey == IK_F24 || eKey == m_Player.GetKey("SmartRoseCancel"))
        {
            if (eAction == IST_Press)
                CloseWheel("cancel");
            return true;
        }
        if (eAction == IST_Axis)
        {
            if (eKey == IK_MouseX)
            {
                MovePointer(fDelta, 0.0);
                return true;
            }
            if (eKey == IK_MouseY)
            {
                MovePointer(0.0, -fDelta);   // the engine's mouse Y is up-positive; the rules' Y is down
                return true;
            }
            return false;
        }
        if (eAction == IST_Press)
        {
            if (eKey == IK_LeftMouse)
            {
                Pick(false);
                return true;
            }
            if (eKey == IK_RightMouse)
            {
                Pick(true);
                return true;
            }
        }
        return false;
    }
}

//-----------------------------------------------------------------------------
// Drawing (draft look; our design pass pending)
//-----------------------------------------------------------------------------

function LoadArt()
{
    local int i;
    local string Shape[3];

    if (m_bArtTried)
        return;
    m_bArtTried = true;
    Shape[0] = "Up";
    Shape[1] = "Right";
    Shape[2] = "Diag";
    for (i = 0; i < 3; i++)
    {
        m_TexSeg[i] = Texture(DynamicLoadObject("SmartTarget.WheelSeg" $ Shape[i], class'Texture', true));
        m_TexSegF[i] = Texture(DynamicLoadObject("SmartTarget.WheelSeg" $ Shape[i] $ "F", class'Texture', true));
        m_TexDart[i] = Texture(DynamicLoadObject("SmartTarget.WheelDart" $ Shape[i], class'Texture', true));
    }
    m_TexDisc = Texture(DynamicLoadObject("SmartTarget.WheelDisc", class'Texture', true));
    m_TexRing = Texture(DynamicLoadObject("SmartTarget.WheelRing", class'Texture', true));
    m_TexBox = Texture(DynamicLoadObject("Engine.WhiteSquareTexture", class'Texture', true));
    m_FontL = Font(DynamicLoadObject("R6Font.Rainbow6_17pt", class'Font', true));
    m_FontS = Font(DynamicLoadObject("R6Font.Rainbow6_12pt", class'Font', true));
}

// Sector i's base shape (0 up, 1 right, 2 diagonal) and flips (see tools/gen-wheel-art.py).
function ShapeOf(int i, out int iShape, out int bFlipH, out int bFlipV)
{
    bFlipH = 0;
    bFlipV = 0;
    switch (i)
    {
        case 0: iShape = 0; break;
        case 1: iShape = 2; break;
        case 2: iShape = 1; break;
        case 3: iShape = 2; bFlipV = 1; break;
        case 4: iShape = 0; bFlipV = 1; break;
        case 5: iShape = 2; bFlipH = 1; bFlipV = 1; break;
        case 6: iShape = 1; bFlipH = 1; break;
        case 7: iShape = 2; bFlipH = 1; break;
    }
}

// The wheel centre's pixel in each 256 texture (tools/gen-wheel-art.py, CENTRES).
function TexCentre(int iShape, out float X, out float Y)
{
    switch (iShape)
    {
        case 0: X = 128.0; Y = 230.0; break;
        case 1: X = 26.0; Y = 128.0; break;
        case 2: X = 26.0; Y = 230.0; break;
    }
}

function DrawShape(Canvas C, Texture T, int iShape, int bFlipH, int bFlipV, float fCX, float fCY, float k)
{
    local float TX, TY, U, V, UL, VL;

    if (T == None)
        return;
    TexCentre(iShape, TX, TY);
    U = 0.0;
    UL = 256.0;
    V = 0.0;
    VL = 256.0;
    if (bFlipH == 1)
    {
        TX = 256.0 - TX;
        U = 256.0;
        UL = -256.0;
    }
    if (bFlipV == 1)
    {
        TY = 256.0 - TY;
        V = 256.0;
        VL = -256.0;
    }
    C.SetPos(int(fCX - TX * k + 0.5), int(fCY - TY * k + 0.5));
    C.DrawTile(T, 256.0 * k, 256.0 * k, U, V, UL, VL);
}

function DrawCentred(Canvas C, Texture T, float fCX, float fCY, float fDiameter)
{
    if (T == None)
        return;
    C.SetPos(int(fCX - fDiameter / 2.0 + 0.5), int(fCY - fDiameter / 2.0 + 0.5));
    C.DrawTile(T, fDiameter, fDiameter, 0, 0, 256, 256);
}

function FillBox(Canvas C, float X, float Y, float W, float H, byte R, byte G, byte B, byte A)
{
    if (m_TexBox == None)
        return;
    C.SetDrawColor(R, G, B, A);
    C.SetPos(int(X), int(Y));
    C.DrawTile(m_TexBox, W, H, 0, 0, 2, 2);
}

function DrawLabel(Canvas C, int i, float fCX, float fCY, float k, Color Team)
{
    local string S;
    local float X, Y, W, H, TW, TH, Pad, fSin, fCos;
    local bool bOn;

    S = LabelAt(i);
    if (S == "")
        return;
    if (HasSubAt(i))
        S = S $ "  >";
    bOn = i == m_iFocus;
    class'SmartTargetWheelLayout'.static.LabelAt(i, fCX, fCY, C.SizeY, bOn, X, Y);
    C.TextSize(S, TW, TH);
    Pad = int(10.0 * k + 0.5);
    W = TW + 2.0 * Pad;
    H = TH + int(8.0 * k + 0.5);
    fSin = Sin(i * 45.0 * Pi / 180.0);
    fCos = Cos(i * 45.0 * Pi / 180.0);
    if (fSin > 0.3) X = X;
    else if (fSin < -0.3) X = X - W;
    else X = X - W / 2.0;
    if (fCos > 0.3) Y = Y - H;
    else if (fCos < -0.3) Y = Y;
    else Y = Y - H / 2.0;
    X = int(X + 0.5);
    Y = int(Y + 0.5);
    if (bOn)
    {
        FillBox(C, X - 2.0 * k, Y - 2.0 * k, W + 4.0 * k, H + 4.0 * k, Team.R, Team.G, Team.B, 255);
        FillBox(C, X, Y, W, H, 242, 244, 242, 255);
        C.SetDrawColor(11, 15, 18, 255);
    }
    else
    {
        FillBox(C, X, Y, W, H, 12, 17, 21, 158);
        C.SetDrawColor(238, 241, 238, 255);
    }
    C.SetPos(X + Pad, int(Y + (H - TH) / 2.0 + 0.5));
    C.DrawText(S, false);
}

function PostRender(Canvas C)
{
    local int i, iShape, bH, bV;
    local float k, CX, CY;
    local Color Team;
    local string sDetail;
    local float TW, TH, fClipX, fClipY;

    if (Orphaned())
        ForgetPlayer();
    CheckContact();   // under fire the wheel closes, as the team rose it replaces does
    if (!bVisible || m_Player == None || m_Player.m_TeamManager == None || m_Player.m_pawn == None)
        return;
    LoadArt();
    C.UseVirtualSize(false);
    C.OrgX = 0;
    C.OrgY = 0;
    // Text clips to ClipX/ClipY, which stay at the game's virtual 800x600 on a larger screen: open
    // them to the real size while the wheel draws, and put them back after.
    fClipX = C.ClipX;
    fClipY = C.ClipY;
    C.ClipX = C.SizeX;
    C.ClipY = C.SizeY;
    C.Style = 5;   // STY_Alpha: texture alpha times DrawColor
    k = class'SmartTargetWheelLayout'.static.Scale(C.SizeY);
    CX = int(C.SizeX / 2.0);
    CY = int(C.SizeY / 2.0);
    Team = m_Player.m_TeamManager.GetTeamColor();

    C.SetDrawColor(12, 17, 21, 148);
    DrawCentred(C, m_TexDisc, CX, CY, 2.0 * class'SmartTargetWheelLayout'.static.Disc(C.SizeY) / 0.98);
    C.SetDrawColor(238, 241, 238, 46);
    DrawCentred(C, m_TexRing, CX, CY, 2.0 * class'SmartTargetWheelLayout'.static.Rim(C.SizeY) / 0.94);

    for (i = 0; i < 8; i++)
    {
        ShapeOf(i, iShape, bH, bV);
        if (LabelAt(i) == "")
        {
            C.SetDrawColor(238, 241, 238, 30);
            DrawShape(C, m_TexSeg[iShape], iShape, bH, bV, CX, CY, k);
        }
        else if (i == m_iFocus)
        {
            C.SetDrawColor(Team.R, Team.G, Team.B, 255);
            DrawShape(C, m_TexSegF[iShape], iShape, bH, bV, CX, CY, k);
            DrawShape(C, m_TexDart[iShape], iShape, bH, bV, CX, CY, k);
        }
        else
        {
            C.SetDrawColor(Team.R, Team.G, Team.B, 255);
            DrawShape(C, m_TexSeg[iShape], iShape, bH, bV, CX, CY, k);
        }
    }
    C.SetDrawColor(12, 17, 21, 230);
    DrawCentred(C, m_TexDisc, CX, CY, 2.0 * class'SmartTargetWheelLayout'.static.Hub(C.SizeY) / 0.98);
    C.SetDrawColor(Team.R, Team.G, Team.B, 166);
    DrawCentred(C, m_TexRing, CX, CY, 2.0 * class'SmartTargetWheelLayout'.static.Hub(C.SizeY) / 0.94);

    if (k >= 0.9 || m_FontS == None)
        C.Font = m_FontL;
    else
        C.Font = m_FontS;
    for (i = 0; i < 8; i++)
        DrawLabel(C, i, CX, CY, k, Team);

    if (m_iSub >= 0)
        sDetail = TopLabel(m_iSub);
    if (m_iFocus >= 0)
    {
        if (sDetail != "")
            sDetail = sDetail $ "  /  ";
        sDetail = sDetail $ LabelAt(m_iFocus);
    }
    if (sDetail != "")
    {
        C.Font = m_FontS;
        C.TextSize(sDetail, TW, TH);
        FillBox(C, int(CX - TW / 2.0 - 10.0 * k), int(CY + class'SmartTargetWheelLayout'.static.DetailTop(C.SizeY)), TW + 20.0 * k, TH + 6.0 * k, 12, 17, 21, 158);
        C.SetDrawColor(201, 209, 214, 255);
        C.SetPos(int(CX - TW / 2.0), int(CY + class'SmartTargetWheelLayout'.static.DetailTop(C.SizeY) + 3.0 * k));
        C.DrawText(sDetail, false);
    }
    C.ClipX = fClipX;
    C.ClipY = fClipY;
    if (!m_bLoggedDraw)
    {
        m_bLoggedDraw = true;
        log("[Cmd] wheel drawn size=" $ C.SizeX $ "x" $ C.SizeY @ "scale=" $ int(k * 1000.0) @ "art=" $ (m_TexSeg[0] != None));
    }
}

defaultproperties
{
    m_ActionKey="SmartCmdWheelUnbound"
    m_iFocus=-1
    m_iSub=-1
}
