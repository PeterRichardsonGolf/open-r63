//=============================================================================
// SmartTargetDoorSlab: a broken door's leaf falling flat, as a script-animated copy of its static mesh (the engine's
// rigid bodies only step while a pawn ragdoll is live in 1.60; door-fall spike, 2026-12-04). It rolls about the
// leaf's bottom edge, away from the shooter, as a hinged plank under gravity (angle'' = 1.5 g / L * sin(angle))
// from a kick, then a small bounce and rest. The mesh origin is the hinge edge at mid height and the leaf runs
// along the mesh's -X, so the fall is a roll about the mesh's own X axis at the door's yaw.
//
// It stops where the arc meets something (SmartTargetDoorFall.StopDeg), else lies on the floor past the door line
// as SmartTargetDoorFall.Rest found it: about its first pivot (the threshold) until it meets the highest support,
// then, while its centre is past that support, tipping on over it (each pivot a point the slab rests on, at a
// distance up the slab from its bottom edge). No collision: pawns, sight and bullets pass. Deleted on a mission
// restart. Ticks only while it falls.
//
//   [Fall] slab settled t=<s> deg=<n> yaw=<n> loc=<vector> pivot=<index of the pivot it rests on>
//=============================================================================
class SmartTargetDoorSlab extends Actor;

var vector vPivot;        // the bottom edge, under the hinge, on the face that ends up down, upright (the first pivot)
var array<float> fEnd;    // per pivot: the angle (radians) up to which the slab turns about it
var array<float> fPV;     // per pivot: its distance out along vAway from the first pivot
var array<float> fPH;     // per pivot: its height over the first pivot
var array<float> fPD;     // per pivot: its distance up the slab from the bottom edge
var vector vAway;         // flat, away from the shooter
var float fHalfH;         // hinge (mesh origin) height above the floor
var float fHalfT;         // the down face's offset from the hinge plane (SmartTargetDoorFall.FaceOffset)
var float fAng;           // radians, 0 upright, pi/2 flat
var float fStopAng;       // where it comes to rest (the last pivot's end)
var float fW;             // radians per second
var float fK;             // 1.5 g / L
var float fT;             // seconds since the fall began
var int iSign;            // the roll sign that tips the top toward vAway
var int iYAway;           // which side of the leaf (along the mesh Y) faces away
var int iBounces;
var int iYaw;
var bool bDone;

function Fall(R6IORotatingDoor D, StaticMesh SM, vector Away, float HalfH, float HalfT, float W0, array<float> EndDeg,
    array<float> PV, array<float> PH, array<float> PD)
{
    local int i;
    local rotator R;
    local vector X, Y, Z;

    SetStaticMesh(SM);
    SetDrawScale(D.DrawScale);
    SetDrawScale3D(D.DrawScale3D);
    for (i = 0; i < D.Skins.Length; i++)
        Skins[i] = D.Skins[i];
    // The door's lighting flags (without them the slab is drawn brighter than the door).
    bSpecialLit = D.bSpecialLit;
    AmbientGlow = D.AmbientGlow;
    m_bBypassAmbiant = D.m_bBypassAmbiant;
    bStaticLighting = D.bStaticLighting;
    vAway = Away;
    fHalfH = HalfH;
    fHalfT = HalfT;
    fW = W0;
    iYaw = D.Rotation.Yaw;
    fK = 1.5 * Abs(PhysicsVolume.Gravity.Z) / FMax(2.0 * fHalfH, 60.0);
    for (i = 0; i < EndDeg.Length; i++)
    {
        fEnd[i] = FClamp(EndDeg[i], 5.0, 150.0) * 3.14159265 / 180.0;
        fPV[i] = PV[i];
        fPH[i] = PH[i];
        fPD[i] = PD[i];
    }
    if (fEnd.Length == 0)
    {
        fEnd[0] = 3.14159265 / 2.0;
        fPV[0] = 0.0;
        fPH[0] = 0.0;
        fPD[0] = 0.0;
    }
    fStopAng = fEnd[fEnd.Length - 1];
    R.Yaw = iYaw;
    R.Roll = 16384;
    GetAxes(R, X, Y, Z);
    iSign = 1;
    if ((Z dot vAway) < 0.0)
        iSign = -1;
    R.Roll = 0;
    GetAxes(R, X, Y, Z);
    iYAway = 1;
    if ((Y dot vAway) < 0.0)
        iYAway = -1;
    vPivot = Location + float(iYAway) * fHalfT * Y - fHalfH * Z;
    Place();
    Enable('Tick');
}

// The pivot the slab turns about at its angle now: the first whose end it has not passed.
function int Phase()
{
    local int i;

    for (i = 0; i < fEnd.Length - 1; i++)
        if (fAng <= fEnd[i])
            return i;
    return fEnd.Length - 1;
}

function Place()
{
    local rotator R;
    local vector X, Y, Z, P;
    local int i;

    i = Phase();
    R.Yaw = iYaw;
    R.Roll = iSign * int(fAng * 32768.0 / 3.14159265);
    GetAxes(R, X, Y, Z);
    SetRotation(R);
    P = vPivot + fPV[i] * vAway + fPH[i] * vect(0,0,1);
    SetLocation(P - float(iYAway) * fHalfT * Y + (fHalfH - fPD[i]) * Z, true);
}

event Tick(float dt)
{
    if (bDone)
        return;
    fT += dt;
    // Small steps so a 12 fps frame still follows the curve.
    Step(dt * 0.25);
    Step(dt * 0.25);
    Step(dt * 0.25);
    Step(dt * 0.25);
    Place();
    if (bDone)
    {
        log("[Fall] slab settled t=" $ fT @ "deg=" $ int(fAng * 57.2958 + 0.5) @ "yaw=" $ iYaw @ "loc=" $ Location
            @ "pivot=" $ Phase());
        Disable('Tick');
    }
}

function Step(float h)
{
    if (bDone)
        return;
    fW += fK * Sin(fAng) * h;
    fAng += fW * h;
    if (fAng >= fStopAng)
    {
        fAng = fStopAng;
        iBounces++;
        // A heavy board: a small bounce, then it lies still.
        fW = -0.18 * fW;
        if (Abs(fW) < 0.4 || iBounces > 2)
        {
            fW = 0.0;
            bDone = true;
        }
    }
}

defaultproperties
{
    DrawType=DT_StaticMesh
    bStatic=false
    bNoDelete=false
    bMovable=true
    RemoteRole=ROLE_None
    m_bDeleteOnReset=true
    bCollideActors=false
    bBlockActors=false
    bBlockPlayers=false
    bCollideWorld=false
    m_bSeeThrough=true
    m_bBulletGoThrough=true
    bShadowCast=false
    bStaticLighting=true
}
