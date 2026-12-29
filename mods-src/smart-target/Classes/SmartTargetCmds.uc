//=============================================================================
// SmartTargetCmds: the squad commands of the smart-target mod, written for the mod's own
// group (SmartTargetCA.m_Group, operators of any team). They carry the names of the
// Advanced Console Commands by Twi (Action_EX, Hold_EX, ...), so a key bound to one of those names
// in user.ini keeps working with the game's own console: SmartTargetCA.KeyEvent asks the
// player's key bindings which key holds each name, the way it already does for SmartCommand.
//
// Behaviour follows the commands' manual: with operators selected a command applies to all of
// them; with none selected it applies to the player's team (or to every sniper).
//=============================================================================
class SmartTargetCmds extends Object abstract;

static function int NameCount() { return 171; }

static function string NameAt(int i)
{
    switch (i)
    {
        case 0:  return "Action_EX";
        case 1:  return "MoveOut_EX";
        case 2:  return "Cover_EX";
        case 3:  return "Hold_EX";
        case 4:  return "SelectTeam_EX";
        case 5:  return "SelectTeam1_EX";
        case 6:  return "SelectTeam2_EX";
        case 7:  return "SelectTeam3_EX";
        case 8:  return "NextMember_EX";
        case 9:  return "PreviousMember_EX";
        case 10: return "NextTeam_EX";
        case 11: return "PreviousTeam_EX";
        case 12: return "SnipersTag_EX";
        case 13: return "SnipersFree_EX";
        case 14: return "NoHUD_EX";
        case 15: return "NoHud_EX";
        case 16: return "Debug_EX";
        case 17: return "SelectNext_EX";
        case 18: return "SelectPrev_EX";
        case 19: return "Search_EX";
        case 20: return "SearchHold_EX";
        case 21: return "SearchStop_EX";
        case 22: return "SearchTest_EX";
        case 23: return "SearchArm_EX";
        case 24: return "DebugTagAll_EX";
        case 25: return "SearchLock_EX";
        case 26: return "SearchClimbFlag_EX";
        case 27: return "StockMove_EX";
        case 28: return "SearchRestart_EX";
        case 29: return "SearchCareful_EX";
        case 30: return "SearchLadder_EX";
        case 31: return "CmdFaceDoor_EX";
        case 32: return "CmdCheckCrack_EX";
        case 33: return "CmdOpenWheelDoor_EX";
        case 34: return "CmdBreachClear_EX";
        case 35: return "CmdBreachFlash_EX";
        case 36: return "CmdBreachGas_EX";
        case 37: return "CmdBreach_EX";
        case 38: return "CmdShotgunClear_EX";
        case 39: return "CmdShotgunFlash_EX";
        case 40: return "CmdPeekClear_EX";
        case 41: return "CmdEaseOpen_EX";
        case 42: return "CmdPeek_EX";
        case 43: return "CmdOnMyGrenade_EX";
        case 44: return "CmdBreachZulu_EX";
        case 45: return "CmdBreachSetup_EX";
        case 46: return "CmdKitCharge_EX";
        case 47: return "CmdKitFlash_EX";
        case 48: return "CmdKitGas_EX";
        case 49: return "CmdKitShotgun_EX";
        case 50: return "CmdPlayerThrow_EX";
        case 51: return "CmdLockDoor_EX";
        case 52: return "CmdKitStrip_EX";
        case 53: return "CqbPlantThreat_EX";
        case 54: return "CmdBreachSetupToward_EX";
        case 55: return "CmdFireState_EX";
        case 56: return "CmdPlayerOnNode_EX";
        case 57: return "CmdPlayerAside_EX";
        case 58: return "CmdBreachOpenDoor_EX";
        case 59: return "CmdBreachCloseDoor_EX";
        case 60: return "CmdBreachKillWorker_EX";
        case 61: return "CmdBreachZuluOnPlace_EX";
        case 62: return "CmdBreachProbe_EX";
        case 63: return "CmdBreachGoWatch_EX";
        case 64: return "CmdBreachSetterStay_EX";
        case 65: return "CmdBreachOpenWide_EX";
        case 66: return "CmdBreachFreeze_EX";
        case 67: return "CmdLockDoorHard_EX";
        case 68: return "CmdKitAA12_EX";
        case 69: return "CmdBreachCloseOrder_EX";
        case 70: return "CmdBreachTrap_EX";
        case 71: return "CmdBreachTeamUp_EX";
        case 72: return "CmdBreachStockClear_EX";
        case 73: return "CmdTeamOrder_EX";
        case 74: return "CmdTeamProbe_EX";
        case 75: return "CmdTeamKill_EX";
        case 76: return "CmdTeamZuluArm_EX";
        case 77: return "CmdTeamPlanArm_EX";
        case 78: return "CmdTrapPlace_EX";
        case 79: return "CmdTrapCheck_EX";
        case 80: return "CmdTrapDefuse_EX";
        case 81: return "CmdComplyProbe_EX";
        case 82: return "CmdComplyNow_EX";
        case 83: return "CmdPeekClearOpen_EX";
        case 84: return "CmdFaceMember_EX";
        case 85: return "CmdFaceAiMember_EX";
        case 86: return "CmdFaceTerrorist_EX";
        case 87: return "CmdOpenDoorStock_EX";
        case 88: return "CmdKitStripCharges_EX";
        case 89: return "CmdTrapRemove_EX";
        case 90: return "CmdFaceDoorLeaf_EX";
        case 91: return "CmdTeamKillSoon_EX";
        case 92: return "CmdZoneDoor_EX";
        case 93: return "CmdZoneSpawn_EX";
        case 94: return "CmdZoneNext_EX";
        case 95: return "CmdZoneFace_EX";
        case 96: return "CmdZoneFaceBack_EX";
        case 97: return "CmdZoneSwing_EX";
        case 98: return "CmdZoneProbe_EX";
        case 99: return "CmdZoneBullets_EX";
        case 100: return "CmdZoneAim_EX";
        case 101: return "CmdZoneFaceAway_EX";
        case 102: return "CmdZoneFaceToward_EX";
        case 103: return "CmdZoneFaceFar_EX";
        case 104: return "CmdZoneDoorProbe_EX";
        case 105: return "CmdZoneFrag_EX";
        case 106: return "CmdZoneBreakLoud_EX";
        case 107: return "CmdZoneRemoveParts_EX";
        case 108: return "CmdZoneMarkLatch_EX";
        case 109: return "CmdZoneHitBoth_EX";
        case 110: return "CmdZoneTerro_EX";
        case 111: return "CmdZoneScene_EX";
        case 112: return "CmdZoneSceneB_EX";
        case 113: return "CmdZoneSceneFall_EX";
        case 114: return "CmdZoneFallProbe_EX";
        case 115: return "CmdZoneDropNow_EX";
        case 116: return "CmdZoneSteps_EX";
        case 117: return "CmdZoneCorridor_EX";
        case 118: return "CmdZoneWalk_EX";
        case 119: return "CmdZoneSceneAids_EX";
        case 120: return "CmdZoneCensus_EX";
        case 121: return "CmdZoneSceneC_EX";
        case 122: return "CmdZoneSafe_EX";
        case 123: return "CmdBreachGunProbe_EX";
        case 124: return "CmdGearListProbe_EX";
        case 125: return "CmdPawnKit_EX";
        case 126: return "CmdGunRange_EX";
        case 127: return "CmdGunDummy_EX";
        case 128: return "CmdGunDummyProbe_EX";
        case 129: return "CmdGunAimLeaf_EX";
        case 130: return "CmdKitBreachGun_EX";
        case 131: return "CmdKitBreachGun2_EX";
        case 132: return "CmdGunOneShell_EX";
        case 133: return "CmdGunOneShellSpare_EX";
        case 134: return "CmdZoneHudOff_EX";
        case 135: return "CmdZoneHudHide_EX";
        case 136: return "CmdZonePistol_EX";
        case 137: return "CmdZonePrimary_EX";
        case 138: return "CmdZoneFaceWall_EX";
        case 139: return "CmdZonePartner_EX";
        case 140: return "CmdZoneFaceNear_EX";
        case 141: return "CmdZoneIsland_EX";
        case 142: return "CmdZoneSceneIsland_EX";
        case 143: return "CmdZoneSlabProbe_EX";
        case 144: return "CmdPossessOnDraw_EX";
        case 145: return "CmdPossessOnShot_EX";
        case 146: return "CmdPossessOnBack_EX";
        case 147: return "CmdOverlapSwitch_EX";
        case 148: return "CmdPossessFirstAi_EX";
        case 149: return "CmdPossessOnChain_EX";
        case 150: return "CmdEmptyHands_EX";
        case 151: return "CmdZoneIslandHole_EX";
        case 152: return "CmdTestGodAmmo_EX";
        case 153: return "CmdKitBreachGunSelf_EX";
        case 154: return "CmdTestNoTerro_EX";
        case 155: return "SearchCoolAll_EX";
        case 156: return "CmdDefuseLegend_EX";
        case 157: return "CmdTestTrackProbe_EX";
        case 158: return "CmdZoneDecalProbe_EX";
        case 159: return "CmdZoneDecalClear_EX";
        case 160: return "CmdZoneHoleReattach_EX";
        case 161: return "CmdZoneHoleToggle_EX";
        case 162: return "CmdZoneSwing90_EX";
        case 163: return "CmdTestKillBloodOn_EX";
        case 164: return "CmdDeviceRaised_EX";
        case 165: return "CmdDeviceFarUp_EX";
        case 166: return "CmdBreachKillFront_EX";
        case 167: return "CmdBulletSpent_EX";
        case 168: return "CmdBulletLive_EX";
        case 169: return "CmdBulletPool_EX";
        case 170: return "CmdBulletGrenade_EX";
    }
    return "";
}

