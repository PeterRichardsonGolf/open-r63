//=============================================================================
// SmartTargetDoorZoneTest: test scaffolding for the door zone tests (game_door_zones.rs). Nothing in a normal game
// calls it. Every line starts with "[ZoneTest]".
//   CmdZoneDoor_EX           the next test door model (Bank's panelled front door, then an oval-glass door): the
//                            closed door of that mesh nearest to where the player first stood; it is the test door,
//                            locked with a lock no shell takes (it stays shut and still)
//   CmdZoneSpawn_EX          the zone parts of the test's own on the test door, in place of any the zone rule
//                            put there (no manager: touches are logged only)
//   CmdZoneNext_EX           the next zone to aim at: latch, top hinge, bottom hinge, latch...
//   CmdZoneFace_EX           the player 150 uu out from the zone on the leaf's front face, aimed at the zone, his
//                            weapon's clip refilled
//   CmdZoneFaceBack_EX       the same on the back face
//   CmdZoneBullets_EX        logs where the player's last pellets started and stopped
//   CmdZoneAim_EX            re-aims the player at the picked zone from his eye as drawn now (a few frames after a face)
//   CmdZoneFaceAway_EX / CmdZoneFaceToward_EX  the face from which the door swings away from / toward the player
//   CmdZoneFaceFar_EX        as CmdZoneFaceAway_EX from 400 uu
//   CmdZoneDoorProbe_EX      logs the test door's state and every door's zones gone
//   CmdZoneFrag_EX           a frag grenade at rest in front of the test door's latch
//   CmdZoneBreakLoud_EX      the stock explosive break of the test door
//   CmdZoneRemoveParts_EX    removes the test door's zone parts
//   CmdZoneMarkLatch_EX      marks the test door's latch gone (no hit)
//   CmdZoneHitBoth_EX        both hinge parts of the test door hit by the player in one frame
//   CmdZoneTerro_EX          the nearest terrorist, with a stock pump shotgun 150 uu from the test door's latch, hits it
//   CmdZoneScene_EX / CmdZoneSceneB_EX  logs the next scene marker of zones_rule.txt / zones_pair.txt
//   CmdZoneSceneFall_EX      the shell fall run's scene markers (fall_front, fall_back, restart)
//   CmdZoneSceneAids_EX      the aid fall run's scene markers (charge, open, walk, steps, corridor)
//   CmdZoneFallProbe_EX      logs the test door after a fall (by name, so it works after a restart)
//   CmdZoneDropNow_EX        drops the test door as a fall away from the player would (all zones marked gone)
//   CmdZoneSteps_EX          drops the door with the deepest floor drop (8 uu or more) where its leaf lands
//   CmdZoneCorridor_EX       drops the door whose arc is blocked the earliest from one side
//   CmdZoneWalk_EX           the player before the test door line, facing through it
//   CmdZoneCensus_EX         logs the doors the rule holds and every zone part, slab and pack part in the level
//   CmdZoneSceneC_EX         the pack run's scene markers (pack_start, pack_rule, restarts)
//   CmdZoneSafe_EX           the player cannot be hurt and the mission cannot end (God, ToggleObjectiveMgr), and
//                            no terrorist sees or hears him (the stock PlayerInvisible flags): their rounds would
//                            stop or push the test door (R6IORotatingDoor.OpenDoorWhenHit)
//   CmdZoneSwing_EX          swings the test door to 60 degrees (its own gradual open)
//   CmdZoneProbe_EX          logs each zone part's position against SmartTargetDoorZone.PartPos for its door's yaw now
//   CmdZoneHudOff_EX         the stock HUD option "action icon" off (pressed again: on)
//   CmdZoneHudHide_EX        the zone indicator off (pressed again: on), the stock icon untouched
//   CmdZonePistol_EX / CmdZonePrimary_EX  the player's pistol / primary in hand
//   CmdZoneFaceWall_EX       the player beside the test door, aimed at the latch's part on the far face through the
//                            wall beside the door (CmdZoneAim_EX then aims at that part)
//   CmdZonePartner_EX        the test door becomes the other leaf of its pair (the latches face each other)
//   CmdZoneFaceNear_EX       as CmdZoneFaceAway_EX from 60 uu
//   CmdZoneIsland_EX         the next Island_Dawn door of our 12-05 play marks (R6IORotatingDoor22, 23: a pair;
//                            24: over stairs), at the leaf yaw it had when it fell there, dropped away from the side
//                            it was shot from (the player is put on that side first)
//   CmdZoneSceneIsland_EX    the island fall run's scene markers (island_22, island_23, island_24)
//   CmdTestTrackProbe_EX     logs what the CE pack's R6FluidCamera still tracks of the terrorists, and terrorist controllers
//                            left without a pawn (read it in the frame of CmdTestNoTerro_EX)
//   CmdZoneDecalProbe_EX     logs every projector and other non-pawn actor within 300 uu of the test door
//   CmdZoneDecalClear_EX     removes the projectors within 300 uu of the test door that are not ours or shadows
//   CmdZoneHoleReattach_EX   the test door's hole decals detached and attached again where they stand
//   CmdZoneHoleToggle_EX     the test door's hole decals detached (again: placed and attached)
//   CmdZoneSwing90_EX        the test door opened to 90 degrees by its own open
//   CmdTestKillBloodOn_EX    R6ModernHandling's kill blood switched on (the pack ships it off)
//   CmdZoneSlabProbe_EX      checks the slab of the test door against the world, from the leaf's own measured
//                            extents (measured by every drop aid before the break) and the slab's drawn pose only:
//                            a grid on the leaf's mid plane; a point in solid, a point under a surface (buried), a
//                            grid edge that a world trace crosses (cut), and each point's height over what is under it
//=============================================================================
class SmartTargetDoorZoneTest extends Object abstract;

var int m_iModel;
var int m_iZone;
var int m_iScene;
var int m_iSceneB;
var int m_iSceneC;
var string m_sDoor;
var vector m_vWalkN;   // the door normal the walk started on (the probe's depth after it)
var bool m_bRef;
var vector m_vRef;
var float m_fFaceAt;     // Face's own eye: the player's location and eye offset right after a Face, for an Aim in the same frame
var vector m_vFaceLoc;
var vector m_vFaceOff;
var int m_iAimPart;    // CmdZoneAim_EX aims at the zone's centre (0) or at its part on that side (1 / -1: CmdZoneFaceWall_EX)
var int m_iIsland;
var int m_iIslandHole;   // CmdZoneIslandHole_EX: the next of our Island_Dawn latch doors
var int m_iSceneI;
// The test door's leaf as measured by traces before a drop, in the door's frame at that moment (uu): its length
// from the hinge along the leaf, its top and bottom against the door's location, the centre of its thickness
// along the front normal and its thickness.
var float m_fLeafW, m_fLeafTop, m_fLeafBot, m_fLeafC, m_fLeafT;
var string m_sLeafDoor;    // the door those were measured on
var bool m_bHolesOff;      // CmdZoneHoleToggle_EX: the test door's hole decals detached

static function string Model(int i)
{
    switch (i)
    {
        case 0: return "Bank_Door_04_R";
        case 1: return "Bank_Door_03_L";
        case 2: return "Bank_Door_04_L";
    }
    return "Bank_Door_03_R";
}

static function PickDoor(SmartTargetCA CA)
{
    local R6IORotatingDoor D, Best;
    local float f, fBest;
    local string sWant;

    if (!default.m_bRef)
    {
        default.m_bRef = true;
        default.m_vRef = CA.m_Player.m_pawn.Location;
    }
    sWant = Model(default.m_iModel);
    default.m_iModel = (default.m_iModel + 1) % 4;
    default.m_iZone = 0;
    fBest = 1000000.0;
    foreach CA.m_Player.DynamicActors(class'R6IORotatingDoor', D)
    {
        if (D.m_bTreatDoorAsWindow || D.m_bBroken || !D.m_bIsDoorClosed || InStr(string(D.StaticMesh), sWant) < 0)
            continue;
        f = VSize(D.Location - default.m_vRef);
        if (f < fBest)
        {
            fBest = f;
            Best = D;
        }
    }
    CA.m_BreachTestDoor = Best;
    if (Best == None)
    {
        log("[ZoneTest] door none want=" $ sWant);
        return;
    }
    default.m_sDoor = string(Best.Name);
    // A lock no shell takes: the stock lock band never unlocks it and a shut door is never pushed, so the leaf
    // stays where the next aim expects it.
    Best.m_bIsDoorLocked = true;
    Best.m_iCurrentLockHP = 1000000;
    Best.SetDoorState(Best.m_bIsDoorClosed);
    log("[ZoneTest] door name=" $ Best.Name @ "mesh=" $ Best.StaticMesh @ "loc=" $ Best.Location @ "yaw=" $ Best.Rotation.Yaw
        @ "cw=" $ Best.m_bIsOpeningClockWise @ "locked=" $ Best.m_bIsDoorLocked);
}

