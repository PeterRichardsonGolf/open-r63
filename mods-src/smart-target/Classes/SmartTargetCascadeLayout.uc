//=============================================================================
// SmartTargetCascadeLayout: where the command cascade's parts go on screen (the LB cascade and the RB
// TEAM page). Pure geometry from fixed numbers: every value is given at 1080 lines
// and drawn at round(v * H / 1080); the thin lines (edge, spine, separator, ring) never go below 1 px;
// boxes grow to fit their text. The caller fills the canvas size, the widest label text per column
// (the wider of the normal and bold cut, with any target or tag, before the x 1.08 safety) and the cap
// heights of the fonts it chose, then calls Solve(). bMeasured: the widths came from the game font's own
// StrLen, so they take no stand-in safety (only rounding up).
//=============================================================================
class SmartTargetCascadeLayout extends Object;

const MAX_ROWS = 12;        // one row grid for every column: rows 0-11
const WIDTH_SAFETY = 1.08;  // measured text widths are padded by 8 %

// Inputs.
var float fW, fH;                    // the canvas
var float fNeed1, fNeed2, fNeed3;    // widest label text per column, px (0: no such column)
var float fCapLabel, fCapDigit, fCapFoot;
var bool  bTeam;                     // the RB TEAM page (two columns)
var bool  bMeasured;                 // fNeed* are real-font widths: no x 1.08 safety

// Outputs, whole px.
var float S;
var int X0, Y0, ClearX, CX, RightMax;
var int Edge, Spine, RowH, Sep, Pitch, ColGap, HeadGap;
var int Box, PadL, BoxGap, PadR, Ring, ChipPX, ChipPY;
var int BandGap, TapGap, FootH, FootPX;
var int W1, W2, W3, Rail, RowsTop, RowsBot, BandY;
var bool bSmall;                     // the root shrinks to a digit rail and labels use short forms

// round(v) for the positive sizes here.
static function int Rnd(float v)
{
    return int(v + 0.5);
}

function int Scaled(float v)
{
    return Rnd(v * S);
}

function int Thin(float v)
{
    return Max(1, Rnd(v * S));
}

// A column's width: its inner edge (the spine for the root, the edge otherwise), the key box with its
// paddings, the padded label text, the right padding and the outer edge.
function int ColW(float fNeed, int iInner)
{
    if (fNeed <= 0)
        return 0;
    if (bMeasured)
        return iInner + PadL + Box + BoxGap + Up(fNeed) + PadR + Edge;
    return iInner + PadL + Box + BoxGap + Rnd(fNeed * WIDTH_SAFETY) + PadR + Edge;
}

// ceil(v) for the positive sizes here.
static function int Up(float v)
{
    if (v > int(v))
        return int(v) + 1;
    return int(v);
}

function Solve()
{
    S = fH / 1080.0;
    X0 = Scaled(32);
    // Below the stock top panels and the "Terrorists remaining" line (rows 132-141 at 1080).
    Y0 = Scaled(152);
    ClearX = Scaled(44);
    Edge = Thin(2);
    Spine = Thin(4);
    RowH = Scaled(39);
    Sep = Thin(1);
    ColGap = Scaled(4);
    HeadGap = Scaled(4);
    Box = Scaled(26);
    PadL = Scaled(10);
    BoxGap = Scaled(14);
    PadR = Scaled(16);
    Ring = Thin(2);
    ChipPX = Scaled(8);
    ChipPY = Scaled(7);
    BandGap = Scaled(12);
    TapGap = Scaled(6);
    FootH = Scaled(28);
    FootPX = Scaled(10);
    // A scaled box never gets tighter than its text needs.
    RowH = Max(RowH, int(fCapLabel) + 8);
    Box = Max(Box, int(fCapDigit) + 5);
    PadL = Max(PadL, 3);
    BoxGap = Max(BoxGap, 5);
    PadR = Max(PadR, 5);
    TapGap = Max(TapGap, 3);
    FootH = Max(FootH, int(fCapFoot) + 8);
    Pitch = RowH + Sep;
    W1 = ColW(fNeed1, Spine);
    W2 = ColW(fNeed2, Edge);
    W3 = ColW(fNeed3, Edge);
    Rail = Spine + PadL + Box + PadL + Edge;
    // The crosshair's centre: the view's centre plus 2 px at 1080 (measured from the frames; 0 at 480).
    CX = int(fW / 2.0) + int(2.0 * S);
    RightMax = CX - ClearX;
    RowsTop = Y0 + RowH + HeadGap;
    RowsBot = RowsTop + MAX_ROWS * Pitch - Sep;
    BandY = RowsBot + BandGap;
    bSmall = fH < 600 || X0 + W1 + 2 * ColGap + W2 + W3 > RightMax;
}

