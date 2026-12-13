//=============================================================================
// SmartTargetDoorFall: a door that loses its latch and both hinges falls flat as one piece, away from the
// shooter of the last hit (static helpers; the slab is SmartTargetDoorSlab).
//
// The quiet break does what the stock explosive break does for the game's state, without its blast: the door is
// unlocked and its lock and hit points go to 0; SetNewDamageState(0) breaks it (mesh and collision gone, both door
// nodes free, the portal open); any breaching charge on it goes as the stock break sends it (DoorExploded, no
// detonation); mission objectives hear IObjectDestroyed; and the plank debris the damage state spawns is removed.
// No explosion sound and no noise for the AI.
//
//   [Fall] drop door=<name> away=<vector> reverse=<fell toward the shooter> half_h=<uu> face_off=<uu>
//          floor_at_landing=<z> floor_at_door=<z> stop_deg=<arc> rest=<deg@out,up,along;...> charges=<n>
//          debris_removed=<n> yaw=<n> objective=<IObjectDestroyed sent>
//   [Fall] arc door=<name> blocked_at=<deg> lat=<uu> by=<actor> hit=<vector> from=<vector> in_solid=<started in solid>
//=============================================================================
class SmartTargetDoorFall extends Object abstract;

static function vector Flat(vector V)
{
    V.Z = 0.0;
    return V;
}

// The leaf's normal at its current yaw, flipped to point away from the shooter.
static function vector AwayFrom(R6IORotatingDoor D, vector vShooter)
{
    local vector n, Mid;

    n = class'SmartTargetDoorZone'.static.FrontNormal(D);
    Mid = D.Location + 64.0 * class'SmartTargetDoorZone'.static.LeafDir(D);
    if ((Flat(Mid - vShooter) dot n) < 0.0)
        n = -n;
    return n;
}

// The pivot's height and the leaf's half thickness (Drop uses FaceOffset for the slab), by traces before the break. HalfH is the leaf's middle (the
// door's location) over the floor at the door line: the higher of the floors 8 uu out on each face, so the pivot
// sits on the threshold whichever side a stair or a lower room starts (a trace that starts in solid, a face against
// a wall, is left out). 114 when neither side finds a floor.
static function Measure(Actor Ctx, R6IORotatingDoor D, vector Away, out float HalfH, out float HalfT)
{
    local vector Mid, A, HitA, HitB, HitN;
    local Actor H1, H2;
    local int k;
    local float fFloor;
    local bool bFloor;

    Mid = D.Location + 64.0 * class'SmartTargetDoorZone'.static.LeafDir(D);
    HalfH = 114.0;
    for (k = -1; k <= 1; k += 2)
    {
        A = Mid + float(k) * 8.0 * Away;
        if (Ctx.Trace(HitA, HitN, A - vect(0,0,400), A, false) != None && VSize(HitA - A) > 0.5 && (!bFloor || HitA.Z > fFloor))
        {
            bFloor = true;
            fFloor = HitA.Z;
        }
    }
    if (bFloor)
        HalfH = D.Location.Z - fFloor;
    H1 = Ctx.Trace(HitA, HitN, Mid + 30.0 * Away, Mid - 30.0 * Away, true);
    H2 = Ctx.Trace(HitB, HitN, Mid - 30.0 * Away, Mid + 30.0 * Away, true);
    HalfT = 2.5;
    if (H1 == D && H2 == D)
        HalfT = 0.5 * VSize(HitA - HitB);
}

// How far the leaf's face toward Away (the face that ends up down) stands out from the hinge plane (the mesh
// origin's plane; the leaf is not centred on it): the farthest of nine traces from that side onto the leaf, a
// quarter, a half and three quarters along it, 40 uu over, at and under its middle (a trace that starts in solid,
// against a wall, is left out). 6.5 when none meets the leaf.
static function float FaceOffset(Actor Ctx, R6IORotatingDoor D, vector Away)
{
    local vector L, P, Hit, HitN, Start;
    local int i, j;
    local float f, fBest;

    L = class'SmartTargetDoorZone'.static.LeafDir(D);
    fBest = -1.0;
    for (i = 1; i <= 3; i++)
        for (j = -1; j <= 1; j++)
        {
            P = D.Location + 32.0 * float(i) * L + 40.0 * float(j) * vect(0,0,1);
            Start = P + 24.0 * Away;
            if (Ctx.Trace(Hit, HitN, P - 24.0 * Away, Start, false) == D && VSize(Hit - Start) > 0.5)
            {
                f = (Hit - P) dot Away;
                fBest = FMax(fBest, f);
            }
        }
    if (fBest < 0.0)
        return 6.5;
    return fBest;
}