static function SpawnParts(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local SmartTargetDoorZone Z;
    local int i, iZone, iSide;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    // Only the test's own parts on this door: none of the zone rule's.
    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorZone', Z)
        if (Z.m_Door == D)
            Z.Destroy();
    for (i = 0; i < class'SmartTargetDoorZone'.static.PartCount(); i++)
    {
        iZone = class'SmartTargetDoorZone'.static.PartZone(i);
        iSide = class'SmartTargetDoorZone'.static.PartSide(i);
        Z = CA.m_Player.Spawn(class'SmartTargetDoorZone', , , class'SmartTargetDoorZone'.static.PartPos(D, iZone, iSide), D.Rotation, true);
        if (Z != None)
            Z.Init(D, iZone, iSide, None);
        log("[ZoneTest] spawn door=" $ D.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(iZone) @ "side=" $ iSide @ "part=" $ Z
            @ "base=" $ Z.Base @ "radius=" $ Z.CollisionRadius @ "half_h=" $ Z.CollisionHeight);
    }
}

static function NextZone()
{
    if (default.m_iZone == 0 || default.m_iZone >= 4)
        default.m_iZone = 1;
    else
        default.m_iZone = default.m_iZone << 1;
    log("[ZoneTest] next zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(default.m_iZone));
}

// The player on one face of the leaf, 150 uu out from the zone (or a little nearer or farther when that spot is
// taken), standing on the door's floor, aimed at the zone; his clip refilled.
static function Face(SmartTargetCA CA, int iMode, optional float fFar)
{
    local R6IORotatingDoor D;
    local Pawn P;
    local vector Z, n, vSpot, vEye, vOff;
    local rotator R;
    local bool bOk;
    local int i, iClip;
    local float fOut;
    local Actor H;
    local vector vHit, vHitN, vFirst;
    local string sLos;
    local bool bFirst;

    D = CA.m_BreachTestDoor;
    P = CA.m_Player.m_pawn;
    if (D == None || default.m_iZone == 0)
        return;
    default.m_iAimPart = 0;
    Z = class'SmartTargetDoorZone'.static.Pos(D, default.m_iZone);
    n = class'SmartTargetDoorZone'.static.FrontNormal(D);
    if (iMode == 1)
        n = -n;
    // Away / toward: the side from which the door swings away from / toward the shooter.
    if (iMode >= 2 && class'SmartTargetDoorKit'.static.SwingsToward(D, class'SmartTargetDoorKit'.static.IntoRoom(D, D.Location + 64.0 * class'SmartTargetDoorKit'.static.LatchDir(D) + 100.0 * n)) != (iMode == 3))
        n = -n;
    // The player's eye offset before the move: R6Pawn.EyePosition is the last drawn eye minus the location, so
    // right after a SetLocation it still points at the old spot.
    vOff = P.EyePosition();
    // The spot must be a place he can stand (SetLocation takes any) with a clear line to the zone: nothing but the door
    // and its parts between his eye and it (fix pass 4: a spot 420 uu out was in the jungle outside the building and
    // the first line ran into a wall). A far spot steps nearer by 40 uu, a near one tries 90 and 70 as well.
    for (i = 0; i < 10 && !bOk; i++)
    {
        fOut = 150.0 - 20.0 * float(i);
        if (i == 3)
            fOut = 180.0;
        if (i > 3)
            fOut = 150.0 - 20.0 * float(i - 1);
        if (fFar > 0.0)
            fOut = fFar - 40.0 * float(i);
        if (fOut < 60.0)
            break;
        vSpot = class'SmartTargetDoorZone'.static.Flat(Z) + fOut * n;
        vSpot.Z = D.Location.Z - 114.0 + P.CollisionHeight + 4.0;
        if (!P.SetLocation(vSpot))
            continue;
        if (!bFirst)
        {
            bFirst = true;
            vFirst = P.Location;
        }
        H = P.Trace(vHit, vHitN, Z, P.Location + vOff, true);
        bOk = (H == None || H == D || SmartTargetDoorZone(H) != None);
        sLos = string(H);
    }
    // No spot has a clear line: the first place he could stand (the old behaviour), logged with los=False.
    if (!bOk && bFirst)
        P.SetLocation(vFirst);
    default.m_fFaceAt = P.Level.TimeSeconds;
    default.m_vFaceLoc = P.Location;
    default.m_vFaceOff = vOff;
    vEye = P.Location + vOff;
    R = rotator(Z - vEye);
    R.Roll = 0;
    CA.m_Player.SetRotation(R);
    CA.m_Player.ClientSetRotation(R);
    P.SetRotation(R);
    iClip = -1;
    if (P.EngineWeapon != None)
    {
        iClip = P.EngineWeapon.NumberOfBulletsLeftInClip();
        P.EngineWeapon.FullCurrentClip();
    }
    log("[ZoneTest] face door=" $ D.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(default.m_iZone)
        @ "face=" $ class'SmartTargetDoorZone'.static.FaceWord(D, P.Location) @ "ok=" $ (bOk || bFirst) @ "los=" $ bOk @ "los_hit=" $ sLos @ "out=" $ int(fOut)
        @ "swing=" $ class'SmartTargetDoorKit'.static.SwingWord(class'SmartTargetDoorKit'.static.SwingsToward(D, class'SmartTargetDoorKit'.static.IntoRoom(D, P.Location)))
        @ "deg=" $ class'SmartTargetDoorKit'.static.OpeningDeg(D) @ "weapon_type=" $ int(P.EngineWeapon.m_eWeaponType)
        @ "clip_before=" $ iClip @ "clip=" $ P.EngineWeapon.NumberOfBulletsLeftInClip() @ "weapon_state=" $ P.EngineWeapon.GetStateName()
        @ "set=" $ R @ "view=" $ CA.m_Player.Rotation @ "door_hp=" $ D.m_iCurrentHitPoints @ "lock_hp=" $ D.m_iCurrentLockHP @ "changing=" $ R6Pawn(P).m_bChangingWeapon @ "reloading=" $ R6Pawn(P).m_bReloadingWeapon @ "alive=" $ P.IsAlive());
}

// Re-aims the player at the picked zone from his eye as drawn now (pressed a few frames after a face aid: the eye
// offset R6Pawn.EyePosition gives is only fresh once a frame has been drawn at the new spot).
static function Aim(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local Pawn P;
    local vector Z, vHit, vN, vEyeAt;
    local rotator R;
    local Actor H;

    D = CA.m_BreachTestDoor;
    P = CA.m_Player.m_pawn;
    if (D == None || default.m_iZone == 0)
        return;
    Z = class'SmartTargetDoorZone'.static.Pos(D, default.m_iZone);
    if (default.m_iAimPart != 0)
        Z = class'SmartTargetDoorZone'.static.PartPos(D, default.m_iZone, default.m_iAimPart);
    // Right after a Face (the test list's aids run in one frame) R6Pawn.EyePosition is the last DRAWN eye, still at the old
    // spot: use the eye offset Face kept while the player has not moved since.
    vEyeAt = P.Location + P.EyePosition();
    // Only in the very tick of the Face: any frame later the drawn eye is fresh (and the kept offset is the stale one).
    if (VSize(P.Location - default.m_vFaceLoc) < 1.0 && Abs(P.Level.TimeSeconds - default.m_fFaceAt) < 0.001)
        vEyeAt = P.Location + default.m_vFaceOff;
    R = rotator(Z - vEyeAt);
    R.Roll = 0;
    CA.m_Player.SetRotation(R);
    CA.m_Player.ClientSetRotation(R);
    P.SetRotation(R);
    H = P.Trace(vHit, vN, Z, vEyeAt, true);
    log("[ZoneTest] aim door=" $ D.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(default.m_iZone) @ "set=" $ R
        @ "eye=" $ vEyeAt @ "at=" $ Z @ "trace_hit=" $ H @ "trace_at=" $ vHit @ "short=" $ VSize(Z - vHit));
}

static function Swing(SmartTargetCA CA)
{
    local R6IORotatingDoor D;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    D.UnlockDoor();
    D.m_iCurrentLockHP = 0;
    class'SmartTargetDoorKit'.static.Crack(D, 60.0, 1.0, None);
    log("[ZoneTest] swing door=" $ D.Name @ "to=60");
}

static function Probe(SmartTargetCA CA)
{
    local SmartTargetDoorZone Z;

    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorZone', Z)
    {
        if (Z.m_Door == None)
            continue;
        log("[ZoneTest] part door=" $ Z.m_Door.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(Z.m_iZone)
            @ "deg=" $ class'SmartTargetDoorKit'.static.OpeningDeg(Z.m_Door)
            @ "side=" $ Z.m_iSide @ "off=" $ VSize(Z.Location - class'SmartTargetDoorZone'.static.PartPos(Z.m_Door, Z.m_iZone, Z.m_iSide)) @ "at=" $ Z.Location
            @ "base=" $ Z.Base @ "collide=" $ Z.bCollideActors);
    }
}

// Every pool bullet the player fired from where he stands now: where it started, where it stopped, its heading.
static function Bullets(SmartTargetCA CA)
{
    local R6Bullet B;
    local vector E;

    E = CA.m_Player.m_pawn.Location + CA.m_Player.m_pawn.EyePosition();
    log("[ZoneTest] pellets eye=" $ E @ "view=" $ CA.m_Player.Rotation);
    foreach CA.m_Player.AllActors(class'R6Bullet', B)
        if (B.Instigator == CA.m_Player.m_pawn && VSize(B.m_vSpawnedPosition - E) < 200.0)
            log("[ZoneTest] pellet" @ B.Name @ "from=" $ B.m_vSpawnedPosition @ "at=" $ B.Location @ "dir=" $ rotator(B.Location - B.m_vSpawnedPosition)
                @ "vel=" $ B.Velocity @ "gone=" $ B.m_bBulletIsGone @ "deact=" $ B.m_bBulletDeactivated @ "collide=" $ B.bCollideActors @ "phys=" $ B.Physics);
}

static function SmartTargetDoorZones Zones(SmartTargetCA CA)
{
    return class'SmartTargetDoorZones'.static.Get(CA);
}

// The test door's state: opening, lock, parts on it, burst effects within 30 uu of its zones, the zones gone.
static function DoorProbe(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local SmartTargetDoorZone Z;
    local Actor A;
    local SmartTargetDoorZones M;
    local int nParts, nFx, i, nHoles, nRel, nFresh;
    local float fErr, fE;
    local vector C, vN;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    M = Zones(CA);
    // The latch hole decals (SmartTargetDoorHole, by name) of this door: they swing with the leaf, so they are no longer
    // where the last burst was once it opens (fix pass 4).
    foreach CA.m_Player.DynamicActors(class'Actor', A)
        if (A.IsA('SmartTargetDoorHole') && SmartTargetDoorHole(A).m_Door == D)
        {
            nHoles++;
            // Fix pass 6: a decal riding the leaf through the engine's relative projection, or one not attached afresh for
            // the leaf's pose now, draws its hole away from the latch once the leaf has moved.
            if (SmartTargetDoorHole(A).m_bRelative)
                nRel++;
            if (SmartTargetDoorHole(A).m_rPlacedFor == D.Rotation)
                nFresh++;
        }
    // Fix pass 4: how far each of this door's hole decals sits from where the latch's face is NOW (the leaf
    // swings right after the shell that makes them): the worst of them, against the nearer of the two faces.
    C = class'SmartTargetDoorZone'.static.Pos(D, 1);
    vN = class'SmartTargetDoorZone'.static.FrontNormal(D);
    // Fix pass 6: on a leaf turned from its placed yaw the decal sits half its texture span lower (SmartTargetDoorHole).
    // hole_err measures the decal ACTORS against that same rule, so it only shows they follow the leaf: it cannot tell
    // whether the hole is DRAWN at the latch. The pixel assertions of game_test_list_aids (the hole near the latch, none
    // over it, on Island_Dawn and Bank swung leaves) are the real proof.
    if (class'SmartTargetDoorHole'.static.Turned(D))
        C.Z -= 128.0 * class'SmartTargetDoorHole'.default.DrawScale;
    foreach CA.m_Player.DynamicActors(class'Actor', A)
        if (A.IsA('SmartTargetDoorHole') && SmartTargetDoorHole(A).m_Door == D)
        {
            fE = FMin(VSize(A.Location - (C + 16.0 * vN)), VSize(A.Location - (C - 16.0 * vN)));
            if (fE > fErr)
                fErr = fE;
        }
    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorZone', Z)
        if (Z.m_Door == D)
            nParts++;
    if (M != None && M.m_BurstClass != None)
        foreach CA.m_Player.DynamicActors(M.m_BurstClass, A)
            if (VSize(A.Location - M.m_vLastBurst) < 30.0)
                nFx++;
    log("[ZoneTest] door_state door=" $ D.Name @ "deg=" $ class'SmartTargetDoorKit'.static.OpeningDeg(D) @ "lock_hp=" $ D.m_iCurrentLockHP
        @ "locked=" $ D.m_bIsDoorLocked @ "closed=" $ D.m_bIsDoorClosed @ "broken=" $ D.m_bBroken @ "parts=" $ nParts @ "effects=" $ nFx
        @ "gone=" $ M.Gone(D) @ "holes=" $ nHoles @ "hole_err=" $ int(fErr) @ "holes_relative=" $ nRel @ "holes_placed_now=" $ nFresh @ "yaw=" $ D.Rotation.Yaw @ "yaw_init=" $ D.m_iYawInit);
    if (M != None)
        for (i = 0; i < M.m_Doors.Length; i++)
            if (M.m_Gone[i] != 0)
                log("[ZoneTest] gone door=" $ M.m_Doors[i].Name @ "bits=" $ M.m_Gone[i]);
}

// A frag grenade at rest 60 uu in front of the test door's latch, on the player's side, his own.
static function Frag(SmartTargetCA CA)
{
    local class<Actor> C;
    local Actor G;
    local R6IORotatingDoor D;
    local vector n;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    C = class<Actor>(DynamicLoadObject("R6Weapons.R6FragGrenade", class'Class', true));
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, CA.m_Player.m_pawn.Location);
    if (C != None)
        G = CA.m_Player.Spawn(C, CA.m_Player.m_pawn, , class'SmartTargetDoorZone'.static.Pos(D, 1) - 60.0 * n, rotator(n));
    if (G != None)
        G.Instigator = CA.m_Player.m_pawn;
    log("[ZoneTest] frag" @ G @ "class=" $ C);
}