static function Run(SmartTargetCA CA, string N)
{
    if (CA == None || CA.m_Player == None || CA.m_Player.m_pawn == None || CA.m_Player.m_TeamManager == None)
        return;
    if (CA.m_Player.Level.NetMode != NM_Standalone)
        return;
    CA.GroupSync();
    log("[SmartTarget] command" @ N @ "group:" $ CA.GroupText());
    if (N ~= "Action_EX")             CA.SmartCommand();
    else if (N ~= "MoveOut_EX")       MoveOut(CA);
    else if (N ~= "Cover_EX")         Cover(CA);
    else if (N ~= "Hold_EX")          Hold(CA);
    else if (N ~= "SelectTeam_EX")    SelectTeam(CA, 0);
    else if (N ~= "SelectTeam1_EX")   SelectTeam(CA, 1);
    else if (N ~= "SelectTeam2_EX")   SelectTeam(CA, 2);
    else if (N ~= "SelectTeam3_EX")   SelectTeam(CA, 3);
    else if (N ~= "NextMember_EX")    SwitchMember(CA, true);
    else if (N ~= "PreviousMember_EX") SwitchMember(CA, false);
    else if (N ~= "NextTeam_EX")      SwitchTeam(CA, true);
    else if (N ~= "PreviousTeam_EX")  SwitchTeam(CA, false);
    else if (N ~= "SnipersTag_EX")    SnipersTag(CA, None);
    else if (N ~= "SnipersFree_EX")   SnipersFree(CA);
    else if (N ~= "NoHUD_EX" || N ~= "NoHud_EX") NoHud(CA);
    else if (N ~= "Debug_EX")         Debug(CA);
    else if (N ~= "SelectNext_EX")    SelectStep(CA, 1);
    else if (N ~= "SelectPrev_EX")    SelectStep(CA, -1);
    else if (N ~= "DebugTagAll_EX")   DebugTagAll(CA);
    else if (N ~= "StockMove_EX")     StockMove(CA);
    else if (N ~= "Search_EX" || N ~= "SearchHold_EX") Search(CA);
    else if (N ~= "SearchCareful_EX") SearchCareful(CA);
    else if (N ~= "SearchStop_EX")    SearchStop(CA);
    else if (N ~= "SearchClimbFlag_EX") class'SmartTargetSearchTest'.static.ClimbFlag(CA);
    else if (N ~= "SearchLock_EX")    class'SmartTargetSearchTest'.static.Lock(CA);
    else if (N ~= "SearchRestart_EX") class'SmartTargetSearchTest'.static.Restart(CA);
    else if (N ~= "SearchLadder_EX")   class'SmartTargetSearchTest'.static.LadderArm(CA);
    else if (N ~= "CmdFaceDoor_EX")    class'SmartTargetCmdTest'.static.FaceDoor(CA);
    else if (N ~= "CmdCheckCrack_EX")  class'SmartTargetCmdTest'.static.ForceCrack(CA);
    else if (N ~= "CmdOpenWheelDoor_EX") class'SmartTargetCmdTest'.static.ArmOpenWheelDoor(CA);
    else if (N ~= "CmdBreachClear_EX")  CA.BreachCmd("BreachClear");
    else if (N ~= "CmdBreachFlash_EX")  CA.BreachCmd("BreachFlashClear");
    else if (N ~= "CmdBreachGas_EX")    CA.BreachCmd("BreachGasClear");
    else if (N ~= "CmdBreach_EX")       CA.BreachCmd("Breach");
    else if (N ~= "CmdShotgunClear_EX") CA.BreachCmd("ShotgunClear");
    else if (N ~= "CmdShotgunFlash_EX") CA.BreachCmd("ShotgunFlashClear");
    else if (N ~= "CmdPeekClear_EX")    CA.BreachCmd("PeekClear");
    else if (N ~= "CmdEaseOpen_EX")     CA.BreachCmd("EaseOpen");
    else if (N ~= "CmdPeek_EX")         CA.BreachCmd("Peek");
    else if (N ~= "CmdOnMyGrenade_EX")  CA.BreachCmd("OnMyGrenade");
    else if (N ~= "CmdPeekClearOpen_EX") CA.BreachCmd("PeekClearOpen");
    else if (N ~= "CmdFireState_EX")   class'SmartTargetCmdTest'.static.FireState(CA);
    else if (N ~= "CmdTeamOrder_EX")   class'SmartTargetCmdTest'.static.TeamOrder(CA);
    else if (N ~= "CmdTeamProbe_EX")   class'SmartTargetCmdTest'.static.TeamProbe(CA);
    else if (N ~= "CmdOpenDoorStock_EX") class'SmartTargetCmdTest'.static.OpenDoorStock(CA);
    else if (N ~= "CmdFaceMember_EX")  class'SmartTargetCmdTest'.static.BringAhead(CA, 0);
    else if (N ~= "CmdFaceAiMember_EX") class'SmartTargetCmdTest'.static.BringAhead(CA, 1);
    else if (N ~= "CmdFaceTerrorist_EX") class'SmartTargetCmdTest'.static.BringAhead(CA, 2);
    else if (N ~= "CmdComplyProbe_EX") class'SmartTargetCmdTest'.static.ComplyProbe(CA);
    else if (N ~= "CmdComplyNow_EX")   { CA.OpenCmdList(); CA.ComplyOrder(); }
    else if (N ~= "CmdTrapPlace_EX")   class'SmartTargetCmdTest'.static.TrapPlace(CA);
    else if (N ~= "CmdDeviceRaised_EX") class'SmartTargetCmdTest'.static.DeviceOrder(CA, 110.0);
    else if (N ~= "CmdDeviceFarUp_EX") class'SmartTargetCmdTest'.static.DeviceOrder(CA, 700.0);
    else if (N ~= "CmdTrapRemove_EX")  class'SmartTargetCmdTest'.static.TrapRemove(CA);
    else if (N ~= "CmdFaceDoorLeaf_EX") class'SmartTargetCmdTest'.static.FaceDoorLeaf(CA);
    else if (N ~= "CmdTrapCheck_EX")   CA.TrapCheckOrder(CA.m_Player.m_CurrentCircumstantialAction, CA.DoorAhead());
    else if (N ~= "CmdTrapDefuse_EX")  CA.DefuseTrapOrder(CA.DoorAhead());
    else if (N ~= "CmdBulletSpent_EX") class'SmartTargetCmdTest'.static.Bullet(CA, 0);
    else if (N ~= "CmdBulletLive_EX")  class'SmartTargetCmdTest'.static.Bullet(CA, 1);
    else if (N ~= "CmdBulletPool_EX")  class'SmartTargetCmdTest'.static.Bullet(CA, 2);
    else if (N ~= "CmdBulletGrenade_EX") class'SmartTargetCmdTest'.static.Bullet(CA, 3);
    else if (N ~= "CmdTeamKill_EX")    class'SmartTargetCmdTest'.static.TeamKill(CA, 2);
    else if (N ~= "CmdTeamKillSoon_EX") { CA.m_iTestKillSlot = 2; CA.m_fTestKillAt = CA.m_Player.Level.TimeSeconds + 1.0; log("[TeamTest] kill soon slot=2 in 1 s"); }
    else if (N ~= "CmdTeamZuluArm_EX") class'SmartTargetCmdTest'.static.TeamZuluArm(CA);
    else if (N ~= "CmdTeamPlanArm_EX") class'SmartTargetCmdTest'.static.TeamPlanArm(CA);
    else if (N ~= "CmdDefuseLegend_EX") { CA.m_bTestLegend = !CA.m_bTestLegend; log("[Cmd] test defuse legend" @ CA.m_bTestLegend); }
    else if (N ~= "CqbPlantThreat_EX")  { CA.Cqb().m_bPlantArmed = true; log("[CQB] test plant armed"); }
    else if (N ~= "SearchArm_EX")     class'SmartTargetSearchTest'.static.Arm(CA);
    else if (N ~= "SearchTest_EX")    class'SmartTargetSearchTest'.static.Press(CA);
    else if (N ~= "SearchCoolAll_EX") class'SmartTargetSearchTest'.static.CoolAll(CA);
    else if (!class'SmartTargetBreachTest'.static.Run(CA, N) && !class'SmartTargetBreachGunTest'.static.Run(CA, N))
        class'SmartTargetDoorZoneTest'.static.Run(CA, N);
}

