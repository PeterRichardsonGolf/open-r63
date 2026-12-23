// The side rail our irons of the 2.6 mod profile stand on (see SmartTargetIrons): one mesh per listed gun, made by
// tools/gen-side-rail.py from the irons' places there. Its axes are the sight bone's, so it goes where the rear
// sight goes. How a mesh gets into the package: docs/re/static-mesh-import.md.
class SmartTargetSideRail extends Actor;

#exec TEXTURE IMPORT NAME=SideRailSkin FILE=..\SmartTarget\Textures\SideRailSkin.dds MIPS=Off
#exec NEW StaticMesh FILE=..\SmartTarget\StaticMeshes\SideRailAKM.ase NAME=SideRailAKM
#exec NEW StaticMesh FILE=..\SmartTarget\StaticMeshes\SideRailSaiga.ase NAME=SideRailSaiga

simulated event PostBeginPlay()
{
    Super.PostBeginPlay();
    SetTimer(0.5, true);
}

// Gone with the weapon it is on, as the pack's own pieces are.
simulated event Timer()
{
    if (Base == None || Base.bDeleteMe || (Owner != None && Owner.bDeleteMe))
        Destroy();
}

defaultproperties
{
    DrawType=DT_StaticMesh
    RemoteRole=ROLE_None
    m_bDeleteOnReset=True
}