// The floor's height at the slab's landing line (the far edge, 2 x HalfH out from the door line), at the leaf's
// middle; the door's own floor height when no floor is found within 300 uu.
static function float FloorAtLanding(Actor Ctx, R6IORotatingDoor D, vector Away, float HalfH)
{
    local vector P, Hit, HitN;

    P = D.Location + 64.0 * class'SmartTargetDoorZone'.static.LeafDir(D) + 2.0 * HalfH * Away;
    if (Ctx.Trace(Hit, HitN, P - vect(0,0,300), P + vect(0,0,40), false) != None)
        return Hit.Z;
    return D.Location.Z - HalfH;
}

// The arc of the leaf's top edge, in 15 degree steps, at three points along the leaf, traced against the world
// (level and static meshes): 90 when it is free, else the first blocked step's angle minus 5 (at least 5). A step
// whose trace starts in solid is blocked too: that face is against a wall or a frame (Drop then tries the other
// face).
static function float StopDeg(Actor Ctx, R6IORotatingDoor D, vector Away, float HalfH)
{
    local vector Base, A, B, Hit, HitN, L;
    local int iStep, k;
    local float fA0, fA1, fLat;
    local Actor H;

    L = class'SmartTargetDoorZone'.static.LeafDir(D);
    for (iStep = 1; iStep <= 6; iStep++)
    {
        fA0 = float(iStep - 1) * 15.0 * 3.14159265 / 180.0;
        fA1 = float(iStep) * 15.0 * 3.14159265 / 180.0;
        for (k = 0; k < 3; k++)
        {
            fLat = 16.0 + 48.0 * float(k);
            Base = D.Location + fLat * L - vect(0,0,1) * HalfH;
            // 30 uu under the top edge (the leaf's top overlaps the frame head's rebate) and 12 uu out from the hinge
            // line (past the leaf's thicker face).
            A = Base + (2.0 * HalfH - 30.0) * (Cos(fA0) * vect(0,0,1) + Sin(fA0) * Away) + 12.0 * Away;
            B = Base + (2.0 * HalfH - 30.0) * (Cos(fA1) * vect(0,0,1) + Sin(fA1) * Away) + 12.0 * Away;
            if (iStep == 6)
                B.Z = FMax(B.Z, Base.Z + 12.0);
            H = Ctx.Trace(Hit, HitN, B, A, false);
            // The door's own leaf is world geometry to a trace, and it is broken before the slab moves.
            if (H != None && H != D)
            {
                log("[Fall] arc door=" $ D.Name @ "blocked_at=" $ iStep * 15 @ "lat=" $ int(fLat) @ "by=" $ H @ "hit=" $ Hit @ "from=" $ A
                    @ "in_solid=" $ (VSize(Hit - A) < 0.5));
                return FMax(float(iStep) * 15.0 - 5.0, 5.0);
            }
        }
    }
    return 90.0;
}

