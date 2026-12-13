//=============================================================================
// SmartTargetAdv: the squad commands' entry points for the roses, the ids of the entries the mod adds
// to the game's team rose, and the fallback for a profile that still has Twi's AdvancedCommands
// console (PlayerConsole=AdvancedCommands.AdvancedConsole). The commands themselves are the
// mod's own (SmartTargetCmds); nothing here depends on that console's package at compile time.
//
// With that console still active, its selection icon would draw on top of the mod's own tags (same
// anchor over the head). The mod sets the console's NoHUDOverlays to True, through the property
// bridge it has always used (GetPropertyText / SetPropertyText), and never writes its selection.
//=============================================================================
class SmartTargetAdv extends Object abstract;

// Ids of the entries added to the game's team rose (Cover Here on floor and wall targets, ROE on all
// but doors). Outside the game's own action ids; only this mod acts on them.
const COVER_ID  = 240;
const ROE_ID    = 242;   // rules of engagement, in the left sector (slot 3)

static function Interaction AdvConsole(PlayerController PC)
{
    if (PC == None || PC.Player == None)
        return None;
    return PC.Player.Console;
}

// Twi's console is the player's console.
static function bool Active(PlayerController PC)
{
    local Interaction C;

    C = AdvConsole(PC);
    return C != None && C.IsA('AdvancedConsole');
}

// Turns Twi's selection icon off (its NoHUDOverlays), once the property reads False.
static function HideTwiIcon(PlayerController PC)
{
    local Interaction C;

    if (!Active(PC))
        return;
    C = AdvConsole(PC);
    if (C.GetPropertyText("NoHUDOverlays") ~= "True")
        return;
    C.SetPropertyText("NoHUDOverlays", "True");
    log("[SmartTarget] Twi's console is active: its selection icon is turned off (NoHUDOverlays)");
}

// The player's smart-target interaction.
static function SmartTargetCA CA(R6PlayerController PC)
{
    if (PC == None)
        return None;
    return SmartTargetCA(PC.m_InteractionCA);
}

// Runs a command by its Twi name, from a rose.
static function RunName(R6PlayerController PC, string Cmd)
{
    local SmartTargetCA C;

    C = CA(PC);
    if (C == None)
        return;
    class'SmartTargetCmds'.static.Run(C, Cmd);
}

static function int CoverId()  { return COVER_ID; }
static function int RoeId()    { return ROE_ID; }

static function bool IsOurId(int Id)
{
    return Id == COVER_ID || Id == ROE_ID;
}

// The team's rules of engagement as the game's variable holds them, read each time the rose draws.
static function string RoeText(R6PlayerController PC)
{
    if (PC == None || PC.m_TeamManager == None)
        return "";
    switch (int(PC.m_TeamManager.m_eMovementMode))
    {
        case 1: return "Infiltrate";
        case 2: return "Recon";
    }
    return "Assault";
}

static function string Label(int Id, optional R6PlayerController PC)
{
    switch (Id)
    {
        case COVER_ID:  return "Cover Here";
        case ROE_ID:    return "ROE: " $ RoeText(PC);
    }
    return "";
}