//-----------------------------------------------------------------------------
// Selection
//-----------------------------------------------------------------------------

// Select a whole team: 1 Green, 2 Red, 3 Gold. The team is put in follow mode (it regroups on its
// leader) and all its members join the group. The player's own team, a missing team or no number
// clears the selection, so commands apply to the player's team again. bAdd: the team joins the selection
// instead of replacing it (the TEAM page's Select Ticked Teams).
static function SelectTeam(SmartTargetCA CA, int n, optional bool bAdd)
{
    local R6RainbowTeam T;
    local R6RainbowAI AI;
    local int i;

    if (n <= 0)
    {
        CA.GroupClear("SelectTeam with no team");
        CA.ShowHud("Selection cleared");
        return;
    }
    T = R6RainbowTeam(R6AbstractGameInfo(CA.m_Player.Level.Game).GetRainbowTeam(n - 1));
    if (T == None || T.m_iMemberCount <= 0 || T.m_bLeaderIsAPlayer)
    {
        CA.GroupClear("SelectTeam" @ n @ "is not an AI team");
        CA.ShowHud("Selection cleared");
        return;
    }
    if (CA.m_Search != None)
        CA.m_Search.CancelTeam(T, "order");
    // The selected team's own breach order (and pending Close) ends first, as Search's does.
    CA.BreachCancel(T, "select");
    T.AITeamFollowPlanning();
    if (!bAdd)
        CA.m_Group.Length = 0;
    CA.m_bGroupSent = false;
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None || !T.m_Team[i].IsAlive())
            continue;
        AI = R6RainbowAI(T.m_Team[i].Controller);
        if (AI != None)
            CA.m_Group[CA.m_Group.Length] = AI;
    }
    log("[SmartTarget] group: selected team" @ n $ ":" $ CA.GroupText());
    CA.ShowHud("Team " $ n $ " selected (" $ CA.m_Group.Length $ ")");
}

