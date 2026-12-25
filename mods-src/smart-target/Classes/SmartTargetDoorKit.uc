//=============================================================================
// SmartTargetDoorKit: the door pieces every door order shares (breach slice A, and the CQB entry
// spike's crack, peek and throw), static so there is one copy:
//
//   geometry   the hinge (the door's location), the latch direction (the shut leaf runs 128 uu from
//              the hinge, along -Rotation at the door's initial yaw), the normal into the room (away
//              from a point on the team's side), depth and lateral of a point, the gap's middle and
//              the leaf's free edge, the opening in degrees, and whether the door swings toward the
//              team (the leaf at its widest yaw lies on the team's side)
//   spots      where a worker stands beside the frame, as (lateral, depth) from the hinge: lateral
//              128 is the latch jamb, negative depth is the team's side
//   crack      the door's own gradual open (updateAction) at a fraction of its swing rate
//   scan       live threats, hostages and mod door traps past the door, as the team sees them
//   throw      a grenade spawned at the thrower's hand, aimed through the gap's middle, its arc traced
//              first (the native aim never traces, docs/re/door-natives.md section 4)
//=============================================================================
class SmartTargetDoorKit extends Object abstract;

// The work spots, as (lateral, depth) from the hinge.
const SPOT_OPENER = 0;    // beside the latch jamb, out of the leaf's arc either way
const SPOT_SHOOTER = 1;   // back on the latch side, at an angle to the lock
const SPOT_THROWER = 2;   // hinge side when the door swings away, else further back on the latch side
const SPOT_HOLD = 3;      // where the rest of the team waits, in line with the doorway, back from it

static function WorkSpotRel(int iKind, bool bToward, out float fLat, out float fDepth)
{
    switch (iKind)
    {
        case SPOT_OPENER:  fLat = 168.0; fDepth = -50.0; return;
        case SPOT_SHOOTER: fLat = 200.0; fDepth = -110.0; return;
        case SPOT_THROWER:
            if (bToward) { fLat = 220.0; fDepth = -90.0; }
            else { fLat = -40.0; fDepth = -40.0; }
            return;
        case SPOT_HOLD:    fLat = 64.0; fDepth = -170.0; return;
    }
    fLat = 64.0;
    fDepth = -64.0;
}

static function rotator YawOnly(int iYaw)
{
    local rotator R;

    R.Yaw = iYaw;
    return R;
}

static function vector Flat(vector V)
{
    V.Z = 0.0;
    return V;
}

static function vector Hinge(R6IORotatingDoor D)
{
    return D.Location;
}

static function vector LatchDir(R6IORotatingDoor D)
{
    return Normal(Flat(-vector(YawOnly(D.m_iYawInit))));
}

// The door's normal, flat, pointing away from vFrom (a point on the team's side) into the room.
static function vector IntoRoom(R6IORotatingDoor D, vector vFrom)
{
    local vector n, M;

    n = Normal(Flat(D.m_vNormal));
    M = D.Location + 64.0 * LatchDir(D);
    if ((Flat(M - vFrom) dot n) < 0.0)
        n = -n;
    return n;
}

static function float Depth(R6IORotatingDoor D, vector n, vector P)
{
    return Flat(P - D.Location) dot n;
}

static function float Lateral(R6IORotatingDoor D, vector P)
{
    return Flat(P - D.Location) dot LatchDir(D);
}

static function vector SpotAt(R6IORotatingDoor D, vector n, float fLat, float fDepth)
{
    return D.Location + fLat * LatchDir(D) + fDepth * n;
}

static function vector Spot(R6IORotatingDoor D, vector n, int iKind)
{
    local float fLat, fDepth;

    WorkSpotRel(iKind, SwingsToward(D, n), fLat, fDepth);
    return SpotAt(D, n, fLat, fDepth);
}

