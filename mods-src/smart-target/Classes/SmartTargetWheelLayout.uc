//=============================================================================
// SmartTargetWheelLayout: where the 8-way command wheel's parts go on screen. Pure functions of the
// view size; the numbers are the visual spec's, at 1080 lines. Every size scales by the view HEIGHT / 1080, never the width, so 21:9 draws the 16:9 wheel.
//=============================================================================
class SmartTargetWheelLayout extends Object abstract;

const HubR = 46.0;          // hub radius
const RingIn = 92.0;        // ring inner radius
const RingOut = 196.0;      // ring outer radius
const FocusGrow = 18.0;     // a focused segment's outer radius grows by this
const RimR = 212.0;         // rim circle (ticks sit on it)
const DiscR = 222.0;        // glass disc behind the ring
const LabelR = 236.0;       // label anchor radius (+FocusGrow when focused)
const LabelH = 23.0;        // a label plate's height (12pt floor plus padding) for the fit check
const DetailY = 292.0;      // detail line top, below the centre: under the bottom label even when it is focused (236 + 18 + plate + 8)

static function float Scale(float fViewH)
{
    return fViewH / 1080.0;
}

static function float Disc(float fViewH)      { return DiscR * Scale(fViewH); }
static function float Rim(float fViewH)       { return RimR * Scale(fViewH); }
static function float Hub(float fViewH)       { return HubR * Scale(fViewH); }
static function float DetailTop(float fViewH) { return DetailY * Scale(fViewH); }

static function float RingInner(float fViewH)
{
    return RingIn * Scale(fViewH);
}

static function float RingOuter(float fViewH, bool bFocused)
{
    if (bFocused)
        return (RingOut + FocusGrow) * Scale(fViewH);
    return RingOut * Scale(fViewH);
}

// A label's anchor point: on sector i's centre line at LabelR. The caller aligns the label outward
// from it (visual spec, Geometry: Labels).
static function LabelAt(int i, float fCX, float fCY, float fViewH, bool bFocused, out float X, out float Y)
{
    local float R, A;

    R = LabelR;
    if (bFocused)
        R += FocusGrow;
    R *= Scale(fViewH);
    A = i * 45.0 * Pi / 180.0;
    X = fCX + R * Sin(A);
    Y = fCY - R * Cos(A);
}

// Does the wheel, a focused label and its plate fit inside the view around its centre?
static function bool Fits(float fViewW, float fViewH)
{
    local float Reach;

    Reach = (LabelR + FocusGrow) * Scale(fViewH) + LabelH;
    return Reach <= fViewH / 2.0;
}

static function LogLabel(int i, float W, float H)
{
    local float X, Y;

    LabelAt(i, W / 2.0, H / 2.0, H, false, X, Y);
    log("[SmartTarget] wheel-test layout label" @ i @ int(W) $ "x" $ int(H) $ ":" @ int(X + 0.5) @ int(Y + 0.5));
}

static function SelfTest()
{
    log("[SmartTarget] wheel-test layout scale 480:" @ int(Scale(480.0) * 1000.0));
    log("[SmartTarget] wheel-test layout scale 1080:" @ int(Scale(1080.0) * 1000.0 + 0.5));
    LogLabel(0, 1920.0, 1080.0);
    LogLabel(2, 1920.0, 1080.0);
    LogLabel(0, 640.0, 480.0);
    LogLabel(6, 640.0, 480.0);
    log("[SmartTarget] wheel-test layout fits 640x480:" @ Fits(640.0, 480.0));
}

defaultproperties
{
}
