//=============================================================================
// SmartTargetActor: starts the smart-target mod when OpenRVS runs ServerActors in single
// player.
//
// The stock engine spawns ServerActors only when listening for network players. OpenRVS's
// intel widget (openrvs.ini bUseMPModsInSinglePlayer) spawns the ServerActors of the active
// mod's .mod file into the single-player level. The launcher adds this class to that list in
// the overlay's copy of the .mod file. It does nothing but put SmartTargetInstaller on the
// local player; it replaces no controller, console, AI, pawn or menu class.
//=============================================================================
class SmartTargetActor extends Actor;

var bool m_bLogged;

function PostBeginPlay()
{
    Super.PostBeginPlay();
    log("[SmartTarget] actor started");
    SetTimer(0.5, true);
}

event Timer()
{
    local PlayerController PC;
    local int i;
    local Interaction NewI;

    foreach AllActors(class'PlayerController', PC)
    {
        if (PC.Player == None || PC.Player.InteractionMaster == None)
            continue;

        for (i = 0; i < PC.Player.LocalInteractions.Length; i++)
            if (SmartTargetInstaller(PC.Player.LocalInteractions[i]) != None)
                return;

        NewI = PC.Player.InteractionMaster.AddInteraction("SmartTarget.SmartTargetInstaller", PC.Player);
        if (!m_bLogged)
            log("[SmartTarget] installer added:" @ NewI);
        m_bLogged = true;
        return;
    }
}

defaultproperties
{
    bHidden=True
    RemoteRole=ROLE_None
    bAlwaysTick=True
}