function int RowTop(int r)
{
    return RowsTop + r * Pitch;
}

// Column 2's left x: right of the root column, or of its rail.
function int X2(bool bRail)
{
    if (bRail)
        return X0 + Rail + ColGap;
    return X0 + W1 + ColGap;
}

// Column 3 sits right of column 2; where that would pass the crosshair keep-out it is pinned there and
// overlaps column 2's right part (Clears checks that no column-2 text is under it).
function int X3(bool bRail)
{
    return Min(X2(bRail) + W2 + ColGap, RightMax - W3);
}

function int Inner(bool bRoot)
{
    if (bRoot)
        return Spine;
    return Edge;
}

function int LabelX(int iColX, bool bRoot)
{
    return iColX + Inner(bRoot) + PadL + Box + BoxGap;
}

function int LabelSpace(int iColW, bool bRoot)
{
    return iColW - (Inner(bRoot) + PadL + Box + BoxGap + PadR + Edge);
}

// The caption strip of a page of nRows grid rows (its LastNum) starting at grid row iFirstRow: under
// the column when it ends at or above the bottom band, else above the column's first row.
function int CaptionY(int iFirstRow, int nRows)
{
    local int y;

    y = RowTop(iFirstRow + nRows) - Sep + TapGap;
    if (y + FootH <= BandY)
        return y;
    return RowTop(iFirstRow) - TapGap - FootH;
}

// fLabelRight is the label's end, exclusive: a label may end where column 3 begins.
function bool Clears(float fLabelRight, bool bRail)
{
    return fLabelRight <= X3(bRail);
}

// A submenu opens level with its parent row, moved up only as far as its rows need to stay on the grid.
static function int SubStart(int iParentRow, int nRows)
{
    return Max(0, Min(iParentRow, MAX_ROWS - nRows));
}

static function Color Rgb(int iRGB)
{
    local Color C;

    C.R = (iRGB >> 16) & 255;
    C.G = (iRGB >> 8) & 255;
    C.B = iRGB & 255;
    C.A = 255;
    return C;
}

static function float Lin(byte v)
{
    local float c;

    c = float(v) / 255.0;
    if (c <= 0.04045)
        return c / 12.92;
    return ((c + 0.055) / 1.055) ** 2.4;
}

static function float Lum(Color C)
{
    return 0.2126 * Lin(C.R) + 0.7152 * Lin(C.G) + 0.0722 * Lin(C.B);
}

// The WCAG contrast ratio of two colours (1..21).
static function float Contrast(Color A, Color B)
{
    local float La, Lb;

    La = Lum(A);
    Lb = Lum(B);
    if (La < Lb)
        return (Lb + 0.05) / (La + 0.05);
    return (La + 0.05) / (Lb + 0.05);
}

// The ink rule: dark INK where it reaches 7:1 on the fill, else white bold (RED, the recorded exception).
static function bool InkOnFill(Color Fill)
{
    return Contrast(Rgb(0x0B0F12), Fill) >= 7.0;
}

// The cap height of one of the game's Rainbow6 fonts, by its point size in the name (numbers file).
static function int CapForName(string sName)
{
    if (InStr(sName, "22pt") >= 0)
        return 14;
    if (InStr(sName, "17pt") >= 0)
        return 12;
    if (InStr(sName, "15pt") >= 0 || InStr(sName, "14pt") >= 0)
        return 10;
    return 9;
}

static function int CapFor(Font F)
{
    if (F == None)
        return 9;
    return CapForName(string(F.Name));
}

// The largest of the game's sizes (12/14/15/17/22 pt) not above a scaled size, at least 12.
static function int PtFor(float fPt)
{
    if (fPt >= 22)
        return 22;
    if (fPt >= 17)
        return 17;
    if (fPt >= 15)
        return 15;
    if (fPt >= 14)
        return 14;
    return 12;
}

