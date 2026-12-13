//=============================================================================
// SmartTargetDescBreachGun: the gear menu's entry for the breaching shotgun (SmartTargetBreachGun). The menus list
// every R6GadgetDescription in the active mod's description packages (R6MenuEquipmentDetailControl); the launcher
// adds SmartTarget to that list and to the mod's localisation files (SmartTarget.int, [BreachingShotgun]).
//
// The kit picture is our own (tools/gen-kit-art.py, KitBreachGun: a pump shotgun on a transparent 64 x 64 texture),
// imported into this package, and the region is the gear room's item box, 64 x 56 like every stock item picture
// (R6MenuGearGadget's button is 66 x 58 and draws the region unscaled). It is the package's own default: no script
// of ours runs before the session's first mission, so a picture set at run time is the stock "no item" X there. The
// stock M1 picture is not used: naming R6TextureMenuEquipment in the defaults makes the SDK compiler assert in
// UTexture::Serialize (an uninitialised flag on that 1.60 package), so the package would not build reliably.
//=============================================================================
class SmartTargetDescBreachGun extends R6GadgetDescription;

#exec TEXTURE IMPORT NAME=KitBreachGun FILE=..\SmartTarget\Textures\KitBreachGun.dds MIPS=Off

defaultproperties
{
    m_NameID="BreachingShotgun"
    m_ClassName="SmartTarget.SmartTargetBreachGun"
    m_2DMenuTexture=Texture'SmartTarget.KitBreachGun'
    m_2dMenuRegion=(X=0,Y=4,W=64,H=56)
}
