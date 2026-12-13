//=============================================================================
// SmartTargetDoorHole: the hole a shell leaves where it destroyed a door's latch (a decal now, a holed mesh later). A projector of our own hole texture (tools/gen-door-hole-art.py: a 256 x 256 DXT5 DDS),
// one per face of the leaf, spawned by SmartTargetDoorZones when the latch zone goes. It takes the nearest static-mesh
// actor in its box only (the leaf, not the frame), is not clipped (the leaf's own triangles are drawn with it) and
// blends 1x modulate (PB_Modulate1X: framebuffer times
// texture, so WHITE leaves the leaf as it is and so does a missing texture).
//
// What fix pass 4 found (our black box and white wash, 2026-12-06):
//  - The stock modulate (PB_Modulate) is 2x: its neutral is mid grey and WHITE DOUBLES the leaf. On Island_Dawn the
//    decal's draws had no texture bound (the mark's draw list), an unbound texture reads as white, and the leaf washed
//    near-white. With 1x modulate a missing texture changes nothing (the draws' blend is checked in game_door_zones).
//  - A texture smaller than 256 x 256 (a 64 x 64 DDS, any TGA here) imports with no data (TEXF_NODATA); D3DDrv maps
//    that to D3DFMT_UNKNOWN, our D3D8 layer's stopgap made it a zero-filled texture, and the projector modulated the
//    leaf by black: a solid black box. The art is 256 x 256 DXT5 for that reason.
//  - The texture spans 256 px * DrawScale uu on the leaf (0.5 gives 128 uu). With the leaf at its placed yaw the
//    projector's axis meets its TOP edge at u 0.5 and v grows downward (measured with a texture that encodes u and v in
//    its colours). So the art has a small hole at (0.5, 0.08): about 10 uu under the zone's centre, where this leaf's
//    handle is. Fix pass 4 believed the vertical repeat fell beyond the leaf and that clamping made the decal vanish;
//    fix pass 6 found the repeat on the leaf (a copy one span up) and clamps both axes with the hole still drawn.
// Removed with the door's zone parts (a fall or a break) and on a mission restart. A look only: no sight or fire
// through it.
//
// Fix pass 6 (shot latch and two holes appeared, isl-hole-near: the door swings away after the shell): the
// texture matrix the engine draws this decal with (D3DDrv's, recorded in a mark's draw list) maps the decal's axis to
// v 0.05 while the leaf stands at the yaw the level placed it at, and to v 0.54 once the leaf has turned away from it:
// half a texture span (64 uu) apart, whether the decal rode the leaf (m_bRelative) or was attached afresh there. The art
// is made for the first; on a turned leaf its hole landed about 54 uu above the latch and, V wrapping, a copy 74 uu below
// (docs/re/door-hole-decal-projection.md). So the texture is clamped in v too, and the decal does not ride the leaf: every
// tick the door's rotation differs
// from the one it was placed for, it is put back at the latch's face for the leaf's pose, half a span lower when the leaf
// is turned from its placed yaw, and attached afresh. A still leaf costs one rotator compare per tick. Fix round 1
// measured the rule on a leaf at exactly 90 degrees (axis-aligned again) and on the Bank leaf at 113: turned from the
// placed yaw, not axis alignment (game_test_list_aids' pixel tests).
//=============================================================================
class SmartTargetDoorHole extends Projector;

#exec TEXTURE IMPORT NAME=DoorHole FILE=..\SmartTarget\Textures\DoorHole.dds MIPS=Off

var R6IORotatingDoor m_Door;
var int m_iSide;            // which face: +1 out along the leaf's front normal, -1 out along its back
var rotator m_rPlacedFor;   // the door's rotation the decal was last placed for

// The hole texture clamped on both axes: the engine sets clamp in u for a projector's texture but leaves v to the
// texture's own mode, and a wrapping v drew a copy of the hole one span (128 uu) up the leaf (fix pass 6).
event PostBeginPlay()
{
    local Texture T;

    T = Texture(ProjTexture);
    if (T != None)
    {
        T.UClampMode = TC_Clamp;
        T.VClampMode = TC_Clamp;
    }
    Super.PostBeginPlay();
}

// Whether the leaf stands turned from the yaw the level placed it at (the engine then draws the decal half a span lower).
static function bool Turned(R6IORotatingDoor D)
{
    return ((D.Rotation.Yaw - D.m_iYawInit) & 65535) != 0;
}

// The decal 16 uu out from the latch zone on its face, facing the leaf, for the door as it stands now; attached afresh.
function Place()
{
    local vector C, n;

    C = class'SmartTargetDoorZone'.static.Pos(m_Door, 1);
    n = class'SmartTargetDoorZone'.static.FrontNormal(m_Door);
    if (Turned(m_Door))
        C.Z -= 128.0 * DrawScale;   // half the texture's span on the leaf (256 px * DrawScale)
    DetachProjector(true);
    SetLocation(C + float(m_iSide) * 16.0 * n);
    SetRotation(rotator(-float(m_iSide) * n));
    AttachProjector();
    m_rPlacedFor = m_Door.Rotation;
}

event Tick(float DeltaTime)
{
    if (m_Door == None || m_Door.bDeleteMe)
        return;
    if (m_Door.Rotation != m_rPlacedFor)
        Place();
}

defaultproperties
{
    ProjTexture=Texture'SmartTarget.DoorHole'
    MaterialBlendingOp=PB_None
    FrameBufferBlendingOp=PB_Modulate1X
    FOV=1
    MaxTraceDistance=20
    bProjectBSP=false
    bProjectTerrain=false
    bProjectStaticMesh=true
    bProjectParticles=false
    bProjectActor=false
    bProjectOnlyFirst=true
    bClipBSP=false
    m_bClipStaticMesh=false
    m_bRelative=false
    DrawType=DT_None
    DrawScale=0.5
    bStatic=false
    bNoDelete=false
    bStasis=false
    RemoteRole=ROLE_None
    m_bDeleteOnReset=true
}
