//=============================================================================
// SmartTargetZoneHud: the door zone indicator (direction C, "door edge"; our pick 2026-12-05). A small
// tile right of the stock action icon while the player holds a shotgun with its aim on a zone of a door in
// reach: a hinge column (top and bottom cells on a dim post) and a latch column (one cell at mid height),
// brackets on the aimed cell. The hinge column sits on the side the hinges are on screen. Drawn on the stock
// icon's virtual 640x480 canvas (Canvas.UseVirtualSize), in the stock icon's role colour: HUDWhite when the
// player acts himself, HUDGrey for a team order.
//
//   zone intact: a filled 7x8 cell;  zone gone: a 1 px outline of the cell;  all three gone: not drawn
//
// Virtual layout (X = HalfClipX + 24, the stock cancel ring's right edge; Y = ClipY - 74, the stock icon's top):
//   plate (X, Y, 33, 32) black at alpha 192, 1 px border in white at the role alpha x 0.45
//   hinges on the left: post (X+5, Y+2, 1, 28) at the border alpha, hinge cells at X+7 (Y+2, Y+22), latch X+20 (Y+12)
//   hinges on the right: post at X+27, hinge cells at X+19, latch at X+6
//   brackets on the aimed cell (cx, cy): bars (cx-3, cy, 1, 8) and (cx+9, cy, 1, 8), stubs 1x1 at cx-2 and cx+8 on
//   its first and last rows
//
// Log line, once per change: [Zone] aim door=<name> zone=<word> gone=<bits> hinge=<left|right> role=<white|grey>
//   stock=<in_range|team|none> rect=<x>,<y>,<w>,<h> (virtual units), and [Zone] aim_off when it goes away.
// Once per canvas size: [Zone] hud canvas real=<w>x<h> virtual=<w>x<h> (the canvas's own size with the virtual
// size off and on; the virtual canvas is stretched to the whole window, whatever the canvas's own size).
//=============================================================================
class SmartTargetZoneHud extends Object abstract;

const Z_LATCH = 1;
const Z_HINGE_TOP = 2;
const Z_HINGE_BOTTOM = 4;

// The stock icon's role for the current query: 1 in range (HUDWhite), 0 a team order (HUDGrey), -1 no action.
static function int StockRole(SmartTargetCA CA)
{
    local R6CircumstantialActionQuery Q;

    Q = CA.m_Player.m_CurrentCircumstantialAction;
    if (Q == None || int(Q.iHasAction) != 1)
        return -1;
    if (int(Q.iInRange) == 0)
        return 0;
    return 1;
}

static function Cell(Canvas C, Texture T, float X, float Y, bool bGone, Color Col)
{
    if (!bGone)
    {
        class'SmartTargetCascadeArt'.static.Fill(C, T, X, Y, 7, 8, Col, Col.A);
        return;
    }
    class'SmartTargetCascadeArt'.static.Fill(C, T, X, Y, 7, 1, Col, Col.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X, Y + 7, 7, 1, Col, Col.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X, Y + 1, 1, 6, Col, Col.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X + 6, Y + 1, 1, 6, Col, Col.A);
}

static function Brackets(Canvas C, Texture T, float X, float Y, Color Col)
{
    class'SmartTargetCascadeArt'.static.Fill(C, T, X - 3, Y, 1, 8, Col, Col.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X + 9, Y, 1, 8, Col, Col.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X - 2, Y, 1, 1, Col, Col.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X - 2, Y + 7, 1, 1, Col, Col.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X + 8, Y, 1, 1, Col, Col.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X + 8, Y + 7, 1, 1, Col, Col.A);
}

