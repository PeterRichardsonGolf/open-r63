//=============================================================================
// SmartTargetActor: starts the smart-target mod when OpenRVS runs ServerActors in single
// player.
//
// The stock engine spawns ServerActors only when listening for network players. OpenRVS's
// intel widget (openrvs.ini bUseMPModsInSinglePlayer) spawns the ServerActors of the active
// mod's .mod file into the single-player level. The launcher adds this class to that list in
// the overlay's copy of the .mod file. It puts SmartTargetInstaller on the local
// player, keeps the plan windows usable on the gear screen and starts SmartTargetIrons; it replaces no controller, console, AI, pawn or menu class.
//=============================================================================
class SmartTargetActor extends Actor;

var bool m_bLogged;
var bool m_bNoCanted;
var bool m_bCantedAttached;
var Actor m_Canted;

function PostBeginPlay()
{
    Super.PostBeginPlay();
    log("[SmartTarget] actor started");
    SetTimer(0.5, true);
    Spawn(class'SmartTargetIrons');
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

// Community Edition 2.6's canted-sights menu raises its gear screen button four times a second, from
// CantedMenuActor's timer and from CantedMenuHook's PreRender (R6CantedSights). UWindow raises every
// parent with it, so the gear screen covers an open Save, Load or message window and takes its
// keyboard focus. The hook does the same work, so the timer is stopped once the hook is attached, and
// the hook is switched off (not visible: no PreRender) while such a window is open.
//
// The hook outlives a level change and lets go of the old level's actor there. Only the new actor's
// timer attaches it again: it sets the actor's Hook and the hook's Manager together. So the timer must
// run until this level's actor has its Hook; a hook in the player's list says nothing.
function Tick(float Delta)
{
    local PlayerController PC;
    local Interaction Hook;
    local WindowConsole C;
    local R6MenuRootWindow Root;
    local int i;

    if (m_bNoCanted)
        return;
    if (m_Canted == None)
    {
        FindCanted();
        m_bNoCanted = (m_Canted == None);
        return;
    }
    if (m_Canted.bDeleteMe || !CantedAttached())
        return;
    foreach AllActors(class'PlayerController', PC)
    {
        if (PC.Player == None)
            continue;
        for (i = 0; i < PC.Player.LocalInteractions.Length; i++)
            if (PC.Player.LocalInteractions[i] != None && PC.Player.LocalInteractions[i].IsA('CantedMenuHook'))
                Hook = PC.Player.LocalInteractions[i];
        if (Hook == None)
            return;
        m_Canted.SetTimer(0.0, false);
        C = WindowConsole(PC.Player.Console);
        if (C != None)
            Root = R6MenuRootWindow(C.Root);
        Hook.bVisible = !PlanWindowOpen(Root);
        return;
    }
}

// Read as text: no compile dependency on the pack. Empty if a later pack has no such variable.
function bool CantedAttached()
{
    local string sHook;

    if (!m_bCantedAttached)
    {
        sHook = m_Canted.GetPropertyText("Hook");
        m_bCantedAttached = sHook != "" && sHook != "None";
    }
    return m_bCantedAttached;
}

function FindCanted()
{
    local class<Actor> C;

    C = class<Actor>(DynamicLoadObject("R6CantedSights.CantedMenuActor", class'Class', true));
    if (C == None)
        return;
    foreach AllActors(C, m_Canted)
        break;
    if (m_Canted != None)
        log("[SmartTarget] canted sights menu: paused while a plan window is open");
}

function bool PlanWindowOpen(R6MenuRootWindow Root)
{
    return Root != None
        && (IsOpen(Root.m_PopUpSavePlan) || IsOpen(Root.m_PopUpLoadPlan) || IsOpen(Root.m_pSimplePopUp));
}

function bool IsOpen(UWindowWindow W)
{
    return W != None && W.bWindowVisible;
}

defaultproperties
{
    bHidden=True
    RemoteRole=ROLE_None
    bAlwaysTick=True
}
