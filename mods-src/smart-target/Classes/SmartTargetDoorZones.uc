//=============================================================================
// SmartTargetDoorZones: the door zone rule, one per level (single player only). It puts the zone parts
// (SmartTargetDoorZone) on every door, keeps each door's "zones gone" bits and applies the result of a hit:
//
//   zones gone after the hit          result
//   latch (with or without a hinge)   lock hit points 0, door unlocked, on either swing and on an open door too;
//                                     a shut door that opens away from the shooter is pushed open as the stock lock
//                                     break pushes it; one that opens toward him stays shut, for a pull
//   one hinge or both, latch intact   nothing moves
//   latch and both hinges, any order  the door falls, away from the shooter of the last hit (once)
//
// A zone is hit when a bullet touches its part, the bullet's instigator is a living pawn with a shotgun in hand
// (weapon type 3) and he stands within 220 uu of the part, measured flat. One hit destroys the zone until the
// mission restarts. Any pawn, terrorists included. Neither the parts nor this actor tick.
//
// Log lines:
//   [Zone] built doors=<n> parts=<n>
//   [Zone] hit door=<name> zone=<word> by=<pawn> face=<front|back> dist=<uu> gone=<bits>
//   [Zone] refused door=<name> zone=<word> why=<range|weapon|gone|broken|shooter|netmode>   (once per shell)
//   [Zone] burst door=<name> zone=<word> effect=<class>
//   [Zone] hole door=<name> faces=<n> relative=<b> at=<vector>     (the latch's hole decals, SmartTargetDoorHole)
//   [Zone] result door=<name> what=<none|latch_open|latch_unlocked|fall>
//   [Zone] pack_parts removed=<n>
//
// SupplyDrop's own door parts (a lock part and two hinge parts per door, placed by its player controller at the
// start and at every restart) are removed when ours are built and again 1 s and 3 s later; they are found by the
// class name, so our package never depends on the pack. With our mod absent the pack works as before.
//=============================================================================
class SmartTargetDoorZones extends Actor;

const R_NONE = 0;
const R_LATCH_OPEN = 1;
const R_LATCH_UNLOCKED = 2;
const R_FALL = 3;
const ALL_ZONES = 7;
const Z_LATCH = 1;

var SmartTargetCA m_CA;
var bool m_bBuilt;
var array<R6IORotatingDoor> m_Doors;
var array<int> m_Gone;
var array<int> m_Fallen;
var array<byte> m_Bare;     // 1: the door's parts were removed (nothing can take its zones; the indicator skips it)
var string m_sLastRefused;
var float m_fLastRefusedAt;
var class<Actor> m_BurstClass;
var vector m_vLastBurst;  // where the last burst was spawned (test probes)
var int m_iPackPass;
var array<R6IORotatingDoor> m_Near;   // the indicator's doors near the player (ZoneUnderAim), refreshed every 0.5 s
var array<int> m_NearIdx;             // each near door's index in m_Doors (the per-frame query does not scan for it)
var float m_fNearAt;

static function SmartTargetDoorZones Get(SmartTargetCA CA)
{
    local SmartTargetDoorZones M, Found;

    if (CA == None || CA.m_Player == None || CA.m_Player.Level.NetMode != NM_Standalone)
        return None;
    M = CA.m_Zones;
    if (M != None && M.bDeleteMe)
        M = None;
    if (M == None)
    {
        foreach CA.m_Player.AllActors(class'SmartTargetDoorZones', Found)
            if (M == None && !Found.bDeleteMe)
                M = Found;
    }
    if (M == None)
        M = CA.m_Player.Spawn(class'SmartTargetDoorZones');
    CA.m_Zones = M;
    if (M != None)
    {
        M.m_CA = CA;
        M.Build();
    }
    return M;
}

// The parts of every door that is not broken and not a window. Idempotent.
function Build()
{
    local R6IORotatingDoor D;
    local int nDoors, nParts;

    if (m_bBuilt || Level.NetMode != NM_Standalone)
        return;
    m_bBuilt = true;
    foreach DynamicActors(class'R6IORotatingDoor', D)
    {
        if (D.m_bTreatDoorAsWindow || D.m_bBroken)
            continue;
        m_Doors[m_Doors.Length] = D;
        m_Gone[m_Gone.Length] = 0;
        m_Fallen[m_Fallen.Length] = 0;
        m_Bare[m_Bare.Length] = 0;
        nDoors++;
        nParts += AddParts(D);
    }
    log("[Zone] built doors=" $ nDoors @ "parts=" $ nParts);
    RemovePackParts();
    m_iPackPass = 0;
    SetTimer(1.0, false);
}