// Every living AI operator in team order (team 1, 2, 3; the player excluded).
static function int AllOperators(SmartTargetCA CA, out array<R6RainbowAI> List)
{
    local R6RainbowTeam T;
    local R6RainbowAI AI;
    local int ti, i;

    List.Length = 0;
    for (ti = 0; ti < 3; ti++)
    {
        T = R6RainbowTeam(R6AbstractGameInfo(CA.m_Player.Level.Game).GetRainbowTeam(ti));
        if (T == None)
            continue;
        for (i = 0; i < T.m_iMemberCount; i++)
        {
            if (T.m_Team[i] == None || !T.m_Team[i].IsAlive() || T.m_Team[i] == CA.m_Player.Pawn)
                continue;
            AI = R6RainbowAI(T.m_Team[i].Controller);
            if (AI != None)
                List[List.Length] = AI;
        }
    }
    return List.Length;
}

// Select exactly one operator: the next or previous one after the current single selection.
static function SelectStep(SmartTargetCA CA, int Dir)
{
    local array<R6RainbowAI> L;
    local int n, i, at;

    n = AllOperators(CA, L);
    if (n == 0)
        return;
    at = -1;
    if (CA.m_Group.Length == 1)
        for (i = 0; i < n; i++)
            if (L[i] == CA.m_Group[0])
                at = i;
    if (at < 0)
    {
        if (Dir > 0)
            at = -1;
        else
            at = n;
    }
    at = at + Dir;
    if (at >= n)
        at = 0;
    if (at < 0)
        at = n - 1;
    CA.m_Group.Length = 0;
    CA.m_Group[0] = L[at];
    CA.m_bGroupSent = false;
    log("[SmartTarget] group: stepped to" @ CA.GroupText());
    CA.ShowHud("Selected 1");
}

