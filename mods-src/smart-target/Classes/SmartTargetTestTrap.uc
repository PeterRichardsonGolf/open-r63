//=============================================================================
// SmartTargetTestTrap: a test-only door trap (game_smart_stack_check.rs). A device whose circumstantial
// query offers the team one action, labelled "Defuse Trap"; when a team member works it, it logs
// `[TrapTest] worked by=<pawn>` and is gone. With bInert it never accepts the work (the stall test).
// Nothing in a normal game places one: CmdTrapPlace_EX does, in a test.
//=============================================================================
class SmartTargetTestTrap extends R6IODevice
    config;

var config bool bInert;

simulated event R6QueryCircumstantialAction(float fDistance, out R6AbstractCircumstantialActionQuery Query, PlayerController PlayerController)
{
    Query.iHasAction = 1;
    Query.iPlayerActionID = 3;
    Query.iTeamActionID = 3;
    Query.iTeamActionIDList[0] = 3;
    Query.iTeamActionIDList[1] = 0;
    Query.iTeamActionIDList[2] = 0;
    Query.iTeamActionIDList[3] = 0;
    Query.iInRange = 0;
    Query.bCanBeInterrupted = true;
    Query.fPlayerActionTimeRequired = 2.0;
}

simulated function string R6GetCircumstantialActionString(int iAction)
{
    if (iAction == 3)
        return "Defuse Trap";
    return "";
}

simulated function ToggleDevice(R6Pawn aPawn)
{
    if (bInert)
        return;
    log("[TrapTest] worked by=" $ aPawn.Name);
    Destroy();
}

defaultproperties
{
    bNoDelete=false
    bStatic=false
    m_bIsActivated=true
    m_bRainbowCanInteract=true
    m_eAnimToPlay=2
    m_fPlantTimeMin=1.0
    m_fPlantTimeMax=1.0
}
