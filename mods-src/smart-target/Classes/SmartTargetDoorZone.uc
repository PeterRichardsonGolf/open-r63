//=============================================================================
// SmartTargetDoorZone: one shootable zone of a door (the latch or a hinge). A hidden, non-blocking touch
// cylinder centred in the leaf's plane, so it reaches past both faces of the leaf and a pellet fired from
// either side touches it before the leaf stops the pellet. It rides on the door (SetBase, hard attach), so it
// turns with the leaf; it never ticks. The zone rule itself is SmartTargetDoorZones' (its m_Owner).
//
// A touch by a bullet logs one line:
//   [Zone] touch door=<name> zone=<latch|hinge_top|hinge_bottom> by=<instigator> weapon_type=<n> dist=<flat uu>
//         face=<front|back>
// "front" is the side the leaf's normal (R6IORotatingDoor.m_vNormal at the leaf's current yaw) points to.
//=============================================================================
class SmartTargetDoorZone extends Actor;

const Z_LATCH = 1;
const Z_HINGE_TOP = 2;
const Z_HINGE_BOTTOM = 4;

var R6IORotatingDoor m_Door;
var int m_iZone;
var int m_iSide;          // 0 in the leaf's plane, 1 out on the front face, -1 out on the back face
var Actor m_Owner;

// The parts of one door: PartCount() of them, part i is zone PartZone(i) on side PartSide(i).
static function int PartCount() { return 4; }

static function int PartZone(int i)
{
    if (i < 2)
        return Z_LATCH;
    if (i == 2)
        return Z_HINGE_TOP;
    return Z_HINGE_BOTTOM;
}

static function int PartSide(int i)
{
    if (i == 0)
        return 1;
    if (i == 1)
        return -1;
    return 0;
}

static function vector Flat(vector V)
{
    V.Z = 0.0;
    return V;
}

// Flat, from the hinge toward the latch along the leaf at its current yaw (the mesh runs along -X).
static function vector LeafDir(R6IORotatingDoor D)
{
    local rotator R;

    R.Yaw = D.Rotation.Yaw;
    return Normal(Flat(-vector(R)));
}

// The leaf's normal at its current yaw (m_vNormal when the door is shut): the "front" face.
static function vector FrontNormal(R6IORotatingDoor D)
{
    local rotator R;

    R.Yaw = D.Rotation.Yaw;
    return Normal(Flat(vector(R) cross vect(0,0,1)));
}

// The zone's centre, in the leaf's plane. The door's location is the hinge line at mid height. Latch: on the
// stock lock band (R6IORotatingDoor.HitLock: 8 to 24 under the centre, 112 uu or more from the hinge), 118 along
// the leaf and 16 under the centre. Hinges: 10 along the leaf, so the jamb does not cover them, 74 above and
// below the centre (the pack's hinge heights).
static function vector Pos(R6IORotatingDoor D, int iZone)
{
    if (iZone == Z_LATCH)
        return D.Location + 118.0 * LeafDir(D) - vect(0,0,16);
    if (iZone == Z_HINGE_TOP)
        return D.Location + 10.0 * LeafDir(D) + vect(0,0,74);
    return D.Location + 10.0 * LeafDir(D) - vect(0,0,74);
}

// A part's centre: the zone's, set out 12 uu on the side's face.
static function vector PartPos(R6IORotatingDoor D, int iZone, int iSide)
{
    return Pos(D, iZone) + float(iSide) * 12.0 * FrontNormal(D);
}

// Collision sizes (radius, half height). The cylinder is vertical and does not turn: its radius is what
// reaches past the leaf's faces (the leaf is 9 to 13 uu thick). The hinges are 32 x 28 (can we
// make the hitboxes larger on the hinges?; they were 14 x 14). Play marks: after the latch swung the leaf, one hinge
// took shells and the other none. Reproduced (game_door_zones, after_the_latch_both_hinges_still_take_shells): from
// the spot in front of the latch the shell's pellets stopped on a vertical surface beside the hinge (the logged pellet
// ends: 29 to 37 uu in plan from the swung leaf's top hinge axis, the surface itself not identified), outside a 14 or
// 24 radius. 32 x 28 still needs aiming at the hinge side: the top hinge
// spans 46 to 102 uu above the leaf's mid height, the bottom one 46 to 102 below it, the latch (12 x 10) sits at
// 118 uu along the leaf, 16 under mid, so the zones do not touch.
static function float Radius(int iZone)
{
    if (iZone == Z_LATCH)
        return 12.0;
    return 32.0;
}

static function float HalfHeight(int iZone)
{
    if (iZone == Z_LATCH)
        return 10.0;
    return 28.0;
}

static function string ZoneWord(int iZone)
{
    if (iZone == Z_LATCH)
        return "latch";
    if (iZone == Z_HINGE_TOP)
        return "hinge_top";
    if (iZone == Z_HINGE_BOTTOM)
        return "hinge_bottom";
    return "none";
}

static function string FaceWord(R6IORotatingDoor D, vector vFrom)
{
    if ((Flat(vFrom - D.Location) dot FrontNormal(D)) >= 0.0)
        return "front";
    return "back";
}

function Init(R6IORotatingDoor D, int iZone, int iSide, Actor Owner)
{
    m_Door = D;
    m_iZone = iZone;
    m_iSide = iSide;
    m_Owner = Owner;
    SetCollisionSize(Radius(iZone), HalfHeight(iZone));
    SetLocation(PartPos(D, iZone, iSide));
    SetRotation(D.Rotation);
    SetBase(D);
}

event Touch(Actor Other)
{
    local Pawn P;
    local int iType;
    local string sBy;

    if (R6AbstractBullet(Other) == None || m_Door == None)
        return;
    P = Other.Instigator;
    iType = -1;
    sBy = "None";
    if (P != None)
    {
        sBy = string(P.Name);
        if (P.EngineWeapon != None)
            iType = int(P.EngineWeapon.m_eWeaponType);
    }
    if (P == None)
        log("[Zone] touch door=" $ m_Door.Name @ "zone=" $ ZoneWord(m_iZone) @ "by=None weapon_type=-1 dist=-1 face=none");
    else
        log("[Zone] touch door=" $ m_Door.Name @ "zone=" $ ZoneWord(m_iZone) @ "by=" $ sBy @ "weapon_type=" $ iType
            @ "dist=" $ int(VSize(Flat(P.Location - Location))) @ "face=" $ FaceWord(m_Door, P.Location));
    if (SmartTargetDoorZones(m_Owner) != None)
        SmartTargetDoorZones(m_Owner).Hit(self, P, Other);
}

defaultproperties
{
    RemoteRole=ROLE_None
    bHidden=true
    bStatic=false
    bNoDelete=false
    bMovable=true
    bAlwaysTick=false
    bHardAttach=true
    bCollideActors=true
    bBlockActors=false
    bBlockPlayers=false
    bProjTarget=false
    bCollideWorld=false
    m_bSeeThrough=true
    m_bPawnGoThrough=true
    m_bBulletGoThrough=true
    m_bDeleteOnReset=true
    CollisionRadius=12.0
    CollisionHeight=10.0
}