//-----------------------------------------------------------------------------
// Orders
//-----------------------------------------------------------------------------

// Move: the selected operators each walk to the floor under the crosshair; none selected, the
// player's team does.
static function MoveOut(SmartTargetCA CA)
{
    local vector vFloor;

    if (CA.GroupActive())
    {
        CA.GroupMoveTo();
        return;
    }
    if (!CA.ResolvePoint(vFloor))
    {
        CA.ShowHud("No target");
        return;
    }
    CA.BreachCancel(CA.m_Player.m_TeamManager, "order");
    log("[SmartTarget] command: team move to" @ vFloor);
    CA.m_vOrderPoint = vFloor;
    CA.m_fOrderAt = CA.m_Player.Level.TimeSeconds;
    CA.m_Player.m_TeamManager.m_iTeamAction = 256;
    CA.NoteMove(vFloor);
    CA.m_Player.m_TeamManager.MoveTeamTo(vFloor);
    CA.ShowHud("Move");
    class'SmartTargetVoice'.static.Play(CA, "move");
}

// Cover: the selected operators (none selected: the player's team) look where the player looks.
static function Cover(SmartTargetCA CA)
{
    local vector vHit;
    local int i;
    local R6RainbowAI AI;
    local R6RainbowTeam T;

    vHit = CA.CoverPoint();
    if (CA.GroupActive())
    {
        for (i = 0; i < CA.m_Group.Length; i++)
            if (CA.m_Group[i] != None)
                CA.m_Group[i].SetNoiseFocus(vHit);
        log("[SmartTarget] group: cover" @ CA.m_Group.Length @ "toward" @ vHit);
        CA.ShowHud("Cover " $ CA.m_Group.Length);
        class'SmartTargetVoice'.static.Play(CA, "cover");
        return;
    }
    T = CA.m_Player.m_TeamManager;
    for (i = 1; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None)
            continue;
        AI = R6RainbowAI(T.m_Team[i].Controller);
        if (AI != None)
            AI.SetNoiseFocus(vHit);
    }
    log("[SmartTarget] team cover toward" @ vHit);
    CA.ShowHud("Cover");
    class'SmartTargetVoice'.static.Play(CA, "cover");
}

static function bool Following(R6RainbowAI AI)
{
    return AI != None && AI.IsInState('FollowLeader');
}