// The floor under the slab's path past the door line, as heights over the pivot (the floor at the door line): 28
// rows, 8 uu apart out from the door line along Away, each the highest of five traces across the leaf's width
// (from 48 uu over the pivot down; a trace that starts in solid counts 48). -10000: no floor under that row.
static function Profile(Actor Ctx, R6IORotatingDoor D, vector Away, float HalfH, out array<float> H)
{
    local vector L, Base, P, Start, Hit, HitN;
    local float fBest;
    local int k, i;
    local Actor A;

    L = class'SmartTargetDoorZone'.static.LeafDir(D);
    Base = D.Location - HalfH * vect(0,0,1);
    H.Remove(0, H.Length);
    for (k = 0; k < 28; k++)
    {
        fBest = -10000.0;
        for (i = 0; i < 5; i++)
        {
            P = Base + (4.0 + 30.0 * float(i)) * L + 8.0 * float(k + 1) * Away;
            Start = P + vect(0,0,48);
            A = Ctx.Trace(Hit, HitN, P - (2.0 * HalfH + 64.0) * vect(0,0,1), Start, false);
            if (A == None || A == D)
                continue;
            if (VSize(Hit - Start) < 0.5)
                fBest = FMax(fBest, 48.0);
            else
                fBest = FMax(fBest, Hit.Z - Base.Z);
        }
        H[k] = fBest;
    }
}

// How the slab comes to rest on the profile (rows 8 uu apart), as a plank of length 2 x HalfH: it rolls about its
// pivot until its line meets the support with the highest elevation from the pivot (a rise of 3 uu or less counts
// as level: a strip or a rug); while its centre (HalfH up the slab) is past the farthest support on that line, it
// tips on over that support, at most three times. With no support at all in reach it hangs 30 degrees past flat
// (from the first pivot) or stays as it lay. Out: per pivot, the slab angle where it hands over to the next (deg
// from upright; the last is where the slab rests), its row distance out and height over the first pivot, and its
// distance up the slab from the bottom edge.
static function Rest(array<float> H, float HalfH, out array<float> EndDeg, out array<float> PV, out array<float> PH, out array<float> PD)
{
    local float cv, ch, cd, v, dh, e, fBest, fBestV, fBestH, d;
    local int k, iter, n;

    EndDeg.Remove(0, EndDeg.Length);
    PV.Remove(0, PV.Length);
    PH.Remove(0, PH.Length);
    PD.Remove(0, PD.Length);
    for (iter = 0; iter < 4; iter++)
    {
        fBest = -100.0;
        for (k = 0; k < H.Length; k++)
        {
            v = 8.0 * float(k + 1);
            if (v <= cv + 1.0 || H[k] < -5000.0 || v - cv > 2.0 * HalfH - cd)
                continue;
            dh = H[k] - ch;
            if (dh > 0.0 && dh <= 3.0)
                dh = 0.0;
            e = Atan(dh / (v - cv));
            // The same line within half a degree: the farther support is the one it tips over.
            if (e > fBest + 0.0087 || (e >= fBest - 0.0087 && fBest > -100.0))
            {
                if (e > fBest + 0.0087)
                    fBest = e;
                fBestV = v;
                fBestH = ch + dh;
            }
        }
        n = EndDeg.Length;
        PV[n] = cv;
        PH[n] = ch;
        PD[n] = cd;
        if (fBest <= -100.0)
        {
            // Nothing in reach: from the first pivot it hangs 30 degrees past flat; after a tip it stays as it lay.
            if (n == 0)
                EndDeg[n] = 120.0;
            else
            {
                EndDeg[n] = EndDeg[n - 1];
                break;
            }
            break;
        }
        // Never steeper than 60 degrees past flat.
        EndDeg[n] = FMin(90.0 - fBest * 57.29578, 150.0);
        if (n > 0 && EndDeg[n] <= EndDeg[n - 1] + 0.5)
        {
            // It cannot tip any further this way: it rests where the last pivot left it.
            EndDeg[n] = EndDeg[n - 1];
            break;
        }
        d = cd + Sqrt(Square(fBestV - cv) + Square(fBestH - ch));
        if (d >= HalfH || fBest > 0.0)
            break;
        cv = fBestV;
        ch = fBestH;
        cd = d;
    }
}

static function int Debris(R6IORotatingDoor D)
{
    local Actor A;
    local int n;

    foreach D.DynamicActors(class'Actor', A)
    {
        if (A.IsA('R6BreakableDoor') && VSize(A.Location - D.Location) < 400.0)
        {
            n++;
            A.Destroy();
        }
    }
    return n;
}