// The pack places its parts from its player controller's start and reset, which may run after our build.
event Timer()
{
    RemovePackParts();
    m_iPackPass++;
    if (m_iPackPass == 1)
        SetTimer(2.0, false);
}

function int RemovePackParts()
{
    local Actor A;
    local int n;

    foreach DynamicActors(class'Actor', A)
    {
        if (A.IsA('SDDoorActor'))
        {
            A.Destroy();
            n++;
        }
    }
    log("[Zone] pack_parts removed=" $ n);
    return n;
}

function int AddParts(R6IORotatingDoor D)
{
    local SmartTargetDoorZone Z;
    local int i, n, iZone, iSide;

    for (i = 0; i < class'SmartTargetDoorZone'.static.PartCount(); i++)
    {
        iZone = class'SmartTargetDoorZone'.static.PartZone(i);
        iSide = class'SmartTargetDoorZone'.static.PartSide(i);
        Z = Spawn(class'SmartTargetDoorZone', self, , class'SmartTargetDoorZone'.static.PartPos(D, iZone, iSide), D.Rotation, true);
        if (Z == None)
            continue;
        Z.Init(D, iZone, iSide, self);
        n++;
    }
    return n;
}

function int Index(R6IORotatingDoor D)
{
    local int i;

    for (i = 0; i < m_Doors.Length; i++)
        if (m_Doors[i] == D)
            return i;
    return -1;
}

function int Gone(R6IORotatingDoor D)
{
    local int i;

    i = Index(D);
    if (i < 0)
        return 0;
    return m_Gone[i];
}

// Marks zones gone without a hit (test scaffolding and restarts of an order); no result is applied.
function MarkGone(R6IORotatingDoor D, int iBits)
{
    local int i;

    i = Index(D);
    if (i >= 0)
        m_Gone[i] = m_Gone[i] | iBits;
}

function RemoveParts(R6IORotatingDoor D)
{
    local SmartTargetDoorZone Z;
    local SmartTargetDoorHole H;
    local int i;

    i = Index(D);
    if (i >= 0)
        m_Bare[i] = 1;

    foreach DynamicActors(class'SmartTargetDoorZone', Z)
        if (Z.m_Door == D)
            Z.Destroy();
    foreach DynamicActors(class'SmartTargetDoorHole', H)
        if (H.m_Door == D)
            H.Destroy();
}

// The latch's hole, one decal on each face of the leaf, 16 uu out from the latch zone and facing it:
// spawned before the hit swings the leaf; each puts itself back at the latch while the leaf moves
// (SmartTargetDoorHole.Tick, fix pass 6).
function Holes(R6IORotatingDoor D)
{
    local SmartTargetDoorHole H;
    local vector C, n;
    local int k, nMade;
    local Texture T;
    local string sTex;

    C = class'SmartTargetDoorZone'.static.Pos(D, Z_LATCH);
    n = class'SmartTargetDoorZone'.static.FrontNormal(D);
    for (k = -1; k <= 1; k += 2)
    {
        H = Spawn(class'SmartTargetDoorHole', , , C + float(k) * 16.0 * n , rotator(-float(k) * n));
        if (H != None)
        {
            H.m_Door = D;
            H.m_iSide = k;
            // A leaf already turned (a door standing open) gets the turned leaf's placement at once.
            if (class'SmartTargetDoorHole'.static.Turned(D))
                H.Place();
            else
                H.m_rPlacedFor = D.Rotation;
            nMade++;
        }
    }
    // The decal texture's state when the holes are made (fix pass 4: its draws had no texture bound on Island_Dawn).
    T = Texture(class'SmartTargetDoorHole'.default.ProjTexture);
    if (T != None)
        sTex = "fmt=" $ int(T.Format) @ "usize=" $ T.USize @ "vsize=" $ T.VSize @ "name=" $ T.Name @ "clamp=" $ int(T.UClampMode) $ "/" $ int(T.VClampMode);
    else
        sTex = "none";
    log("[Zone] hole door=" $ D.Name @ "faces=" $ nMade @ "relative=" $ class'SmartTargetDoorHole'.default.m_bRelative @ "at=" $ C @ "tex " $ sTex);
}