// Hold / Follow. Selected operators: any of them following means all of them hold where they
// stand; all holding means all of them follow their leader again. None selected: the player's team
// switches between hold and follow.
static function Hold(SmartTargetCA CA)
{
    local int i, n;
    local bool bAnyFollowing;
    local R6RainbowAI AI;
    local R6RainbowTeam T;

    if (!CA.GroupActive())
    {
        T = CA.m_Player.m_TeamManager;
        if (!T.m_bLeaderIsAPlayer)
            return;
        CA.BreachCancel(T, "order");
        if (!T.m_bTeamIsSeparatedFromLeader)
        {
            T.InstructPlayerTeamToHoldPosition(false);
            CA.ShowHud("Team holds");
        }
        else
        {
            T.InstructPlayerTeamToFollowLead(false);
            CA.ShowHud("Team follows");
        }
        log("[SmartTarget] team hold toggled, holding=" $ T.m_bTeamIsHoldingPosition);
        return;
    }
    CA.GroupCheckDrop("hold");
    n = CA.m_Group.Length;
    for (i = 0; i < n; i++)
    {
        if (CA.m_Search != None && CA.m_Group[i] != None)
            CA.m_Search.CancelTeam(CA.m_Group[i].m_TeamManager, "hold");
        if (Following(CA.m_Group[i]))
            bAnyFollowing = true;
    }
    for (i = 0; i < n; i++)
    {
        AI = CA.m_Group[i];
        if (AI == None || AI.Pawn == None)
            continue;
        if (bAnyFollowing)
        {
            CA.HoldMembers(AI.m_TeamManager, AI);
            AI.NextState = 'None';
            AI.GotoState('HoldPosition');
        }
        else
        {
            CA.EndTrapWait(AI.m_TeamManager, "follow");
            AI.GotoState('FollowLeader');
        }
    }
    if (!bAnyFollowing)
        CA.ReformTeams();
    if (bAnyFollowing)
    {
        log("[SmartTarget] group: hold toggled, now holding" @ n @ "selected");
        CA.ShowHud("Hold " $ n);
        class'SmartTargetVoice'.static.Play(CA, "hold");
    }
    else
    {
        log("[SmartTarget] group: hold toggled, now following" @ n @ "selected");
        CA.ShowHud("Follow " $ n);
        class'SmartTargetVoice'.static.Play(CA, "follow");
    }
}

// Switch the player's operative with the team held, so the others do not regroup on the new one.
static function SwitchMember(SmartTargetCA CA, bool bNext)
{
    if (bNext)
        CA.m_Player.NextMember();
    else
        CA.m_Player.PreviousMember();
    CA.HoldTeam(CA.m_Player.m_TeamManager);
    log("[SmartTarget] player now" @ CA.m_Player.Pawn @ "team" @ CA.m_Player.m_TeamManager);
}

// Switch to another team with both teams held.
static function SwitchTeam(SmartTargetCA CA, bool bNext)
{
    local R6RainbowTeam Old;

    Old = CA.m_Player.m_TeamManager;
    CA.m_Player.ChangeTeams(bNext);
    CA.HoldTeam(Old);
    CA.HoldTeam(CA.m_Player.m_TeamManager);
    log("[SmartTarget] player now" @ CA.m_Player.Pawn @ "team" @ CA.m_Player.m_TeamManager);
}

//-----------------------------------------------------------------------------
// Search
//-----------------------------------------------------------------------------

// Search: every AI-led team (or the selected operators' teams) sweeps the map for the terrorists
// left, and holds where it finishes. SearchHold_EX is an alias, kept so an old user.ini bind works.
static function Search(SmartTargetCA CA)
{
    local SmartTargetSearch S;

    CA.FastDropAll();
    S = class'SmartTargetSearch'.static.Get(CA);
    S.Order();
}

// Search carefully: the same sweep with the teams at the game's own cautious speed (walk and enter
// rooms crouched), their own speed back when it ends.
static function SearchCareful(SmartTargetCA CA)
{
    local SmartTargetSearch S;

    CA.FastDropAll();
    S = class'SmartTargetSearch'.static.Get(CA);
    S.Order(true);
}

// Stop every search (and every fall-in after one).
static function SearchStop(SmartTargetCA CA)
{
    local SmartTargetSearch S;

    if (CA.m_Search == None)
        return;
    S = CA.m_Search;
    S.CancelAll("cancelled");
    CA.ShowHud("Search stopped");
}

//-----------------------------------------------------------------------------
// Snipers
////-----------------------------------------------------------------------------

static function bool IsSniper(R6Rainbow R, bool bThermal)
{
    local R6Weapons W;

    if (R == None || !R.IsAlive() || R.m_WeaponsCarried[0] == None)
        return false;
    if (!R.m_WeaponsCarried[0].HasAmmo() || int(R.m_WeaponsCarried[0].m_eWeaponType) != 4)
        return false;
    if (!bThermal)
        return true;
    W = R6Weapons(R.m_WeaponsCarried[0]);
    return W != None && W.m_SelectedWeaponGadget != None && W.m_SelectedWeaponGadget.IsA('R6ThermalScopeGadget');
}