// ------------------------------------------------------------------ self-test
// Stand-in text widths and caps : 1080 needs 141/296/109 with caps 14/13/10, 480
// needs 76/139/59 with caps 9/9/9; any other size scales the 1080 needs by H/1080 and takes the caps of
// the fonts that size picks.
static function SmartTargetCascadeLayout StandIn(float W, float H, bool bTeamPage)
{
    local SmartTargetCascadeLayout L;
    local float s;

    L = new(None) class'SmartTargetCascadeLayout';
    L.fW = W;
    L.fH = H;
    L.bTeam = bTeamPage;
    s = H / 1080.0;
    if (H == 1080 && !bTeamPage)
    {
        L.fNeed1 = 141; L.fNeed2 = 296; L.fNeed3 = 109;
    }
    else if (H == 480 && !bTeamPage)
    {
        L.fNeed1 = 76; L.fNeed2 = 139; L.fNeed3 = 59;
    }
    else if (H == 1080)
    {
        L.fNeed1 = 334; L.fNeed2 = 269;
    }
    else if (H == 480)
    {
        L.fNeed1 = 216; L.fNeed2 = 164;
    }
    else
    {
        L.fNeed1 = Rnd(141 * s); L.fNeed2 = Rnd(296 * s); L.fNeed3 = Rnd(109 * s);
    }
    if (H == 1080)
    {
        L.fCapLabel = 14; L.fCapDigit = 13; L.fCapFoot = 10;
    }
    else if (H == 480)
    {
        L.fCapLabel = 9; L.fCapDigit = 9; L.fCapFoot = 9;
    }
    else
    {
        L.fCapLabel = CapForName(PtFor(22 * s) $ "pt");
        L.fCapDigit = L.fCapLabel;
        L.fCapFoot = CapForName(PtFor(15 * s) $ "pt");
    }
    L.Solve();
    return L;
}

static function LogGeom(float W, float H)
{
    local SmartTargetCascadeLayout L;

    L = StandIn(W, H, false);
    log("[SmartTarget] cascade-test geom" @ int(W) $ "x" $ int(H) $ ": x0=" $ L.X0 @ "y0=" $ L.Y0
        @ "rows_top=" $ L.RowsTop @ "pitch=" $ L.Pitch @ "box=" $ L.Box @ "w1=" $ L.W1 @ "w2=" $ L.W2
        @ "w3=" $ L.W3 @ "rail=" $ L.Rail @ "x2=" $ L.X2(L.bSmall) @ "x3=" $ L.X3(L.bSmall)
        @ "band_y=" $ L.BandY @ "right=" $ L.RightMax @ "gap=" $ L.ColGap @ "small=" $ L.bSmall);
}

static function LogTeamGeom(float W, float H)
{
    local SmartTargetCascadeLayout L;

    L = StandIn(W, H, true);
    log("[SmartTarget] cascade-test geom team" @ int(W) $ "x" $ int(H) $ ": w1=" $ L.W1 @ "x2=" $ L.X2(L.bSmall)
        @ "w2=" $ L.W2);
}

static function SelfTest()
{
    local SmartTargetCascadeLayout L, M;
    local Color Ink, White, Red, Gold, Green;

    LogGeom(1920, 1080);
    LogGeom(640, 480);
    LogGeom(1280, 720);
    LogGeom(1024, 768);
    LogGeom(800, 600);
    LogGeom(1440, 1080);
    LogTeamGeom(1920, 1080);
    LogTeamGeom(640, 480);

    Ink = Rgb(0x0B0F12);
    White = Rgb(0xFFFFFF);
    Red = Rgb(0xC41F09);
    Gold = Rgb(0xD8A508);
    Green = Rgb(0x3CC83C);
    log("[SmartTarget] cascade-test contrast: ink-red=" $ Rnd(Contrast(Ink, Red) * 100)
        @ "white-red=" $ Rnd(Contrast(White, Red) * 100) @ "ink-gold=" $ Rnd(Contrast(Ink, Gold) * 100)
        @ "ink-green=" $ Rnd(Contrast(Ink, Green) * 100));
    log("[SmartTarget] cascade-test ink: red=" $ InkOnFill(Red) @ "gold=" $ InkOnFill(Gold) @ "green=" $ InkOnFill(Green));

    log("[SmartTarget] cascade-test substart: 5/9=" $ SubStart(5, 9) @ "3/5=" $ SubStart(3, 5) @ "4/3=" $ SubStart(4, 3)
        @ "6/7=" $ SubStart(6, 7) @ "9/4=" $ SubStart(9, 4) @ "6/3=" $ SubStart(6, 3));

    L = StandIn(1920, 1080, false);
    M = StandIn(640, 480, false);
    log("[SmartTarget] cascade-test caption 1080: 6/3=" $ L.CaptionY(6, 3) @ "5/7=" $ L.CaptionY(5, 7));
    log("[SmartTarget] cascade-test caption 480: 6/3=" $ M.CaptionY(6, 3));
    // "BREACH CHARGE & CLEAR" is 124 px in the 480 label font (stand-in).
    log("[SmartTarget] cascade-test clear 480 hot: right=" $ (M.LabelX(M.X2(true), false) + 124)
        @ "x3=" $ M.X3(true) @ "ok=" $ M.Clears(M.LabelX(M.X2(true), false) + 124, true));
}

defaultproperties
{
}