// The quiet break; returns the number of charges sent off the door. nDebris: plank debris actors removed.
static function int QuietBreak(R6IORotatingDoor D, Pawn P, out int nDebris)
{
    local array<R6AbstractBullet> L;
    local int i;

    D.UnlockDoor();
    D.m_iCurrentLockHP = 0;
    D.m_iCurrentHitPoints = 0;
    D.SetNewDamageState(0.0);
    for (i = 0; i < D.m_BreachAttached.Length; i++)
        L[i] = D.m_BreachAttached[i];
    for (i = 0; i < L.Length; i++)
    {
        if (L[i] == None)
            continue;
        D.RemoveBreach(L[i]);
        L[i].DoorExploded();
    }
    D.m_BreachAttached.Remove(0, D.m_BreachAttached.Length);
    if (R6AbstractGameInfo(D.Level.Game) != None)
        R6AbstractGameInfo(D.Level.Game).IObjectDestroyed(P, D);
    nDebris = Debris(D);
    return L.Length;
}

// Measures, breaks quietly, spawns the slab and starts it. Ctx: any actor of the level. The door falls away from the
// shooter, unless that face is blocked in the arc's first step (a wall right behind a leaf that stands open against
// it) and the other face is freer: then it falls toward him. A free arc lies on the floor's profile (Rest); a
// blocked one stops at the arc.
static function SmartTargetDoorSlab Drop(Actor Ctx, R6IORotatingDoor D, Pawn Shooter)
{
    local StaticMesh SM;
    local vector Away, Loc, vFrom;
    local rotator Rot;
    local float HalfH, HalfT, fStop, fBack, fLanding;
    local int nCharges, nDebris, i;
    local bool bReverse;
    local SmartTargetDoorSlab S;
    local array<float> Prof, EndDeg, PV, PH, PD;
    local string sRest;

    if (D == None || D.m_bBroken)
        return None;
    SM = D.StaticMesh;
    Loc = D.Location;
    Rot = D.Rotation;
    vFrom = Ctx.Location;
    if (Shooter != None)
        vFrom = Shooter.Location;
    Away = AwayFrom(D, vFrom);
    Measure(Ctx, D, Away, HalfH, HalfT);
    fStop = StopDeg(Ctx, D, Away, HalfH);
    if (fStop < 15.0)
    {
        fBack = StopDeg(Ctx, D, -Away, HalfH);
        if (fBack > fStop)
        {
            bReverse = true;
            Away = -Away;
            fStop = fBack;
        }
    }
    HalfT = FaceOffset(Ctx, D, Away);
    fLanding = FloorAtLanding(Ctx, D, Away, HalfH);
    Profile(Ctx, D, Away, HalfH, Prof);
    Rest(Prof, HalfH, EndDeg, PV, PH, PD);
    if (fStop < 90.0 && fStop < EndDeg[0])
    {
        // Blocked in the arc: it leans on what stopped it, about its own pivot.
        EndDeg.Remove(1, EndDeg.Length - 1);
        EndDeg[0] = fStop;
    }
    for (i = 0; i < EndDeg.Length; i++)
        sRest = sRest $ int(EndDeg[i]) $ "@" $ int(PV[i]) $ "," $ int(PH[i]) $ "," $ int(PD[i]) $ ";";
    nCharges = QuietBreak(D, Shooter, nDebris);
    S = Ctx.Spawn(class'SmartTargetDoorSlab', , , Loc, Rot, true);
    log("[Fall] drop door=" $ D.Name @ "away=" $ Away @ "reverse=" $ bReverse @ "half_h=" $ int(HalfH) @ "face_off=" $ HalfT
        @ "floor_at_landing=" $ int(fLanding) @ "floor_at_door=" $ int(D.Location.Z - HalfH) @ "stop_deg=" $ int(fStop) @ "rest=" $ sRest
        @ "charges=" $ nCharges @ "debris_removed=" $ nDebris @ "yaw=" $ Rot.Yaw @ "objective=" $ (R6AbstractGameInfo(D.Level.Game) != None)
        @ "slab=" $ S);
    if (S != None)
        S.Fall(D, SM, Away, HalfH, HalfT, 2.3, EndDeg, PV, PH, PD);
    return S;
}