// The snipers a command reaches: those among the selected operators; none selected, all of them.
static function int Snipers(SmartTargetCA CA, bool bThermal, out array<R6RainbowAI> Out, optional int iMask)
{
    local int i;
    local R6Rainbow R;
    local R6RainbowAI AI;

    Out.Length = 0;
    if (iMask == 0 && CA.GroupActive())
    {
        for (i = 0; i < CA.m_Group.Length; i++)
            if (CA.m_Group[i] != None && IsSniper(R6Rainbow(CA.m_Group[i].Pawn), bThermal))
                Out[Out.Length] = CA.m_Group[i];
    }
    else
    {
        // iMask: the TEAM page's ticked slots (bit per slot); 0 every team.
        foreach CA.m_Player.AllActors(class'R6Rainbow', R)
        {
            if (R == CA.m_Player.Pawn || !IsSniper(R, bThermal))
                continue;
            AI = R6RainbowAI(R.Controller);
            if (AI == None)
                continue;
            if (iMask != 0 && (iMask & (1 << CA.TeamSlot(AI.m_TeamManager))) == 0)
                continue;
            Out[Out.Length] = AI;
        }
    }
    return Out.Length;
}

static function ClearSnipers(SmartTargetCA CA)
{
    while (CA.m_Snipers.Length > 0)
    {
        if (CA.m_Snipers[0] != None && CA.m_Snipers[0].Pawn != None && CA.m_Snipers[0].Pawn.IsAlive()
            && CA.m_Snipers[0].Enemy == CA.m_selTer)
        {
            CA.m_Snipers[0].m_TeamManager.m_bSniperHold = true;
            CA.m_Snipers[0].SetEnemy(None);
            CA.m_Snipers[0].GotoState('SnipeUntilGoCode', 'LocateEnemy');
        }
        CA.m_Snipers.Remove(0, 1);
    }
}

// Tag the terrorist under the crosshair for the snipers (a second tag of the same one clears it).
static function SnipersTag(SmartTargetCA CA, R6Terrorist Target)
{
    local array<R6RainbowAI> S;
    local int i, n;

    if (Target == None)
        Target = R6Terrorist(CA.ActorAhead());
    if (Target == None || !Target.IsAlive())
    {
        if (CA.m_selTer != None)
        {
            ClearSnipers(CA);
            CA.m_selTer = None;
        }
        return;
    }
    if (CA.m_selTer != None && Target == CA.m_selTer)
    {
        ClearSnipers(CA);
        CA.m_tempTer = None;
        CA.m_selTer = None;
        return;
    }
    CA.m_selTer = Target;
    CA.m_tempTer = Target;
    CA.m_fLastTagTime = CA.m_Player.Level.TimeSeconds;
    n = Snipers(CA, true, S);
    for (i = 0; i < n; i++)
    {
        S[i].m_TeamManager.m_bSniperHold = false;
        CA.m_Snipers[CA.m_Snipers.Length] = S[i];
        S[i].SetEnemy(Target);
        S[i].LastSeenPos = Target.GetBoneCoords('R6 Head').Origin;
        S[i].GotoState('SnipeUntilGoCode', 'EngageEnemy');
    }
    log("[SmartTarget] snipers tag" @ Target @ "reached" @ n);
    CA.ShowHud("Tag (" $ n $ " snipers)");
}

// Snipers set up a sniping point; if any is already sniping they stand down.
static function SnipersFree(SmartTargetCA CA)
{
    local array<R6RainbowAI> S;
    local int i, n;
    local bool bHolding;

    n = Snipers(CA, false, S);
    if (n == 0)
    {
        CA.ShowHud("No snipers");
        return;
    }
    for (i = 0; i < n; i++)
        if (S[i].IsInState('SnipeUntilGoCode'))
            bHolding = true;
    SnipersPost(CA, 0, !bHolding);
}

// Set Up (bSetUp) or Stand Down for the snipers of the teams in iMask (0: the selection, else every
// team, as SnipersFree_EX does): set up takes a sniping post looking where the sniper looks, stand down
// goes back to the team.
static function SnipersPost(SmartTargetCA CA, int iMask, bool bSetUp)
{
    local array<R6RainbowAI> S;
    local int i, n;
    local R6RainbowAI AI;

    n = Snipers(CA, false, S, iMask);
    if (n == 0)
    {
        CA.ShowHud("No snipers");
        return;
    }
    for (i = 0; i < n; i++)
    {
        AI = S[i];
        CA.EndTrapWait(AI.m_TeamManager, "order");
        if (bSetUp)
        {
            AI.SniperChangeToPrimaryWeapon();
            AI.m_TeamManager.m_bSniperHold = false;
            AI.m_TeamManager.m_rSnipingDir = AI.Pawn.GetViewRotation();
            AI.GotoState('SnipeUntilGoCode', 'TakePosition');
            continue;
        }
        AI.SniperChangeToSecondaryWeapon();
        AI.m_TeamManager.m_bSniperHold = true;
        if (AI.m_TeamManager.m_bLeaderIsAPlayer && !AI.m_TeamManager.m_bTeamIsSeparatedFromLeader)
            AI.GotoState('FollowLeader');
        else
        {
            AI.NextState = 'None';
            AI.GotoState('HoldPosition');
        }
    }
    if (!bSetUp)
    {
        log("[SmartTarget] snipers stood down" @ n);
        CA.ShowHud("Snipers stand down");
        class'SmartTargetVoice'.static.Play(CA, "sniperhold");
    }
    else
    {
        log("[SmartTarget] snipers set up" @ n);
        CA.ShowHud("Snipers set up");
        class'SmartTargetVoice'.static.Play(CA, "sniperfree");
    }
}