// The stock explosive break of the test door (a breaching charge's damage, bullet group 1).
static function BreakLoud(SmartTargetCA CA)
{
    local R6IORotatingDoor D;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    D.m_iCurrentLockHP = 0;
    D.R6TakeDamage(D.m_iHitPoints * 10 + 1000, D.m_iHitPoints * 10 + 1000, CA.m_Player.m_pawn, D.Location, vect(0,0,0), 10000, 1);
    log("[ZoneTest] loud break door=" $ D.Name @ "broken=" $ D.m_bBroken);
}

static function RemoveParts(SmartTargetCA CA)
{
    local SmartTargetDoorZone Z;
    local int n;

    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorZone', Z)
        if (Z.m_Door == CA.m_BreachTestDoor)
        {
            Z.Destroy();
            n++;
        }
    // The rule's own record of it (the indicator skips a door with no parts).
    if (Zones(CA) != None)
        Zones(CA).RemoveParts(CA.m_BreachTestDoor);
    log("[ZoneTest] parts removed door=" $ CA.m_BreachTestDoor.Name @ "n=" $ n);
}

static function MarkLatch(SmartTargetCA CA)
{
    if (CA.m_BreachTestDoor == None || Zones(CA) == None)
        return;
    Zones(CA).MarkGone(CA.m_BreachTestDoor, 1);
    log("[ZoneTest] latch marked door=" $ CA.m_BreachTestDoor.Name @ "gone=" $ Zones(CA).Gone(CA.m_BreachTestDoor));
}

// Both hinge parts of the test door hit in one frame by the player (as one shell whose pellets touch both).
static function HitBoth(SmartTargetCA CA)
{
    local SmartTargetDoorZone Z;
    local SmartTargetDoorZones M;

    M = Zones(CA);
    if (M == None)
        return;
    log("[ZoneTest] hit both door=" $ CA.m_BreachTestDoor.Name);
    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorZone', Z)
        if (Z.m_Door == CA.m_BreachTestDoor && Z.m_iZone != 1)
            M.Hit(Z, CA.m_Player.m_pawn, CA.m_Player.m_pawn);
}

// The nearest live terrorist, put 150 uu out from the test door's latch on the side it swings away from, gets a stock
// pump shotgun in hand, and his hit on the latch part goes to the zone rule (the AI's own fire call right after a
// teleport fires from where he stood before: the touch path itself is the player's, the same native bullets).
static function Terro(SmartTargetCA CA)
{
    local R6Terrorist T, Best;
    local R6IORotatingDoor D;
    local vector Z, n, vEye;
    local rotator R;
    local float f, fBest;
    local R6EngineWeapon W;
    local bool bOk;
    local SmartTargetDoorZone ZP;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    fBest = 1000000.0;
    foreach CA.m_Player.DynamicActors(class'R6Terrorist', T)
    {
        if (!T.IsAlive())
            continue;
        f = VSize(T.Location - D.Location);
        if (f < fBest)
        {
            fBest = f;
            Best = T;
        }
    }
    if (Best == None)
    {
        log("[ZoneTest] terro none");
        return;
    }
    Z = class'SmartTargetDoorZone'.static.Pos(D, 1);
    n = -class'SmartTargetDoorKit'.static.IntoRoom(D, CA.m_Player.m_pawn.Location);
    vEye = class'SmartTargetDoorZone'.static.Flat(Z) + 150.0 * n;
    vEye.Z = D.Location.Z - 114.0 + Best.CollisionHeight + 4.0;
    bOk = Best.SetLocation(vEye);
    if (Best.m_WeaponsCarried[0] != None)
    {
        Best.m_WeaponsCarried[0].Destroy();
        Best.m_WeaponsCarried[0] = None;
    }
    Best.ServerGivesWeaponToClient("R63rdWeapons.BuckShotgunM1", 1);
    W = Best.m_WeaponsCarried[0];
    if (W != None)
    {
        Best.EngineWeapon = W;
        W.FullCurrentClip();
    }
    R = rotator(Z - (Best.Location + Best.EyePosition()));
    if (Best.Controller != None)
    {
        Best.Controller.SetRotation(R);
        Best.Controller.Focus = None;
    }
    Best.SetRotation(R);
    log("[ZoneTest] terro who=" $ Best.Name @ "placed=" $ bOk @ "weapon=" $ W @ "type=" $ int(W.m_eWeaponType) @ "dist=" $ int(VSize(class'SmartTargetDoorZone'.static.Flat(Best.Location - Z))));
    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorZone', ZP)
        if (ZP.m_Door == D && ZP.m_iZone == 1 && Zones(CA) != None)
        {
            Zones(CA).Hit(ZP, Best, Best);
            break;
        }
}

