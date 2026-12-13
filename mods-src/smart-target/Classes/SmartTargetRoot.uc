//=============================================================================
// SmartTargetRoot: the in-game menu root, the fallback way into a mission.
//
// The usual way in is SmartTargetActor, spawned from the mod's ServerActors by OpenRVS (with
// bUseMPModsInSinglePlayer=True). Without that, Raven Shield spawns ServerActors only when it
// listens for network players, never in single player. Every mission does build one in-game
// root window, though,
// from the class named by InGameSingleRoot in the menu class defines (R6ClassDefines.ini, or
// the active mod's own defines file). The launcher points that entry here. This class is the
// game's own root window, unchanged, plus one extra interaction (SmartTargetInstaller) added
// when the window is created. The window itself gets no tick while the menu is closed, an
// interaction with bRequiresTick does.
//
// Nothing here replaces R6PlayerController, the console, the AI or any pawn class.
//=============================================================================
class SmartTargetRoot extends R6MenuInGameRootWindow;

function Created()
{
    local int i;
    local Interaction NewI;

    Super.Created();
    log("[SmartTarget] root window created");

    if (Console == None || Console.ViewportOwner == None || Console.Master == None)
        return;

    for (i = 0; i < Console.ViewportOwner.LocalInteractions.Length; i++)
        if (SmartTargetInstaller(Console.ViewportOwner.LocalInteractions[i]) != None)
            return;

    NewI = Console.Master.AddInteraction("SmartTarget.SmartTargetInstaller", Console.ViewportOwner);
    if (SmartTargetInstaller(NewI) == None)
        log("[SmartTarget] could not add the installer");
}

// The console hands every key press to this window before the interactions see it, and Escape opens
// the in-game menu here. While the command list is up, Escape is the list's (close, or back from a
// submenu with the pad), so the menu stays shut; false means handled.
function bool ProcessKeyDown(int Key)
{
    local SmartTargetCA CA;

    if (Key == m_ESCMenuKey && GetPlayerOwner() != None)
    {
        CA = SmartTargetCA(R6PlayerController(GetPlayerOwner()).m_InteractionCA);
        if (CA != None && CA.CmdListUp())
            return false;
    }
    return Super.ProcessKeyDown(Key);
}
