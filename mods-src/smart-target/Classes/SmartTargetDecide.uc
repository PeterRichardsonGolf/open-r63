//=============================================================================
// SmartTargetDecide: team names and a team's condition, decided in one place. Pure functions, so
// the team chips, the captions, the log and the headless tests read the same answer. (Its order
// wheel parts went with the LB order wheel, retired 2026-12-02 for the 8-way command wheels.)
//=============================================================================
class SmartTargetDecide extends Object abstract;

//-----------------------------------------------------------------------------
// Teams
//-----------------------------------------------------------------------------

static function string TeamLabel(int i)
{
    switch (i)
    {
        // The game's own colours: team 0 is red, 1 green, 2 gold (R6GameColors.TeamHUDColor, by
        // R6RainbowTeam.SetTeamColor(m_iRainbowTeamName); the HUD's GREEN TEAM / GOLD TEAM rows).
        case 0: return "Red";
        case 1: return "Green";
        case 2: return "Gold";
        case 3: return "Group";
    }
    return "";
}

// A team's condition from its members' health states: 0 none (no members), 1 healthy, 2 hurt,
// 3 injured, 4 down. Down is no member able to act; injured is any member incapacitated or dead;
// hurt is any wounded.
static function int Condition(int nTotal, int nWounded, int nIncap, int nDead)
{
    if (nTotal <= 0)
        return 0;
    if (nIncap + nDead >= nTotal)
        return 4;
    if (nIncap + nDead > 0)
        return 3;
    if (nWounded > 0)
        return 2;
    return 1;
}

static function string ConditionName(int iCond)
{
    switch (iCond)
    {
        case 1: return "healthy";
        case 2: return "hurt";
        case 3: return "injured";
        case 4: return "down";
    }
    return "none";
}

static function Color ConditionColor(int iCond)
{
    local Color C;

    C.A = 190;
    switch (iCond)
    {
        case 1: C.R = 60;  C.G = 170; C.B = 70;  break;
        case 2: C.R = 205; C.G = 195; C.B = 50;  break;
        case 3: C.R = 230; C.G = 125; C.B = 30;  break;
        case 4: C.R = 200; C.G = 40;  C.B = 40;  break;
        default: C.R = 95; C.G = 95;  C.B = 95;  break;
    }
    return C;
}

//-----------------------------------------------------------------------------
// The self test: the team condition on synthetic cases, logged once at start for the headless
// tests (docs/devenv.md). It touches no world state.
//-----------------------------------------------------------------------------

static function SelfTest()
{
    log("[SmartTarget] decide-test condition 4 0 0 0:" @ ConditionName(Condition(4, 0, 0, 0)));
    log("[SmartTarget] decide-test condition 4 1 0 0:" @ ConditionName(Condition(4, 1, 0, 0)));
    log("[SmartTarget] decide-test condition 3 0 1 2:" @ ConditionName(Condition(3, 0, 1, 2)));
}