// Where a team stacks at a door that swings toward it: in line with the doorway, back beyond the leaf's reach
// from the hinge (the leaf is 128 uu), so a crack or a close never meets a pawn.
static function vector ArcFreeStack(R6IORotatingDoor D, vector vFrom)
{
    return SpotAt(D, IntoRoom(D, vFrom), 64.0, -170.0);
}

// The door node on the team's side (n points into the room): where the stock orders walk a man to.
static function R6Door NodeAt(R6IORotatingDoor D, vector n)
{
    if (D.m_DoorActorA == None)
        return D.m_DoorActorB;
    if (D.m_DoorActorB == None)
        return D.m_DoorActorA;
    if (Depth(D, n, D.m_DoorActorA.Location) < Depth(D, n, D.m_DoorActorB.Location))
        return D.m_DoorActorA;
    return D.m_DoorActorB;
}

// P stands in the way of a man who goes through door D: in the doorway's mouth (the 128 uu gap and a pawn's width
// either side, from 110 uu out on the team's side to 48 uu in), or within 64 uu of the door node on that side.
static function bool InDoorway(Pawn P, R6IORotatingDoor D, vector n)
{
    local float fDepth, fLat;
    local R6Door Near;
    local vector V;

    if (P == None || D == None)
        return false;
    fDepth = Depth(D, n, P.Location);
    fLat = Lateral(D, P.Location);
    if (fLat >= -24.0 && fLat <= 152.0 && fDepth >= -110.0 && fDepth <= 48.0)
        return true;
    Near = NodeAt(D, n);
    if (Near == None)
        return false;
    V = P.Location - Near.Location;
    V.Z = 0.0;
    return VSize(V) < 64.0;
}

static function vector LeafEdge(R6IORotatingDoor D)
{
    return D.Location + 128.0 * Normal(Flat(-vector(YawOnly(D.Rotation.Yaw))));
}

// The middle of the gap between the leaf's free edge and the latch jamb, at height Z.
static function vector GapMid(R6IORotatingDoor D, float Z)
{
    local vector M;

    M = (D.Location + 128.0 * LatchDir(D) + LeafEdge(D)) * 0.5;
    M.Z = Z;
    return M;
}

static function float GapWidth(R6IORotatingDoor D)
{
    return VSize(Flat(D.Location + 128.0 * LatchDir(D) - LeafEdge(D)));
}

static function int OpeningDeg(R6IORotatingDoor D)
{
    local float fDeg;

    if (D == None)
        return 0;
    fDeg = Abs(float((D.Rotation.Yaw - D.m_iYawInit) & 65535));
    if (fDeg > 32768.0)
        fDeg = 65536.0 - fDeg;
    return int(fDeg * 360.0 / 65536.0 + 0.5);
}

// True when the leaf at its widest opening lies on the team's side (n points into the room).
static function bool SwingsToward(R6IORotatingDoor D, vector n)
{
    return (Normal(Flat(-vector(YawOnly(D.m_iYawMax)))) dot n) < 0.0;
}

static function string SwingWord(bool bToward)
{
    if (bToward)
        return "toward";
    return "away";
}

// Seconds with one decimal, done in ints (`%` is a float operator in UnrealScript).
static function string Secs(float f)
{
    local int n;

    n = int(f * 10.0 + 0.5);
    return string(n / 10) $ "." $ string(n - (n / 10) * 10);
}