// Every door the zone rule holds, every zone part, slab and pack part in the level, and the broken doors among ours.
static function Census(SmartTargetCA CA)
{
    local SmartTargetDoorZones M;
    local Actor A;
    local int nParts, nSlabs, nPack, nBroken, i;

    M = Zones(CA);
    foreach CA.m_Player.DynamicActors(class'Actor', A)
    {
        if (A.IsA('SmartTargetDoorZone'))
            nParts++;
        else if (A.IsA('SmartTargetDoorSlab'))
            nSlabs++;
        else if (A.IsA('SDDoorActor'))
            nPack++;
    }
    for (i = 0; M != None && i < M.m_Doors.Length; i++)
        if (M.m_Doors[i] != None && M.m_Doors[i].m_bBroken)
            nBroken++;
    log("[ZoneTest] census doors=" $ M.m_Doors.Length @ "parts=" $ nParts @ "slabs=" $ nSlabs @ "pack=" $ nPack @ "broken=" $ nBroken);
}

// The player cannot be hurt and the mission cannot end (the stock God and ToggleObjectiveMgr cheats' effect, set
// directly so it holds whatever the console's cheat gate says); pressed again after a restart.
static function Safe(SmartTargetCA CA)
{
    local R6Pawn P;
    local R6Terrorist T;
    local int n;

    P = R6Pawn(CA.m_Player.Pawn);
    CA.m_Player.bGodMode = true;
    if (P != None)
        P.ServerGod(true, false, false, "", false);
    if (R6AbstractGameInfo(CA.m_Player.Level.Game) != None && R6AbstractGameInfo(CA.m_Player.Level.Game).m_missionMgr != None)
        R6AbstractGameInfo(CA.m_Player.Level.Game).m_missionMgr.m_bDontUpdateMgr = true;
    // A terrorist firing at the player hits the test doors behind him, and a stock round stops a swinging door or
    // pushes an unlocked one: the scenes' doors move only by the player's shells and the aids.
    foreach CA.m_Player.DynamicActors(class'R6Terrorist', T)
    {
        T.m_bDontSeePlayer = true;
        T.m_bDontHearPlayer = true;
        n++;
    }
    log("[ZoneTest] safe pawn=" $ P @ "god=" $ CA.m_Player.bGodMode @ "unseen_by=" $ n);
}

static function SceneC()
{
    local string s;

    switch (default.m_iSceneC)
    {
        case 0: s = "pack_start"; break;
        case 1: s = "pack_rule"; break;
        case 2: s = "restarts"; break;
        default: s = "end";
    }
    default.m_iSceneC = default.m_iSceneC + 1;
    log("[ZoneTest] scene" @ s @ "");
}

static function Scene(bool bB)
{
    local string s;

    // A second scene list for the fall runs starts at 3 (CmdZoneSceneFall_EX).

    if (!bB)
    {
        switch (default.m_iScene)
        {
            case 0: s = "latch_away"; break;
            case 1: s = "latch_toward"; break;
            case 2: s = "hinges"; break;
            case 3: s = "rifle"; break;
            case 4: s = "far"; break;
            case 5: s = "frag"; break;
            case 6: s = "broken"; break;
            case 7: s = "lock_band"; break;
            default: s = "end";
        }
        default.m_iScene = default.m_iScene + 1;
    }
    else
    {
        switch (default.m_iSceneB)
        {
            case 0: s = "pair"; break;
            case 1: s = "terro"; break;
            case 2: s = "last_two"; break;
            case 3: s = "fall_front"; break;
            case 4: s = "fall_back"; break;
            case 5: s = "restart"; break;
            case 6: s = "charge"; break;
            case 7: s = "open"; break;
            case 8: s = "walk"; break;
            case 9: s = "steps"; break;
            case 10: s = "corridor"; break;
            default: s = "end";
        }
        default.m_iSceneB = default.m_iSceneB + 1;
    }
    log("[ZoneTest] scene" @ s @ "");
}

static function R6IORotatingDoor NamedDoor(SmartTargetCA CA)
{
    local R6IORotatingDoor D;

    if (CA.m_BreachTestDoor != None && !CA.m_BreachTestDoor.bDeleteMe)
        return CA.m_BreachTestDoor;
    foreach CA.m_Player.AllActors(class'R6IORotatingDoor', D)
        if (string(D.Name) == default.m_sDoor)
        {
            CA.m_BreachTestDoor = D;
            return D;
        }
    return None;
}

// The test door after a fall: broken, its debris, the slabs in the level and on which side of the door line from
// the player the nearest one lies, whether the far door node is reachable, what a trace along the floor through
// the doorway meets, the charges on it and the zones built.
static function FallProbe(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local SmartTargetDoorSlab S, Near;
    local Actor A, H;
    local int nSlabs, nDebris, nCharges, nParts, nHoles;
    local float f, fBest;
    local vector n, Mid, Hit, HitN;
    local R6Door Far;
    local SmartTargetDoorZone Z;
    local string sSide;

    D = NamedDoor(CA);
    if (D == None)
    {
        log("[ZoneTest] fall_probe none");
        return;
    }
    fBest = 1000000.0;
    foreach CA.m_Player.AllActors(class'SmartTargetDoorSlab', S)
    {
        nSlabs++;
        f = VSize(S.Location - D.Location);
        if (f < fBest)
        {
            fBest = f;
            Near = S;
        }
    }
    foreach CA.m_Player.DynamicActors(class'Actor', A)
    {
        if (A.IsA('R6BreakableDoor') && VSize(A.Location - D.Location) < 400.0)
            nDebris++;
        if (A.IsA('R6BreachingChargeUnit'))
            nCharges++;
        if (A.IsA('SmartTargetDoorHole') && VSize(A.Location - D.Location) < 300.0)
            nHoles++;
    }
    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorZone', Z)
        if (Z.m_Door == D)
            nParts++;
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, CA.m_Player.m_pawn.Location);
    if (VSize(default.m_vWalkN) > 0.5)
        n = default.m_vWalkN;
    Mid = D.Location + 64.0 * class'SmartTargetDoorKit'.static.LatchDir(D);
    sSide = "none";
    if (Near != None)
    {
        sSide = "near";
        if ((class'SmartTargetDoorZone'.static.Flat(Near.Location - Mid) dot n) > 0.0)
            sSide = "far";
    }
    Far = D.m_DoorActorA;
    if (VSize(D.m_DoorActorA.Location - CA.m_Player.m_pawn.Location) < VSize(D.m_DoorActorB.Location - CA.m_Player.m_pawn.Location))
        Far = D.m_DoorActorB;
    H = CA.m_Player.Trace(Hit, HitN, Mid - vect(0,0,95) + 200.0 * n, Mid - vect(0,0,95) - 200.0 * n, true);
    log("[ZoneTest] fall_probe door=" $ D.Name @ "broken=" $ D.m_bBroken @ "collide=" $ D.bCollideActors @ "debris=" $ nDebris
        @ "slabs=" $ nSlabs @ "slab_side=" $ sSide @ "reach_far=" $ CA.m_Player.actorReachable(Far) @ "floor_trace=" $ H
        @ "floor_trace_slab=" $ (SmartTargetDoorSlab(H) != None)
        @ "charges=" $ nCharges @ "parts=" $ nParts @ "holes=" $ nHoles @ "player_depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, n, CA.m_Player.m_pawn.Location)));
}

static function DropNow(SmartTargetCA CA)
{
    local R6IORotatingDoor D;

    D = NamedDoor(CA);
    if (D == None)
        return;
    log("[ZoneTest] drop now door=" $ D.Name @ "deg=" $ class'SmartTargetDoorKit'.static.OpeningDeg(D) @ "yaw=" $ D.Rotation.Yaw);
    if (default.m_sLeafDoor != string(D.Name))
        MeasureLeaf(CA, D);
    if (Zones(CA) != None)
    {
        Zones(CA).MarkGone(D, 7);
        Zones(CA).RemoveParts(D);
    }
    class'SmartTargetDoorFall'.static.Drop(CA.m_Player, D, CA.m_Player.m_pawn);
}