// Draws the tile for zone iAim (Z_*) of door D with the zones in iGone gone; bHingeRight: the hinges are on the
// right of the screen. Returns without drawing when all three zones are gone. Leaves the canvas in real size.
static function Draw(Canvas C, SmartTargetCA CA, R6IORotatingDoor D, int iAim, int iGone, bool bHingeRight)
{
    local Texture T;
    local Color Col, Black, Edge;
    local float fRealW, fRealH, X, Y, fHingeX, fLatchX, fPostX, fAimX, fAimY;
    local int iRole, iStock;
    local string sSig, sRect;

    if ((iGone & 7) == 7 || D == None || iAim == 0)
        return;
    T = CA.BoxTexture();
    if (T == None)
        return;
    iStock = StockRole(CA);
    iRole = 1;
    if (iStock == 0)
        iRole = 0;
    if (iRole == 1)
        Col = CA.m_Player.m_TeamManager.Colors.HUDWhite;
    else
        Col = CA.m_Player.m_TeamManager.Colors.HUDGrey;
    Black.R = 0; Black.G = 0; Black.B = 0; Black.A = 192;
    Edge = Col;
    Edge.A = byte(float(Col.A) * 0.45);

    C.UseVirtualSize(false);
    fRealW = C.ClipX;
    fRealH = C.ClipY;
    C.UseVirtualSize(true);
    C.Style = 5;
    X = C.HalfClipX + 24.0;
    Y = C.ClipY - 74.0;
    if (CA.m_sZoneHudCanvas != (int(fRealW) $ "x" $ int(fRealH)))
    {
        CA.m_sZoneHudCanvas = int(fRealW) $ "x" $ int(fRealH);
        log("[Zone] hud canvas real=" $ int(fRealW) $ "x" $ int(fRealH) @ "virtual=" $ int(C.ClipX) $ "x" $ int(C.ClipY));
    }

    if (bHingeRight)
    {
        fPostX = X + 27.0;
        fHingeX = X + 19.0;
        fLatchX = X + 6.0;
    }
    else
    {
        fPostX = X + 5.0;
        fHingeX = X + 7.0;
        fLatchX = X + 20.0;
    }
    // The plate and its border.
    class'SmartTargetCascadeArt'.static.Fill(C, T, X, Y, 33, 32, Black, Black.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X, Y, 33, 1, Edge, Edge.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X, Y + 31, 33, 1, Edge, Edge.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X, Y + 1, 1, 30, Edge, Edge.A);
    class'SmartTargetCascadeArt'.static.Fill(C, T, X + 32, Y + 1, 1, 30, Edge, Edge.A);
    // The hinge post, then the cells.
    class'SmartTargetCascadeArt'.static.Fill(C, T, fPostX, Y + 2, 1, 28, Edge, Edge.A);
    Cell(C, T, fHingeX, Y + 2, (iGone & Z_HINGE_TOP) != 0, Col);
    Cell(C, T, fHingeX, Y + 22, (iGone & Z_HINGE_BOTTOM) != 0, Col);
    Cell(C, T, fLatchX, Y + 12, (iGone & Z_LATCH) != 0, Col);
    // The aim: brackets on the aimed cell.
    fAimX = fHingeX;
    fAimY = Y + 2.0;
    if (iAim == Z_LATCH)
    {
        fAimX = fLatchX;
        fAimY = Y + 12.0;
    }
    else if (iAim == Z_HINGE_BOTTOM)
        fAimY = Y + 22.0;
    Brackets(C, T, fAimX, fAimY, Col);
    C.UseVirtualSize(false);

    sRect = int(X) $ "," $ int(Y) $ ",33,32";
    sSig = D.Name $ "/" $ iAim $ "/" $ iGone $ "/" $ bHingeRight $ "/" $ iRole $ "/" $ sRect;
    if (sSig != CA.m_sZoneAimSig)
    {
        CA.m_sZoneAimSig = sSig;
        log("[Zone] aim door=" $ D.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(iAim) @ "gone=" $ iGone
            @ "hinge=" $ HingeWord(bHingeRight) @ "role=" $ RoleWord(iRole) @ "stock=" $ StockWord(iStock) @ "rect=" $ sRect);
    }
}

static function string HingeWord(bool bRight)
{
    if (bRight)
        return "right";
    return "left";
}

static function string RoleWord(int iRole)
{
    if (iRole == 1)
        return "white";
    return "grey";
}

static function string StockWord(int iStock)
{
    if (iStock == 1)
        return "in_range";
    if (iStock == 0)
        return "team";
    return "none";
}

// True when door D's hinges are right of its latch as seen with view rotation R.
static function bool HingeRight(R6IORotatingDoor D, rotator R)
{
    local vector X, Y, Z;

    GetAxes(R, X, Y, Z);
    return ((D.Location - class'SmartTargetDoorZone'.static.Pos(D, Z_LATCH)) dot Y) > 0.0;
}