// A refusal is logged once per door, zone and reason within a shell (the pellets of one shell touch together).
function Refuse(R6IORotatingDoor D, int iZone, string sWhy)
{
    local string sKey;

    sKey = D.Name $ "/" $ iZone $ "/" $ sWhy;
    if (sKey == m_sLastRefused && Level.TimeSeconds - m_fLastRefusedAt < 0.2)
        return;
    m_sLastRefused = sKey;
    m_fLastRefusedAt = Level.TimeSeconds;
    log("[Zone] refused door=" $ D.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(iZone) @ "why=" $ sWhy);
}

// From a part's Touch: Bullet is the bullet that touched it.
function Hit(SmartTargetDoorZone Z, Pawn Shooter, Actor Bullet)
{
    local R6IORotatingDoor D;
    local int i, iWhat;
    local float fDist;
    local bool bToward;

    D = Z.m_Door;
    if (D == None)
        return;
    if (Level.NetMode != NM_Standalone)
    {
        Refuse(D, Z.m_iZone, "netmode");
        return;
    }
    if (D.m_bBroken)
    {
        Refuse(D, Z.m_iZone, "broken");
        RemoveParts(D);
        return;
    }
    if (Shooter == None || !Shooter.IsAlive())
    {
        Refuse(D, Z.m_iZone, "shooter");
        return;
    }
    if (Shooter.EngineWeapon == None || int(Shooter.EngineWeapon.m_eWeaponType) != 3)
    {
        Refuse(D, Z.m_iZone, "weapon");
        return;
    }
    fDist = VSize(class'SmartTargetDoorZone'.static.Flat(Shooter.Location - Z.Location));
    if (fDist >= 220.0)
    {
        Refuse(D, Z.m_iZone, "range");
        return;
    }
    i = Index(D);
    if (i < 0)
        return;
    if ((m_Gone[i] & Z.m_iZone) != 0)
    {
        Refuse(D, Z.m_iZone, "gone");
        return;
    }
    m_Gone[i] = m_Gone[i] | Z.m_iZone;
    log("[Zone] hit door=" $ D.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(Z.m_iZone) @ "by=" $ Shooter.Name
        @ "face=" $ class'SmartTargetDoorZone'.static.FaceWord(D, Shooter.Location) @ "dist=" $ int(fDist) @ "gone=" $ m_Gone[i]);
    Burst(D, Z);
    bToward = class'SmartTargetDoorKit'.static.SwingsToward(D, class'SmartTargetDoorKit'.static.IntoRoom(D, Shooter.Location));
    iWhat = Result(m_Gone[i], Z.m_iZone, D.m_bIsDoorClosed, bToward, m_Fallen[i] != 0);
    log("[Zone] result door=" $ D.Name @ "what=" $ ResultWord(iWhat));
    Apply(i, iWhat, Z, Shooter, Bullet);
}