// A closed door with a lower floor (8 uu or more) where its leaf would land from one side (iWant 0), or with
// something in its arc from one side (iWant 1); the player is put on the other side, 150 uu out, and it is dropped.
static function DropSpecial(SmartTargetCA CA, int iWant)
{
    local R6IORotatingDoor D, Best;
    local vector Away, vSpot;
    local float HalfH, HalfT, fDrop, fStop, fBest;
    local int k;
    local Pawn P;

    P = CA.m_Player.m_pawn;
    fBest = 0.0;
    foreach CA.m_Player.DynamicActors(class'R6IORotatingDoor', D)
    {
        if (D.m_bTreatDoorAsWindow || D.m_bBroken || !D.m_bIsDoorClosed)
            continue;
        for (k = 0; k < 2; k++)
        {
            Away = class'SmartTargetDoorZone'.static.FrontNormal(D);
            if (k == 1)
                Away = -Away;
            class'SmartTargetDoorFall'.static.Measure(CA.m_Player, D, Away, HalfH, HalfT);
            if (iWant == 0)
            {
                fDrop = (D.Location.Z - HalfH) - class'SmartTargetDoorFall'.static.FloorAtLanding(CA.m_Player, D, Away, HalfH);
                if (fDrop >= 8.0 && fDrop > fBest)
                {
                    fBest = fDrop;
                    Best = D;
                    default.m_vRef = Away;
                }
            }
            else
            {
                fStop = class'SmartTargetDoorFall'.static.StopDeg(CA.m_Player, D, Away, HalfH);
                if (fStop < 90.0 && 90.0 - fStop > fBest)
                {
                    fBest = 90.0 - fStop;
                    Best = D;
                    default.m_vRef = Away;
                }
            }
        }
    }
    if (Best == None)
    {
        log("[ZoneTest] special none want=" $ iWant);
        return;
    }
    CA.m_BreachTestDoor = Best;
    default.m_sDoor = string(Best.Name);
    vSpot = Best.Location + 64.0 * class'SmartTargetDoorZone'.static.LeafDir(Best) - 150.0 * default.m_vRef;
    vSpot.Z = Best.Location.Z - 114.0 + P.CollisionHeight + 4.0;
    log("[ZoneTest] special want=" $ iWant @ "door=" $ Best.Name @ "mesh=" $ Best.StaticMesh @ "score=" $ int(fBest) @ "placed=" $ P.SetLocation(vSpot));
    DropNow(CA);
}

// The leaf's extents by traces across it (world traces return the door's own leaf): its length is the farthest
// point along the leaf a trace across meets this door at any of three heights; its top and bottom the highest and
// lowest such point at a quarter and at half its length; its faces from both sides where both are met.
static function MeasureLeaf(SmartTargetCA CA, R6IORotatingDoor D)
{
    local vector L, n, P, Hit, HitB, HitN;
    local float u, z, fW, fTop, fBot, fC, fT;
    local int k, j;
    local bool bFaces;

    L = class'SmartTargetDoorZone'.static.LeafDir(D);
    n = class'SmartTargetDoorZone'.static.FrontNormal(D);
    for (u = 2.0; u <= 300.0; u += 2.0)
        for (k = -1; k <= 1; k++)
        {
            P = D.Location + u * L + float(k) * vect(0,0,60);
            if (CA.m_Player.Trace(Hit, HitN, P - 40.0 * n, P + 40.0 * n, false) == D)
                fW = u;
        }
    fTop = 0.0;
    fBot = 0.0;
    for (j = 1; j <= 2; j++)
        for (z = -260.0; z <= 260.0; z += 2.0)
        {
            P = D.Location + 0.25 * float(j) * fW * L + z * vect(0,0,1);
            if (CA.m_Player.Trace(Hit, HitN, P - 40.0 * n, P + 40.0 * n, false) == D)
            {
                fTop = FMax(fTop, z);
                fBot = FMin(fBot, z);
            }
        }
    fT = 0.0;
    for (j = 0; j < 9 && !bFaces; j++)
    {
        P = D.Location + (0.25 + 0.25 * float(j - 3 * (j / 3))) * fW * L + (-60.0 + 60.0 * float(j / 3)) * vect(0,0,1);
        if (CA.m_Player.Trace(Hit, HitN, P - 40.0 * n, P + 40.0 * n, false) == D
            && CA.m_Player.Trace(HitB, HitN, P + 40.0 * n, P - 40.0 * n, false) == D)
        {
            bFaces = true;
            fC = 0.5 * (((Hit - D.Location) dot n) + ((HitB - D.Location) dot n));
            fT = ((Hit - D.Location) dot n) - ((HitB - D.Location) dot n);
        }
    }
    default.m_fLeafW = fW;
    default.m_fLeafTop = fTop;
    default.m_fLeafBot = fBot;
    default.m_fLeafC = fC;
    default.m_fLeafT = fT;
    default.m_sLeafDoor = string(D.Name);
    log("[ZoneTest] leaf door=" $ D.Name @ "mesh=" $ D.StaticMesh @ "w=" $ int(fW) @ "top=" $ int(fTop) @ "bot=" $ int(fBot)
        @ "c=" $ fC @ "t=" $ fT @ "faces=" $ bFaces @ "scale=" $ D.DrawScale @ "scale3d=" $ D.DrawScale3D);
}

// Our Island_Dawn doors (play marks 0002, 0003): the name, and the leaf's yaw when it fell in his game.
static function string IslandName(int i)
{
    switch (i)
    {
        case 0: return "R6IORotatingDoor22";
        case 1: return "R6IORotatingDoor23";
    }
    return "R6IORotatingDoor24";
}

static function int IslandYaw(int i)
{
    switch (i)
    {
        case 0: return 50973;
        case 1: return 14563;
    }
    return 16392;
}

// The next play-mark door: its stock facts logged, the leaf turned to the yaw it had when it fell in play, the
// player put 150 uu out on the side it was shot from (each fall went toward +X), then dropped as the
// zone rule drops a door.
static function IslandDoor(SmartTargetCA CA)
{
    local R6IORotatingDoor D, F;
    local string sName;
    local rotator R;
    local vector Away, vSpot, Hit, HitN;
    local Pawn P;
    local int iYaw0;

    sName = IslandName(default.m_iIsland);
    R.Yaw = IslandYaw(default.m_iIsland);
    default.m_iIsland = default.m_iIsland + 1;
    foreach CA.m_Player.AllActors(class'R6IORotatingDoor', F)
        if (string(F.Name) == sName)
            D = F;
    if (D == None)
    {
        log("[ZoneTest] island none name=" $ sName);
        return;
    }
    iYaw0 = D.Rotation.Yaw;
    log("[ZoneTest] island door=" $ D.Name @ "mesh=" $ D.StaticMesh @ "loc=" $ D.Location @ "yaw=" $ iYaw0 @ "yaw_init=" $ D.m_iYawInit
        @ "init_deg=" $ D.m_iInitialOpeningDeg @ "max_deg=" $ D.m_iMaxOpeningDeg @ "cw=" $ D.m_bIsOpeningClockWise
        @ "closed=" $ D.m_bIsDoorClosed @ "locked=" $ D.m_bIsDoorLocked @ "broken=" $ D.m_bBroken @ "want_yaw=" $ R.Yaw);
    // Measured where the map puts it (shut in its frame), before it is turned: turned against a wall, a trace
    // across it starts in the wall.
    MeasureLeaf(CA, D);
    if (((iYaw0 - R.Yaw) & 65535) != 0)
    {
        R.Pitch = D.Rotation.Pitch;
        R.Roll = D.Rotation.Roll;
        D.SetRotation(R);
        D.DesiredRotation = R;
    }
    CA.m_BreachTestDoor = D;
    default.m_sDoor = string(D.Name);
    Away = class'SmartTargetDoorZone'.static.FrontNormal(D);
    if (Away.X < 0.0)
        Away = -Away;
    P = CA.m_Player.m_pawn;
    vSpot = D.Location + 64.0 * class'SmartTargetDoorZone'.static.LeafDir(D) - 150.0 * Away;
    if (CA.m_Player.Trace(Hit, HitN, vSpot - vect(0,0,400), vSpot, false) != None)
        vSpot.Z = Hit.Z + P.CollisionHeight + 4.0;
    log("[ZoneTest] island placed=" $ P.SetLocation(vSpot) @ "at=" $ P.Location @ "yaw=" $ D.Rotation.Yaw @ "away=" $ Away);
    DropNow(CA);
}

// The next Island_Dawn door that logged a `[Zone] hole` on (13, 5, 24, 18, 20, 28): made the test
// door as it stands in the map (no turn, no drop), the zone cursor reset; CmdZoneFaceAway_EX / FaceToward then stand the
// player at it (fix pass 4: the decal's draws on our own map).
static function IslandHoleDoor(SmartTargetCA CA)
{
    local R6IORotatingDoor D, F;
    local string sName;

    switch (default.m_iIslandHole % 6)
    {
        case 0: sName = "R6IORotatingDoor13"; break;
        case 1: sName = "R6IORotatingDoor5"; break;
        case 2: sName = "R6IORotatingDoor24"; break;
        case 3: sName = "R6IORotatingDoor18"; break;
        case 4: sName = "R6IORotatingDoor20"; break;
        default: sName = "R6IORotatingDoor28"; break;
    }
    default.m_iIslandHole = default.m_iIslandHole + 1;
    foreach CA.m_Player.AllActors(class'R6IORotatingDoor', F)
        if (string(F.Name) == sName)
            D = F;
    if (D == None)
    {
        log("[ZoneTest] island_hole none name=" $ sName);
        return;
    }
    CA.m_BreachTestDoor = D;
    default.m_sDoor = string(D.Name);
    default.m_iZone = 0;
    log("[ZoneTest] island_hole door=" $ D.Name @ "mesh=" $ D.StaticMesh @ "loc=" $ D.Location @ "yaw=" $ D.Rotation.Yaw @ "closed=" $ D.m_bIsDoorClosed
        @ "locked=" $ D.m_bIsDoorLocked);
}