//-----------------------------------------------------------------------------
// HUD toggle and state dump
//-----------------------------------------------------------------------------

static function NoHud(SmartTargetCA CA)
{
    CA.m_bNoTags = !CA.m_bNoTags;
    CA.SaveConfig();
    if (CA.m_bNoTags)
    {
        log("[SmartTarget] selection tags off");
        CA.m_Player.ClientGameMsg("", "Selection HUD indicator disabled", "");
    }
    else
    {
        log("[SmartTarget] selection tags on");
        CA.m_Player.ClientGameMsg("", "Selection HUD indicator enabled", "");
    }
}

// The group, then every member of every team it touches with its state (one log line each), and
// the same on the console.
static function Debug(SmartTargetCA CA)
{
    local int i, j, k;
    local string S;
    local bool bDone, bSel;
    local R6RainbowAI AI;
    local R6RainbowTeam T;

    CA.m_Player.ClientMessage("selected:" @ CA.m_Group.Length);
    log("[SmartTarget] debug selected" @ CA.m_Group.Length @ "noTags" @ CA.m_bNoTags);
    for (i = 0; i < 16; i++)
        if (CA.m_iTagShown[i] != 0)
            log("[SmartTarget] debug tag" @ (i + 1) @ "box" @ CA.m_TagX[i] @ CA.m_TagY[i] @ CA.m_TagW[i] @ CA.m_TagH[i]);
    for (i = 0; i < CA.m_Group.Length; i++)
    {
        T = CA.m_Group[i].m_TeamManager;
        bDone = false;
        for (j = 0; j < i; j++)
            if (CA.m_Group[j].m_TeamManager == T)
                bDone = true;
        if (bDone || T == None)
            continue;
        for (j = 0; j < T.m_iMemberCount; j++)
        {
            if (T.m_Team[j] == None)
                continue;
            AI = R6RainbowAI(T.m_Team[j].Controller);
            if (AI == None)
                continue;
            bSel = false;
            for (k = 0; k < CA.m_Group.Length; k++)
                if (CA.m_Group[k] == AI)
                    bSel = true;
            S = T $ " " $ T.m_Team[j] $ " selected=" $ bSel $ " leader=" $ (T.m_Team[j] == T.m_TeamLeader)
                $ " teamHold=" $ T.m_bTeamIsHoldingPosition $ " state=" $ AI.GetStateName() $ " next=" $ AI.NextState;
            log("[SmartTarget] debug member" @ S);
            CA.m_Player.ClientMessage(S);
        }
    }
}

defaultproperties
{
}

// A test helper: with no tags out, tags every live terrorist in turn (the team's cap decides how
// many take); with tags out, takes them all off.
static function DebugTagAll(SmartTargetCA CA)
{
    local R6Terrorist T;
    local int i;

    CA.CleanTags();
    if (CA.m_Tags.Length > 0)
    {
        // Dead men's tags are gone after CleanTags, so each call here removes a living one.
        for (i = 0; i < 16 && CA.m_Tags.Length > 0; i++)
            CA.TagTarget(CA.m_Tags[0]);
        log("[SmartTarget] tags now" @ CA.m_Tags.Length);
        return;
    }
    log("[SmartTarget] tag cap" @ CA.TeamLiving(0) @ "members");
    foreach CA.m_Player.AllActors(class'R6Terrorist', T)
    {
        if (T.IsAlive())
            CA.TagTarget(T);
    }
}

// A test aid: the stock rose's Team Move To for what the crosshair is on, the very call the game's own rose makes
// (TeamActionRequestFromRoseDesVents with the query's first team action, no sub-action), so a headless run can
// compare it with the LB command at the same aim.
static function StockMove(SmartTargetCA CA)
{
    local R6CircumstantialActionQuery Q;

    Q = CA.m_Player.m_CurrentCircumstantialAction;
    if (Q == None || Q.iHasAction != 1 || Q.aQueryTarget != CA.m_Player)
    {
        log("[SmartTarget] stock move: no floor order under the crosshair");
        return;
    }
    CA.m_Player.m_RequestedCircumstantialAction = Q;
    CA.m_Player.SetRequestedCircumstantialAction();
    log("[SmartTarget] stock move to" @ CA.m_Player.m_vRequestedLocation);
    CA.m_Player.m_TeamManager.TeamActionRequestFromRoseDesVents(Q, Q.iTeamActionIDList[0], -1);
}