// The indicator's query: 0, or the Z_* of the zone whose part the eye's aim line meets first, for a door that still
// has its parts and whose zone is within 220 uu flat of P, when P holds a shotgun (weapon type 3) and nothing but that door's own leaf
// lies between the eye and the part (one trace). Pure geometry against the parts' places and sizes; the doors
// near the player are a list refreshed every 0.5 s.
function int ZoneUnderAim(Pawn P, out R6IORotatingDoor D)
{
    local vector E, Dir, C, vEnd, vHit, vN;
    local rotator R;
    local float t, tBest;
    local int i, k, iZone, iBest;
    local R6IORotatingDoor Best;
    local Actor H;

    D = None;
    if (P == None || P.EngineWeapon == None || int(P.EngineWeapon.m_eWeaponType) != 3 || !m_bBuilt)
        return 0;
    if (Level.TimeSeconds >= m_fNearAt || Level.TimeSeconds < m_fNearAt - 1.0)
        RefreshNear(P);
    E = P.Location + P.EyePosition();
    R = P.GetViewRotation();
    Dir = vector(R);
    tBest = 1000000.0;
    for (i = 0; i < m_Near.Length; i++)
    {
        if (m_Near[i] == None || m_Near[i].m_bBroken || m_Bare[m_NearIdx[i]] != 0)
            continue;
        for (k = 0; k < class'SmartTargetDoorZone'.static.PartCount(); k++)
        {
            iZone = class'SmartTargetDoorZone'.static.PartZone(k);
            // The reach is the rule's: the part's own place (Hit measures to Z.Location), not the zone's centre.
            C = class'SmartTargetDoorZone'.static.PartPos(m_Near[i], iZone, class'SmartTargetDoorZone'.static.PartSide(k));
            if (VSize(class'SmartTargetDoorZone'.static.Flat(C - P.Location)) >= 220.0)
                continue;
            t = RayCylinder(E, Dir, C, class'SmartTargetDoorZone'.static.Radius(iZone), class'SmartTargetDoorZone'.static.HalfHeight(iZone));
            if (t >= 0.0 && t < tBest)
            {
                tBest = t;
                iBest = iZone;
                Best = m_Near[i];
            }
        }
    }
    if (Best == None)
        return 0;
    vEnd = E + tBest * Dir;
    H = P.Trace(vHit, vN, vEnd, E, true);
    if (H != None && H != Best)
        return 0;
    D = Best;
    return iBest;
}

// The doors whose hinge line is within 360 uu flat of P (a zone 220 uu away on a 128 uu leaf).
function RefreshNear(Pawn P)
{
    local int i;

    m_fNearAt = Level.TimeSeconds + 0.5;
    m_Near.Remove(0, m_Near.Length);
    m_NearIdx.Remove(0, m_NearIdx.Length);
    for (i = 0; i < m_Doors.Length; i++)
        if (m_Doors[i] != None && VSize(class'SmartTargetDoorZone'.static.Flat(m_Doors[i].Location - P.Location)) < 360.0)
        {
            m_NearIdx[m_Near.Length] = i;
            m_Near[m_Near.Length] = m_Doors[i];
        }
}

// The distance along the unit ray (E, Dir) to where it enters the vertical cylinder at C (radius fR, half height
// fH), -1 when it misses or the cylinder is behind the eye.
static function float RayCylinder(vector E, vector Dir, vector C, float fR, float fH)
{
    local float a, b, c2, disc, t0, t1, z0, z1, tmp;

    // Across: |(E - C).xy + t Dir.xy| = fR.
    a = Dir.X * Dir.X + Dir.Y * Dir.Y;
    b = 2.0 * ((E.X - C.X) * Dir.X + (E.Y - C.Y) * Dir.Y);
    c2 = (E.X - C.X) * (E.X - C.X) + (E.Y - C.Y) * (E.Y - C.Y) - fR * fR;
    if (a < 0.000001)
    {
        if (c2 > 0.0)
            return -1.0;
        t0 = -1000000.0;
        t1 = 1000000.0;
    }
    else
    {
        disc = b * b - 4.0 * a * c2;
        if (disc < 0.0)
            return -1.0;
        t0 = (-b - Sqrt(disc)) / (2.0 * a);
        t1 = (-b + Sqrt(disc)) / (2.0 * a);
    }
    // Along: C.Z - fH <= E.Z + t Dir.Z <= C.Z + fH.
    if (Abs(Dir.Z) < 0.000001)
    {
        if (Abs(E.Z - C.Z) > fH)
            return -1.0;
    }
    else
    {
        z0 = (C.Z - fH - E.Z) / Dir.Z;
        z1 = (C.Z + fH - E.Z) / Dir.Z;
        if (z0 > z1)
        {
            tmp = z0;
            z0 = z1;
            z1 = tmp;
        }
        t0 = FMax(t0, z0);
        t1 = FMin(t1, z1);
    }
    if (t0 > t1 || t1 < 0.0)
        return -1.0;
    return FMax(t0, 0.0);
}

// A small stock impact effect at the part: no new art, no sound of its own, no noise for the AI.
function Burst(R6IORotatingDoor D, SmartTargetDoorZone Z)
{
    if (m_BurstClass == None)
        m_BurstClass = class<Actor>(DynamicLoadObject("R6SFX.R6WoodImpact", class'Class', true));
    m_vLastBurst = class'SmartTargetDoorZone'.static.Pos(D, Z.m_iZone);
    if (m_BurstClass != None)
        Spawn(m_BurstClass, , , m_vLastBurst, D.Rotation);
    log("[Zone] burst door=" $ D.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(Z.m_iZone) @ "effect=" $ m_BurstClass);
}