//-----------------------------------------------------------------------------
// Crack: the door's own gradual-open step (R6IORotatingDoor.updateAction) toward fDeg, at the
// door's swing rate divided by fRateDiv. Negative travel closes it the same way. Front plays the door
// animation when given.
//-----------------------------------------------------------------------------
static function bool Crack(R6IORotatingDoor D, float fDeg, float fRateDiv, Pawn Front)
{
    local float fWant, fDelta;

    if (D.m_iMaxOpening <= 0 || D.m_fMaxMouseMove <= 0.0)
        return false;
    fDeg = FMin(fDeg, float(D.m_iMaxOpeningDeg));
    fWant = fDeg * 65536.0 / 360.0 - float(D.m_iCurrentOpening);
    if (Abs(fWant) < 1.0)
        return true;
    // updateAction's units: mouse travel scaled by m_iMaxOpening / m_fMaxMouseMove and by the door's mass.
    fDelta = fWant * D.m_fMaxMouseMove / float(D.m_iMaxOpening);
    if (D.default.Mass > 0.0 && D.Mass > 0.0)
        fDelta = fDelta * D.Mass / D.default.Mass;
    if (R6Pawn(Front) != None)
        R6Pawn(Front).PlayDoorAnim(D);
    D.updateAction(fDelta, Front);
    if (fRateDiv > 1.0)
        D.RotationRate.Yaw = Max(1024, int(float(D.default.RotationRate.Yaw) / fRateDiv));
    return true;
}

//-----------------------------------------------------------------------------
// Scan: what the team sees past the door.
//-----------------------------------------------------------------------------

static function vector Eye(Pawn P)
{
    return P.Location + P.EyePosition();
}

// The first live AI member of T who sees P (a point 20 uu over its centre), None if none does.
static function R6Rainbow SeenBy(R6RainbowTeam T, Actor P)
{
    local int i;
    local R6Rainbow R;

    for (i = 0; i < T.m_iMemberCount; i++)
    {
        R = T.m_Team[i];
        if (R == None || R.m_bIsPlayer || !R.IsAlive())
            continue;
        if (R.FastTrace(P.Location + vect(0,0,20), Eye(R)))
            return R;
    }
    return None;
}

// A live threat past the door: an armed terrorist on the room side within 2500 uu, not surrendered.
static function bool IsThreat(R6IORotatingDoor D, vector n, R6Terrorist X)
{
    return X != None && X.IsAlive() && !X.m_bIsKneeling && !X.m_bIsUnderArrest && X.EngineWeapon != None
        && VSize(X.Location - D.Location) < 2500.0 && Depth(D, n, X.Location) > 0.0;
}

static function int ScanHostages(R6RainbowTeam T, R6IORotatingDoor D, vector n)
{
    local R6Hostage H;
    local int k;

    foreach D.DynamicActors(class'R6Hostage', H)
        if (H.IsAlive() && !H.m_bExtracted && Depth(D, n, H.Location) > 0.0 && VSize(H.Location - D.Location) < 2500.0
            && SeenBy(T, H) != None)
            k++;
    return k;
}

// Mod door traps on or just past the door, found by class name so no mod package is needed: the
// names come from SmartTargetCA.TrapClasses (Terrorism's TerrorismDoorTrap, RandomOps' DoorTripwire,
// Dynamic Ops' DynamicDoorTrap and DynamicTripwire; tests add their own). Exact class names.
static function bool IsTrap(Actor A, array<string> Classes)
{
    local int i;

    if (A == None || A.bDeleteMe)
        return false;
    for (i = 0; i < Classes.Length; i++)
        if (Classes[i] != "" && string(A.Class.Name) ~= Classes[i])
            return true;
    return false;
}

static function int ScanTraps(R6IORotatingDoor D, array<string> Classes)
{
    local Actor A;
    local int k;

    if (D == None)
        return 0;
    foreach D.RadiusActors(class'Actor', A, 400.0, D.Location)
        if (IsTrap(A, Classes))
            k++;
    return k;
}

// The nearest trap at the door, None when there is none.
static function Actor FindTrap(R6IORotatingDoor D, array<string> Classes)
{
    local Actor A, Best;
    local float f, fBest;

    if (D == None)
        return None;
    fBest = 1000000.0;
    foreach D.RadiusActors(class'Actor', A, 400.0, D.Location)
    {
        if (!IsTrap(A, Classes))
            continue;
        f = VSize(A.Location - D.Location);
        if (f < fBest)
        {
            fBest = f;
            Best = A;
        }
    }
    return Best;
}

