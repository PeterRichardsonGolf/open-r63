//=============================================================================
// SmartTargetWheelRules: the 8-way command wheel's input rules, decided in one place. Pure functions:
// the wheel, the log and the headless tests read the same answers. No world state.
//
//   Sectors   8 of 45 deg, clockwise from up, sector 0 centred straight up.
//   Pointer   a virtual pointer from the opening (X right, Y down from the hub), clamped to
//             PointerMax; nothing is focused under FocusMin.
//   Sticky    the focused sector keeps focus StickyDeg past its own borders.
//   Taps      a press held HoldSecs or more is a hold; a press within DoubleSecs of the last
//             release is a double tap. A tap fires at once and never waits for a double.
//
// Distances are in px at 1080 lines; the caller scales the pointer by the view height first.
//=============================================================================
class SmartTargetWheelRules extends Object abstract;

const PointerMax = 120.0;
const FocusMin = 40.0;
const StickyDeg = 4.0;
const HoldSecs = 0.27;
const DoubleSecs = 0.4;

static function float FocusMinPx()
{
    return FocusMin;
}

// Degrees clockwise from up, 0 <= a < 360, of the point (X right, Y down).
static function float AngleOf(float X, float Y)
{
    local float A, Up;

    Up = -Y;
    if (Up > 0.0)
        A = Atan(X / Up);
    else if (Up < 0.0)
        A = Atan(X / Up) + Pi;
    else if (X >= 0.0)
        A = Pi / 2.0;
    else
        A = -Pi / 2.0;
    A = A * 180.0 / Pi;
    while (A < 0.0)
        A += 360.0;
    while (A >= 360.0)
        A -= 360.0;
    return A;
}

// How far, in degrees, the angle A lies outside sector i's own span (0 inside it).
static function float DegreesOutside(float A, int i)
{
    local float D;

    D = A - i * 45.0;
    while (D > 180.0)
        D -= 360.0;
    while (D < -180.0)
        D += 360.0;
    return FMax(0.0, Abs(D) - 22.5);
}

// The sector under the pointer, or -1 under FocusMin. iPrev (or -1) keeps focus while the pointer
// is within StickyDeg past its borders.
static function int SectorAt(float X, float Y, int iPrev)
{
    local float A;

    if (Sqrt(X * X + Y * Y) < FocusMin)
        return -1;
    A = AngleOf(X, Y);
    if (iPrev >= 0 && iPrev < 8 && DegreesOutside(A, iPrev) <= StickyDeg)
        return iPrev;
    return int((A + 22.5) / 45.0) % 8;
}

static function ClampPointer(out float X, out float Y)
{
    local float L;

    L = Sqrt(X * X + Y * Y);
    if (L > PointerMax)
    {
        X = X * PointerMax / L;
        Y = Y * PointerMax / L;
    }
}

static function bool IsHold(float fDownAt, float fNow)
{
    return fNow - fDownAt >= HoldSecs - 0.0001;
}

static function bool IsDouble(float fPrevUpAt, float fDownAt)
{
    return fPrevUpAt > 0.0 && fDownAt - fPrevUpAt <= DoubleSecs + 0.0001;
}

//-----------------------------------------------------------------------------
// The self test: the rules above on synthetic cases, logged once at start for the headless tests
// (crates/rs3-launch/tests/game_smart_cmd_wheel.rs). It touches no world state.
//-----------------------------------------------------------------------------

static function LogSector(float X, float Y)
{
    log("[SmartTarget] wheel-test sector" @ int(X) @ int(Y) $ ":" @ SectorAt(X, Y, -1));
}

static function LogSticky(int iPrev, float fDeg)
{
    local float R;

    R = fDeg * Pi / 180.0;
    log("[SmartTarget] wheel-test sticky" @ iPrev @ "at" @ int(fDeg) $ "deg:" @ SectorAt(100.0 * Sin(R), -100.0 * Cos(R), iPrev));
}

static function SelfTest()
{
    local float X, Y;

    LogSector(0, -100);
    LogSector(100, 0);
    LogSector(0, 100);
    LogSector(-100, 0);
    LogSector(70, -70);
    LogSector(20, -20);
    LogSticky(2, 66.0);
    LogSticky(2, 63.0);
    X = 300.0;
    Y = 0.0;
    ClampPointer(X, Y);
    log("[SmartTarget] wheel-test clamp 300 0:" @ int(X + 0.5) @ int(Y));
    log("[SmartTarget] wheel-test hold 0.26:" @ IsHold(1.0, 1.26));
    log("[SmartTarget] wheel-test hold 0.27:" @ IsHold(1.0, 1.27));
    log("[SmartTarget] wheel-test double 0.40:" @ IsDouble(1.0, 1.40));
    log("[SmartTarget] wheel-test double 0.41:" @ IsDouble(1.0, 1.41));
}

defaultproperties
{
}