// The test list's first step (test-runs/breaching-fix5.toml): the player and his team cannot be hurt (set, not toggled:
// the stock `God` and `GodTeam` flip a flag; terrorists stay mortal, so no GodAll), the mission never ends, and
// SmartTargetCA.WeaponGuard keeps every weapon of the player's team full (all four slots, the breaching shotgun's item
// slot included). Run at the start of every test: a new mission is a new pawn and controller.
static function GodAmmo(SmartTargetCA CA)
{
    local R6Pawn P;
    local R6Rainbow R;
    local int i;

    P = R6Pawn(CA.m_Player.Pawn);
    CA.m_Player.bGodMode = true;
    if (P != None)
    {
        P.ServerGod(true, false, false, "", false);
        P.ServerGod(true, true, false, "", false);
    }
    if (R6AbstractGameInfo(CA.m_Player.Level.Game) != None && R6AbstractGameInfo(CA.m_Player.Level.Game).m_missionMgr != None)
        R6AbstractGameInfo(CA.m_Player.Level.Game).m_missionMgr.m_bDontUpdateMgr = true;
    CA.m_bTestAmmo = true;
    CA.TestAmmo();
    log("[ZoneTest] god player=" $ CA.m_Player.bGodMode);
    if (CA.m_Player.m_TeamManager != None)
        for (i = 0; i < CA.m_Player.m_TeamManager.m_iMemberCount && i < 4; i++)
        {
            R = CA.m_Player.m_TeamManager.m_Team[i];
            if (R != None && R.Controller != None)
                log("[ZoneTest] godteam member=" $ R.Name $ " god=" $ R.Controller.bGodMode);
        }
}

// The hole and hinge tests of the list (fix pass 5): the terrorists are removed (35 on Island_Dawn): one standing in the
// opened test door, and their own shots and bodies touch the zones. The mission already cannot end (GodAmmo). The
// team-breach tests keep them.
//
// Fix pass 6 (our crash at bank-hole, docs/re/destroyed-actor-free.md): the engine frees destroyed actors at the end
// of a tick in which 128 or more wait, and clears only actors' references to them. The CE pack's camera mod
// (R6FluidCamera) keeps every terrorist in an Object of its own and drops it only on its own 0.5 s scan, so a removal of
// them all left it reading freed terrorists. The camera's own reset (ResetOriginalData, the mission restart's) empties
// what it tracks in the same frame. Each terrorist's controller goes with him: ECT's terrorist controller reads its pawn in
// every Tick with no None check (an Accessed None per tick per controller, which filled our game log).
static function NoTerro(SmartTargetCA CA)
{
    local R6Terrorist T;
    local Controller C;
    local Actor A;
    local int n, nAI, nCams, nBlood;

    foreach CA.m_Player.DynamicActors(class'R6Terrorist', T)
    {
        C = T.Controller;
        T.Destroy();
        if (C != None && !C.bDeleteMe && C.Destroy())
            nAI++;
        n++;
    }
    foreach CA.m_Player.DynamicActors(class'Actor', A)
        if (A.IsA('R6FluidCameraActor'))
        {
            A.ResetOriginalData();
            nCams++;
        }
        // Fix round 1: R6ModernHandling's kill blood (R6HandlingKillBlood, an Object) holds every terrorist too and reads
        // them every 0.08 s, dropping destroyed ones only every 0.75 s. Its actor resets it (Reset(): the victims emptied)
        // on any tick that finds bKillBlood off; its full ResetOriginalData would also reset the player's handling, so
        // only the flag is switched off here, and SmartTargetCA.WeaponGuard turns it back on half a second later. The
        // pack ships it off (bKillBlood=False); the class default is on.
        else if (A.IsA('R6ModernHandlingActor') && A.GetPropertyText("bKillBlood") ~= "True")
        {
            A.SetPropertyText("bKillBlood", "False");
            CA.m_KillBloodActor = A;
            CA.m_fKillBloodBackAt = CA.m_Player.Level.TimeSeconds + 0.5;
            nBlood++;
        }
    log("[ZoneTest] noterro removed=" $ n @ "controllers=" $ nAI @ "camera_resets=" $ nCams @ "kill_blood_paused=" $ nBlood);
}

// The object an exported object property names (`Class'Package.Name'` or `Package.Name`), or None.
static function Object NamedObject(string s)
{
    local int i;

    i = InStr(s, "'");
    if (i >= 0)
    {
        s = Mid(s, i + 1);
        i = InStr(s, "'");
        if (i >= 0)
            s = Left(s, i);
    }
    if (s == "" || s ~= "None")
        return None;
    // An object made with `new` lives in the transient package: found in memory, never loaded.
    return FindObject(s, class'Object');
}

// Fix pass 6 (our crash at bank-hole, right after noterro): what the CE pack's R6FluidCamera still tracks. Its
// suppression vignette (an Object, R6CameraSuppression, held by the R6FluidCameraActor) keeps one R6CameraFireTrack per
// terrorist, each with the terrorist in `shooter`; it drops a track only on its own 0.5 s scan. A destroyed actor's
// memory is freed at the end of the tick in which 128 or more destroyed actors wait (Engine.dll ULevel::CleanupDestroyed),
// and that pass clears references held by ACTORS only: a track still holding a destroyed terrorist then reads freed
// memory (the crash's script stack: R6CameraFireTrack.Sample). Logs whether each such camera's tracker was cleared (its
// observed pawn None: Clear() empties the tracks with it), and the terrorist controllers left without a live pawn. Read it
// in the frame of the removal (before the free).
static function TrackProbe(SmartTargetCA CA)
{
    local Actor A;
    local Object S;
    local R6TerroristAI C;
    local string sObserver;
    local int nOrphan, nCams, nCleared;

    foreach CA.m_Player.DynamicActors(class'Actor', A)
    {
        if (!A.IsA('R6FluidCameraActor'))
            continue;
        nCams++;
        S = NamedObject(A.GetPropertyText("Suppression"));
        if (S == None)
        {
            log("[ZoneTest] tracks_raw cam=" $ A.Name @ "sup=" $ A.GetPropertyText("Suppression") @ "found=False");
            continue;
        }
        // Its Clear() empties the tracks and the observed pawn together; the next update observes the pawn again and
        // rescans the terrorists there are. (The track array's own text cannot be read from script: GetPropertyText on a
        // dynamic array ends the call.)
        sObserver = S.GetPropertyText("Observer");
        if (sObserver == "" || sObserver ~= "None")
            nCleared++;
        log("[ZoneTest] tracks_raw cam=" $ A.Name @ "sup=" $ S.Name @ "observer=" $ sObserver);
    }
    // In the frame of the removal a controller's pawn is still set (the engine's free pass clears it): destroyed counts.
    foreach CA.m_Player.DynamicActors(class'R6TerroristAI', C)
        if (C.Pawn == None || C.Pawn.bDeleteMe)
            nOrphan++;
    log("[ZoneTest] tracks cams=" $ nCams @ "cleared=" $ nCleared @ "orphan_ai=" $ nOrphan);
}

// Fix pass 6 (shot latch and two holes appeared): every projector and every other non-pawn actor within
// 300 uu of the test door, with where it is in the door's own frame (x along the leaf from the hinge axis, y along the
// front normal, z up from the door's location).
static function DecalProbe(SmartTargetCA CA, string sWhen)
{
    local R6IORotatingDoor D;
    local Actor A;
    local Projector P;
    local vector X, Y, Z, vOff;
    local int n;
    local string s;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    GetAxes(D.Rotation, X, Y, Z);
    foreach CA.m_Player.DynamicActors(class'Actor', A)
    {
        if (A == D || Pawn(A) != None || Controller(A) != None || A.IsA('SmartTargetDoorZone') || VSize(A.Location - D.Location) > 300.0)
            continue;
        vOff = A.Location - D.Location;
        s = "[ZoneTest] near" @ sWhen @ A.Class.Name @ A.Name @ "local=" $ int(vOff dot X) $ "," $ int(vOff dot Y) $ "," $ int(vOff dot Z)
            @ "rot=" $ A.Rotation @ "owner=" $ A.Owner @ "base=" $ A.Base @ "hidden=" $ A.bHidden @ "life=" $ A.LifeSpan;
        P = Projector(A);
        if (P != None)
            s = s @ "proj fov=" $ P.FOV @ "scale=" $ P.DrawScale @ "scale3d=" $ P.DrawScale3D @ "tex=" $ P.ProjTexture @ "trace=" $ P.MaxTraceDistance
                @ "rel=" $ P.m_bRelative @ "clip=" $ P.m_bClipStaticMesh @ "fb=" $ int(P.FrameBufferBlendingOp);
        log(s);
        n++;
    }
    log("[ZoneTest] near_done" @ sWhen @ "door=" $ D.Name @ "n=" $ n @ "door_rot=" $ D.Rotation @ "deg=" $ class'SmartTargetDoorKit'.static.OpeningDeg(D)
        @ "mesh=" $ D.StaticMesh @ "scale=" $ D.DrawScale @ "scale3d=" $ D.DrawScale3D @ "prepivot=" $ D.PrePivot);
}

// Fix pass 6 diagnosis: our hole decals on the test door detached and attached again where they stand now (the native
// projector matrix computed afresh, as a moved projector's is).
static function HoleReattach(SmartTargetCA CA)
{
    local SmartTargetDoorHole H;
    local int n;

    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorHole', H)
        if (H.m_Door == CA.m_BreachTestDoor)
        {
            H.DetachProjector(true);
            H.AttachProjector();
            n++;
        }
    log("[ZoneTest] hole_reattach n=" $ n);
}