//-----------------------------------------------------------------------------
// Throw: traced arc, then the grenade spawned at the hand.
//-----------------------------------------------------------------------------

// Traces the grenade's flight from P0 with velocity V until it is 96 uu past the door plane. Returns
// "" when clear, else what blocks it ("door", "pawn:<name>", "world:<name>", "short").
static function string ArcBlock(Pawn Thrower, R6IORotatingDoor D, vector n, vector P0, vector V, out float fAtDepth)
{
    local vector P, P1, G, HL, HN;
    local Actor A;
    local int i;
    local float dt;

    G = Thrower.PhysicsVolume.Gravity;
    dt = 0.03;
    P = P0;
    for (i = 0; i < 60; i++)
    {
        P1 = P + V * dt;
        V = V + G * dt;
        A = Thrower.Trace(HL, HN, P1, P, true);
        if (A != None)
        {
            fAtDepth = Depth(D, n, HL);
            if (fAtDepth > 64.0)
                return "";
            if (A == D)
                return "door";
            if (Pawn(A) != None)
                return "pawn:" $ A.Name;
            return "world:" $ A.Name;
        }
        P = P1;
        fAtDepth = Depth(D, n, P);
        if (fAtDepth > 96.0)
            return "";
    }
    return "short";
}

// The opening to throw through, at height Z: the gap's middle for a crack, the doorway's middle once the door
// is broken or open past 60 deg (the leaf's edge is then deep in the room).
static function vector ThrowGap(R6IORotatingDoor D, float Z)
{
    local vector M;

    if (D.m_bBroken || OpeningDeg(D) >= 60)
    {
        M = D.Location + 64.0 * LatchDir(D);
        M.Z = Z;
        return M;
    }
    return GapMid(D, Z);
}

// Aims R's grenade weapon W through the opening onto the floor about 2.6 m past it and checks the arc.
// iMode 0 throws along the line from the thrower through the opening (round the frame), 1 straight into
// the room along the door's normal. sBlock is "" when clear. Returns the aim; fSpeed the throw speed.
static function rotator AimThrow(R6Rainbow R, R6EngineWeapon W, R6IORotatingDoor D, vector n, int iMode, out string sBlock, out float fSpeed, out float fAt)
{
    local vector P0, M, vDir, vTarget;
    local rotator rAim;
    local R6RainbowAI AI;

    // Only an AI aims a throw: a thrower the player took over has no AI controller (audit I1).
    AI = R6RainbowAI(R.Controller);
    if (AI == None)
    {
        sBlock = "no_ai";
        return rAim;
    }
    P0 = R.GetHandLocation();
    M = ThrowGap(D, P0.Z);
    vDir = Normal(Flat(M - P0));
    if (iMode == 1)
        vDir = n;
    vTarget = M + 260.0 * vDir;
    vTarget.Z = R.Location.Z - R.CollisionHeight;
    fSpeed = W.GetMuzzleVelocity();
    rAim = AI.FindGrenadeDirectionToHitActor(None, vTarget, fSpeed);
    sBlock = ArcBlock(R, D, n, P0, fSpeed * vector(rAim), fAt);
    return rAim;
}

// Spawns W's grenade at R's hand with rAim and spends one, as the stock throw spends it. None on failure.
static function R6Grenade SpawnThrow(R6Rainbow R, R6EngineWeapon W, rotator rAim, float fSpeed)
{
    local R6Weapons RW;
    local R6Grenade G;

    RW = R6Weapons(W);
    if (RW == None || RW.m_pBulletClass == None)
        return None;
    G = R6Grenade(W.Spawn(RW.m_pBulletClass, W, , R.GetHandLocation(), rAim));
    if (G == None)
        return None;
    G.Instigator = R;
    G.SetSpeed(fSpeed);
    W.m_iNbBulletsInWeapon--;
    return G;
}

defaultproperties
{
}