function Apply(int i, int iWhat, SmartTargetDoorZone Z, Pawn Shooter, Actor Bullet)
{
    local R6IORotatingDoor D;
    local int iPen;

    D = m_Doors[i];
    if (iWhat == R_LATCH_OPEN || iWhat == R_LATCH_UNLOCKED)
    {
        Holes(D);
        D.UnlockDoor();
        D.m_iCurrentLockHP = 0;
        if (iWhat == R_LATCH_OPEN)
        {
            // The stock lock break's push (R6IORotatingDoor.R6TakeDamage at lock 0).
            iPen = 1;
            if (R6Bullet(Bullet) != None)
                iPen = Max(R6Bullet(Bullet).m_iPenetrationFactor, 1);
            D.OpenDoorWhenHit(class'SmartTargetDoorZone'.static.Pos(D, Z_LATCH), Bullet.Velocity, 2048 * iPen, false);
        }
    }
    else if (iWhat == R_FALL)
    {
        m_Fallen[i] = 1;
        RemoveParts(D);
        class'SmartTargetDoorFall'.static.Drop(self, D, Shooter);
    }
}

// The result table, pure. iGoneAfter: the zones gone after this hit; iZone: the zone this hit took.
static function int Result(int iGoneAfter, int iZone, bool bShut, bool bToward, bool bFallen)
{
    if (bFallen)
        return R_NONE;
    if ((iGoneAfter & ALL_ZONES) == ALL_ZONES)
        return R_FALL;
    if (iZone != Z_LATCH)
        return R_NONE;
    // The lock goes on either swing, and on a door standing open too.
    if (bToward || !bShut)
        return R_LATCH_UNLOCKED;
    return R_LATCH_OPEN;
}

static function string ResultWord(int iWhat)
{
    switch (iWhat)
    {
        case R_LATCH_OPEN: return "latch_open";
        case R_LATCH_UNLOCKED: return "latch_unlocked";
        case R_FALL: return "fall";
    }
    return "none";
}

// The in-mission restart: every door's bits go; the parts delete themselves (m_bDeleteOnReset); the next Get
// builds them again.
function FirstPassReset()
{
    m_Doors.Remove(0, m_Doors.Length);
    m_Gone.Remove(0, m_Gone.Length);
    m_Fallen.Remove(0, m_Fallen.Length);
    m_Bare.Remove(0, m_Bare.Length);
    m_Near.Remove(0, m_Near.Length);
    m_NearIdx.Remove(0, m_NearIdx.Length);
    m_fNearAt = 0.0;
    m_bBuilt = false;
    m_CA = None;
    SetTimer(0.0, false);
    log("[Zone] reset");
    super.FirstPassReset();
}

static function Row(int iGone, int iZone, bool bShut, bool bToward, bool bFallen)
{
    log("[SmartTarget] zone-test result gone=" $ iGone @ "zone=" $ iZone @ "shut=" $ int(bShut) @ "toward=" $ int(bToward)
        @ "fallen=" $ int(bFallen) $ ":" @ ResultWord(Result(iGone, iZone, bShut, bToward, bFallen)));
}

// One row per case of the table (the install self-test).
static function SelfTest()
{
    Row(1, 1, true, false, false);
    Row(1, 1, true, true, false);
    Row(1, 1, false, false, false);
    Row(2, 2, true, false, false);
    Row(6, 4, true, false, false);
    Row(3, 1, true, false, false);
    Row(5, 1, true, true, false);
    // L-T-B
    Row(3, 2, false, false, false);
    Row(7, 4, false, false, false);
    // T-B-L
    Row(6, 4, true, true, false);
    Row(7, 1, true, true, false);
    // B-L-T
    Row(5, 1, true, false, false);
    Row(7, 2, false, false, false);
    // A fallen door
    Row(7, 1, false, false, true);
}

defaultproperties
{
    bHidden=true
    bAlwaysTick=false
    RemoteRole=ROLE_None
    bCollideActors=false
    bBlockActors=false
    bBlockPlayers=false
    m_bDeleteOnReset=false
}