// Fix round 1 (review): R6ModernHandling's kill blood switched on (the pack ships it off), so the terrorists' removal meets
// a kill-blood tracker that holds them.
static function KillBloodOn(SmartTargetCA CA)
{
    local Actor A;
    local int n;

    foreach CA.m_Player.DynamicActors(class'Actor', A)
        if (A.IsA('R6ModernHandlingActor'))
        {
            A.SetPropertyText("bKillBlood", "True");
            n++;
        }
    log("[ZoneTest] kill_blood on actors=" $ n);
}

// Fix round 1 (review): our hole decals on the test door detached (pressed again: placed and attached again), for a
// frame with and one without them two frames apart.
static function HoleToggle(SmartTargetCA CA)
{
    local SmartTargetDoorHole H;
    local int n;

    default.m_bHolesOff = !default.m_bHolesOff;
    foreach CA.m_Player.DynamicActors(class'SmartTargetDoorHole', H)
        if (H.m_Door == CA.m_BreachTestDoor)
        {
            if (default.m_bHolesOff)
                H.DetachProjector(true);
            else
                H.Place();
            n++;
        }
    log("[ZoneTest] hole_toggle off=" $ default.m_bHolesOff @ "n=" $ n);
}

// Fix round 1 (review): the test door brought to 90 degrees open by its own open (the stock m_iMaxOpeningDeg), logged
// with its yaw against the yaw the level placed it at.
static function Swing90(SmartTargetCA CA)
{
    local R6IORotatingDoor D;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    D.UnlockDoor();
    D.m_iCurrentLockHP = 0;
    class'SmartTargetDoorKit'.static.Crack(D, 90.0, 1.0, None);
    log("[ZoneTest] swing door=" $ D.Name @ "to=90 max_deg=" $ D.m_iMaxOpeningDeg);
}

// Fix pass 6: removes every projector within 300 uu of the test door that is not ours (SmartTargetDoorHole) or a shadow, for
// a frame to compare against.
static function DecalClear(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local Projector P;
    local int n;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    foreach CA.m_Player.DynamicActors(class'Projector', P)
        if (!P.IsA('SmartTargetDoorHole') && !P.IsA('ShadowProjector') && VSize(P.Location - D.Location) < 300.0)
        {
            log("[ZoneTest] decal_clear" @ P.Class.Name @ P.Name);
            P.Destroy();
            n++;
        }
    log("[ZoneTest] decal_clear_done n=" $ n);
}

static function SceneIsland()
{
    local string s;

    switch (default.m_iSceneI)
    {
        case 0: s = "island_22"; break;
        case 1: s = "island_23"; break;
        case 2: s = "island_24"; break;
        default: s = "end";
    }
    default.m_iSceneI = default.m_iSceneI + 1;
    log("[ZoneTest] scene" @ s @ "");
}

// A point of the slab's leaf mid plane, from the leaf's measured extents: u along the leaf from the hinge, z from
// the door's location up the leaf (the slab's mesh axes as drawn now: the leaf runs along -X, its front normal is
// -Y, up the leaf is Z).
static function vector SlabPoint(SmartTargetDoorSlab S, float fU, float fZ)
{
    local vector AX, AY, AZ;

    GetAxes(S.Rotation, AX, AY, AZ);
    return S.Location - fU * AX - default.m_fLeafC * AY + fZ * AZ;
}

// The test door's slab against the world (independent of how the fall chose its pose): a 5 x 12 grid on the leaf's
// mid plane, inset 6 uu from its edges. Each point: in solid (a trace from 40 uu above it starts in solid), buried
// (that trace meets a surface above the point), else its gap: its height over what is under it less half the
// leaf's thickness. Each grid edge: cut when a world trace along it meets anything. far_min_gap: the least gap
// of the third of the grid at the leaf's top (the far end of a fallen slab). contact_lo / contact_hi: the nearest
// and farthest point up the leaf from its bottom edge that rests on something (a gap of 8 uu or less).
static function SlabProbe(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local SmartTargetDoorSlab S, Near;
    local vector M, M2, Start, Hit, HitN;
    local Actor H;
    local float f, fBest, u, z, fGap, fLo, fHi, fFarLo, fFar, fCLo, fCHi;
    local int i, j, n, nSolid, nBuried, nCut, nBad;
    local bool bFar;

    D = NamedDoor(CA);
    if (D == None)
    {
        log("[ZoneTest] slab_probe none");
        return;
    }
    fBest = 1000000.0;
    foreach CA.m_Player.AllActors(class'SmartTargetDoorSlab', S)
    {
        f = VSize(S.Location - D.Location);
        if (f < fBest)
        {
            fBest = f;
            Near = S;
        }
    }
    if (Near == None || default.m_fLeafW < 20.0)
    {
        log("[ZoneTest] slab_probe none door=" $ D.Name @ "slab=" $ Near @ "w=" $ default.m_fLeafW);
        return;
    }
    fLo = 100000.0;
    fHi = -100000.0;
    fFarLo = 100000.0;
    fCLo = 100000.0;
    fCHi = -100000.0;
    fFar = default.m_fLeafTop - (default.m_fLeafTop - default.m_fLeafBot) / 3.0;
    for (i = 0; i < 5; i++)
    {
        for (j = 0; j < 12; j++)
        {
            u = 6.0 + (default.m_fLeafW - 12.0) * float(i) / 4.0;
            z = default.m_fLeafBot + 6.0 + (default.m_fLeafTop - default.m_fLeafBot - 12.0) * float(j) / 11.0;
            bFar = z >= fFar;
            M = SlabPoint(Near, u, z);
            n++;
            Start = M + vect(0,0,40);
            H = CA.m_Player.Trace(Hit, HitN, M - vect(0,0,800), Start, false);
            if (H != None && VSize(Hit - Start) < 0.5)
            {
                nSolid++;
                if (nBad++ < 12)
                    log("[ZoneTest] slab_bad door=" $ D.Name @ "what=in_solid u=" $ int(u) @ "z=" $ int(z) @ "at=" $ M @ "by=" $ H);
            }
            else if (H != None && Hit.Z > M.Z - 0.5)
            {
                nBuried++;
                if (nBad++ < 12)
                    log("[ZoneTest] slab_bad door=" $ D.Name @ "what=buried u=" $ int(u) @ "z=" $ int(z) @ "at=" $ M @ "by=" $ H @ "hit=" $ Hit);
            }
            else
            {
                fGap = 800.0;
                if (H != None)
                    fGap = M.Z - Hit.Z;
                fGap -= 0.5 * default.m_fLeafT;
                fLo = FMin(fLo, fGap);
                fHi = FMax(fHi, fGap);
                if (bFar)
                    fFarLo = FMin(fFarLo, fGap);
                // A point the slab rests on: 8 uu or less over what is under it. Its distance up the leaf from the
                // bottom edge.
                if (fGap <= 8.0)
                {
                    fCLo = FMin(fCLo, z - default.m_fLeafBot);
                    fCHi = FMax(fCHi, z - default.m_fLeafBot);
                }
            }
            if (i < 4)
            {
                M2 = SlabPoint(Near, 6.0 + (default.m_fLeafW - 12.0) * float(i + 1) / 4.0, z);
                H = CA.m_Player.Trace(Hit, HitN, M2, M, false);
                if (H != None)
                {
                    nCut++;
                    if (nBad++ < 12)
                        log("[ZoneTest] slab_bad door=" $ D.Name @ "what=cut u=" $ int(u) @ "z=" $ int(z) @ "along=u at=" $ Hit @ "by=" $ H);
                }
            }
            if (j < 11)
            {
                M2 = SlabPoint(Near, u, default.m_fLeafBot + 6.0 + (default.m_fLeafTop - default.m_fLeafBot - 12.0) * float(j + 1) / 11.0);
                H = CA.m_Player.Trace(Hit, HitN, M2, M, false);
                if (H != None)
                {
                    nCut++;
                    if (nBad++ < 12)
                        log("[ZoneTest] slab_bad door=" $ D.Name @ "what=cut u=" $ int(u) @ "z=" $ int(z) @ "along=z at=" $ Hit @ "by=" $ H);
                }
            }
        }
    }
    log("[ZoneTest] slab_probe door=" $ D.Name @ "deg=" $ int(Near.fAng * 57.2958 + 0.5) @ "n=" $ n @ "in_solid=" $ nSolid
        @ "buried=" $ nBuried @ "cut=" $ nCut @ "min_gap=" $ int(fLo) @ "max_gap=" $ int(fHi) @ "far_min_gap=" $ int(fFarLo)
        @ "contact_lo=" $ int(fCLo) @ "contact_hi=" $ int(fCHi) @ "len=" $ int(default.m_fLeafTop - default.m_fLeafBot)
        @ "w=" $ int(default.m_fLeafW) @ "top=" $ int(default.m_fLeafTop) @ "bot=" $ int(default.m_fLeafBot) @ "slab=" $ Near.Location @ "rot=" $ Near.Rotation);
}

// The player 150 uu before the door line on his side of the test door, facing through the doorway's middle (the
// script then holds the forward key).
static function Walk(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local vector n, Mid;
    local rotator R;

    D = NamedDoor(CA);
    if (D == None)
        return;
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, CA.m_Player.m_pawn.Location);
    default.m_vWalkN = n;
    Mid = D.Location + 64.0 * class'SmartTargetDoorKit'.static.LatchDir(D);
    Mid.Z = CA.m_Player.m_pawn.Location.Z;
    CA.m_Player.m_pawn.SetLocation(Mid - 150.0 * n);
    R = rotator(n);
    CA.m_Player.SetRotation(R);
    CA.m_Player.ClientSetRotation(R);
    log("[ZoneTest] walk door=" $ D.Name @ "from=" $ CA.m_Player.m_pawn.Location);
}

static function HudOption(SmartTargetCA CA)
{
    local R6GameOptions O;

    O = class'Actor'.static.GetGameOptions();
    O.HUDShowActionIcon = !O.HUDShowActionIcon;
    log("[ZoneTest] hud_option action_icon=" $ O.HUDShowActionIcon @ "complete=" $ CA.m_Player.m_bShowCompleteHUD);
}

// The player beside the test door on its hinge side, 160 to 60 uu past the hinge line along the wall and 30 to 75
// uu out from one face, aimed at the top hinge's part on the other face: the line from his eye to it crosses the
// jamb and wall beside the hinges, not the leaf (a trace hits something that is not this door; the hinge side is
// a wall even on a pair). CmdZoneAim_EX then re-aims at that part.
static function FaceWall(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local Pawn P;
    local vector Z, n, vSpot, vEye, vOff, vHit, vN, vPart;
    local rotator R;
    local Actor H;
    local int s, a, o, nClear, nNoFloor, nNoRoom;
    local bool bOk;

    D = CA.m_BreachTestDoor;
    P = CA.m_Player.m_pawn;
    if (D == None)
        return;
    default.m_iZone = 2;
    Z = class'SmartTargetDoorZone'.static.Pos(D, 2);
    n = class'SmartTargetDoorZone'.static.FrontNormal(D);
    vOff = P.EyePosition();
    for (s = 1; s >= -1 && !bOk; s -= 2)
    {
        for (a = 0; a < 6 && !bOk; a++)
        {
            for (o = 0; o < 4 && !bOk; o++)
            {
                vSpot = class'SmartTargetDoorZone'.static.Flat(D.Location) - (160.0 - 20.0 * float(a)) * class'SmartTargetDoorZone'.static.LeafDir(D)
                    + float(s) * (30.0 + 15.0 * float(o)) * n;
                vSpot.Z = D.Location.Z - 114.0 + P.CollisionHeight + 4.0;
                vEye = vSpot + vOff;
                vPart = class'SmartTargetDoorZone'.static.PartPos(D, 2, -s);
                H = P.Trace(vHit, vN, vPart, vEye, true);
                if (H == None || H == D || Pawn(H) != None)
                {
                    nClear++;
                    continue;
                }
                // Standing room on the floor there.
                if (P.Trace(vHit, vN, vSpot - vect(0,0,160), vSpot, false) == None)
                {
                    nNoFloor++;
                    continue;
                }
                if (!P.SetLocation(vSpot))
                {
                    nNoRoom++;
                    continue;
                }
                bOk = true;
                default.m_iAimPart = -s;
            }
        }
    }
    vPart = class'SmartTargetDoorZone'.static.PartPos(D, 2, default.m_iAimPart);
    R = rotator(vPart - (P.Location + vOff));
    R.Roll = 0;
    CA.m_Player.SetRotation(R);
    CA.m_Player.ClientSetRotation(R);
    P.SetRotation(R);
    log("[ZoneTest] wall door=" $ D.Name @ "ok=" $ bOk @ "at=" $ P.Location @ "hit=" $ H @ "part_side=" $ default.m_iAimPart
        @ "clear=" $ nClear @ "no_floor=" $ nNoFloor @ "no_room=" $ nNoRoom @ "dist=" $ int(VSize(class'SmartTargetDoorZone'.static.Flat(Z - P.Location))));
}

// The test door's pair partner: the nearest other closed door whose latch is within 60 uu of the test door's.
static function Partner(SmartTargetCA CA)
{
    local R6IORotatingDoor D, O, Best;
    local float f, fBest;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    fBest = 60.0;
    foreach CA.m_Player.DynamicActors(class'R6IORotatingDoor', O)
    {
        if (O == D || O.m_bBroken || O.m_bTreatDoorAsWindow)
            continue;
        f = VSize(class'SmartTargetDoorZone'.static.Pos(O, 1) - class'SmartTargetDoorZone'.static.Pos(D, 1));
        if (f < fBest)
        {
            fBest = f;
            Best = O;
        }
    }
    log("[ZoneTest] partner of=" $ D.Name @ "is=" $ Best @ "latch_gap=" $ int(fBest));
    if (Best != None)
    {
        CA.m_BreachTestDoor = Best;
        default.m_sDoor = string(Best.Name);
        Best.m_bIsDoorLocked = true;
        Best.m_iCurrentLockHP = 1000000;
        Best.SetDoorState(Best.m_bIsDoorClosed);
    }
}

static function bool Run(SmartTargetCA CA, string N)
{
    if (N ~= "CmdZoneDoor_EX") PickDoor(CA);
    else if (N ~= "CmdZoneSpawn_EX") SpawnParts(CA);
    else if (N ~= "CmdZoneNext_EX") NextZone();
    else if (N ~= "CmdZoneFace_EX") Face(CA, 0);
    else if (N ~= "CmdZoneFaceBack_EX") Face(CA, 1);
    else if (N ~= "CmdZoneFaceAway_EX") Face(CA, 2);
    else if (N ~= "CmdZoneFaceToward_EX") Face(CA, 3);
    else if (N ~= "CmdZoneFaceFar_EX") Face(CA, 2, 400.0);
    else if (N ~= "CmdZoneDoorProbe_EX") DoorProbe(CA);
    else if (N ~= "CmdZoneFrag_EX") Frag(CA);
    else if (N ~= "CmdZoneBreakLoud_EX") BreakLoud(CA);
    else if (N ~= "CmdZoneRemoveParts_EX") RemoveParts(CA);
    else if (N ~= "CmdZoneMarkLatch_EX") MarkLatch(CA);
    else if (N ~= "CmdZoneHitBoth_EX") HitBoth(CA);
    else if (N ~= "CmdZoneTerro_EX") Terro(CA);
    else if (N ~= "CmdZoneScene_EX") Scene(false);
    else if (N ~= "CmdZoneSceneB_EX") Scene(true);
    else if (N ~= "CmdZoneSceneFall_EX") { if (default.m_iSceneB < 3) default.m_iSceneB = 3; Scene(true); }
    else if (N ~= "CmdZoneSceneAids_EX") { if (default.m_iSceneB < 6) default.m_iSceneB = 6; Scene(true); }
    else if (N ~= "CmdZoneFallProbe_EX") FallProbe(CA);
    else if (N ~= "CmdZoneCensus_EX") Census(CA);
    else if (N ~= "CmdZoneSafe_EX") Safe(CA);
    else if (N ~= "CmdZoneSceneC_EX") SceneC();
    else if (N ~= "CmdZoneDropNow_EX") DropNow(CA);
    else if (N ~= "CmdZoneSteps_EX") DropSpecial(CA, 0);
    else if (N ~= "CmdZoneCorridor_EX") DropSpecial(CA, 1);
    else if (N ~= "CmdZoneWalk_EX") Walk(CA);
    else if (N ~= "CmdZoneSwing_EX") Swing(CA);
    else if (N ~= "CmdZoneProbe_EX") Probe(CA);
    else if (N ~= "CmdZoneBullets_EX") Bullets(CA);
    else if (N ~= "CmdZoneAim_EX") Aim(CA);
    else if (N ~= "CmdZoneHudOff_EX") HudOption(CA);
    else if (N ~= "CmdZoneHudHide_EX") { CA.m_bZoneHudOff = !CA.m_bZoneHudOff; log("[ZoneTest] hud_hide" @ CA.m_bZoneHudOff); }
    else if (N ~= "CmdZonePistol_EX") { CA.m_Player.SwitchWeapon(2); log("[ZoneTest] pistol"); }
    else if (N ~= "CmdZonePrimary_EX") { CA.m_Player.SwitchWeapon(1); log("[ZoneTest] primary"); }
    else if (N ~= "CmdZoneFaceWall_EX") FaceWall(CA);
    else if (N ~= "CmdZonePartner_EX") Partner(CA);
    else if (N ~= "CmdZoneFaceNear_EX") Face(CA, 2, 60.0);
    else if (N ~= "CmdZoneIsland_EX") IslandDoor(CA);
    else if (N ~= "CmdZoneIslandHole_EX") IslandHoleDoor(CA);
    else if (N ~= "CmdTestGodAmmo_EX") GodAmmo(CA);
    else if (N ~= "CmdTestNoTerro_EX") NoTerro(CA);
    else if (N ~= "CmdTestTrackProbe_EX") TrackProbe(CA);
    else if (N ~= "CmdZoneDecalProbe_EX") DecalProbe(CA, "probe");
    else if (N ~= "CmdZoneDecalClear_EX") DecalClear(CA);
    else if (N ~= "CmdZoneHoleReattach_EX") HoleReattach(CA);
    else if (N ~= "CmdZoneHoleToggle_EX") HoleToggle(CA);
    else if (N ~= "CmdZoneSwing90_EX") Swing90(CA);
    else if (N ~= "CmdTestKillBloodOn_EX") KillBloodOn(CA);
    else if (N ~= "CmdZoneSceneIsland_EX") SceneIsland();
    else if (N ~= "CmdZoneSlabProbe_EX") SlabProbe(CA);
    else
        return false;
    return true;
}

defaultproperties
{
}
