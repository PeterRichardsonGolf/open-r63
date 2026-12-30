//=============================================================================
// SmartTargetCmdTest: test scaffolding for the command wheel's headless tests. CmdFaceDoor_EX puts
// the player in front of the nearest closed door (not a window), looking through it, so the next
// team-key press is on a door. CmdCheckCrack_EX toggles Stack & Check's crack even when a member
// carries a heartbeat sensor, so a test reaches the crack. Nothing in a normal game calls them.
//=============================================================================
class SmartTargetCmdTest extends Object abstract;

static function FaceDoor(SmartTargetCA CA)
{
    local R6IORotatingDoor D, Best;
    local Actor Near, Far;
    local float f, fBest;
    local vector vAt;
    local rotator R;

    if (CA == None || CA.m_Player == None || CA.m_Player.m_pawn == None)
        return;
    vAt = CA.m_Player.m_pawn.Location;
    fBest = 1000000.0;
    foreach CA.m_Player.DynamicActors(class'R6IORotatingDoor', D)
    {
        if (D.m_bTreatDoorAsWindow || !D.m_bIsDoorClosed || D.m_DoorActorA == None || D.m_DoorActorB == None)
            continue;
        f = VSize(D.Location - vAt);
        if (f < fBest)
        {
            fBest = f;
            Best = D;
        }
    }
    if (Best == None)
    {
        log("[Cmd] test face door: none");
        return;
    }
    Near = Best.m_DoorActorA;
    Far = Best.m_DoorActorB;
    if (VSize(Best.m_DoorActorB.Location - vAt) < VSize(Best.m_DoorActorA.Location - vAt))
    {
        Near = Best.m_DoorActorB;
        Far = Best.m_DoorActorA;
    }
    CA.m_Player.m_pawn.SetLocation(Near.Location);
    R = rotator(Far.Location - Near.Location);
    R.Pitch = 0;
    CA.m_Player.SetRotation(R);
    CA.m_Player.ClientSetRotation(R);
    log("[Cmd] test face door=" $ Best.Name @ "locked=" $ Best.m_bIsDoorLocked @ "from" @ Near.Name);
}

static function ForceCrack(SmartTargetCA CA)
{
    if (CA == None)
        return;
    CA.m_bCheckForceCrack = !CA.m_bCheckForceCrack;
    log("[Cmd] test force crack=" $ CA.m_bCheckForceCrack);
}

// CmdOpenWheelDoor_EX: arms a swing of the wheel's door 0.6 s later, once the wheel is up. Keys do not reach the mod's commands while the wheel is up, so the key is pressed before the
// wheel opens.
static function ArmOpenWheelDoor(SmartTargetCA CA)
{
    if (CA == None || CA.m_Player == None)
        return;
    CA.m_fTestOpenWheelDoorAt = CA.m_Player.Level.TimeSeconds + 0.6;
    log("[Cmd] test open wheel door armed");
}

// CmdFireState_EX: logs the fire button's input state (bFire, set and cleared by the profile's
// "Button bFire" binding), so a test sees whether a release reached the game.
static function FireState(SmartTargetCA CA)
{
    if (CA == None || CA.m_Player == None)
        return;
    log("[Cmd] test fire=" $ CA.m_Player.bFire);
}

// Swings the open wheel's door open.
static function OpenWheelDoor(SmartTargetCA CA)
{
    local SmartTargetCmdWheel W;

    W = CA.CmdWheel();
    if (W == None || W.m_Door == None)
    {
        log("[Cmd] test open wheel door: none");
        return;
    }
    W.m_Door.openDoor(CA.m_Player.m_pawn);
    log("[Cmd] test open wheel door=" $ W.m_Door.Name);
}

// CmdTeamOrder_EX: fires the next item of SmartTargetCA.TeamOrderPlan ("code:mask[:z]") through
// SmartTargetTeamOrders.Fire, as a TEAM page line with those ticks.
static function TeamOrder(SmartTargetCA CA)
{
    local string sPlan, sItem, sRest;
    local int i, k, iCode, iMask;
    local bool bZulu;

    if (CA == None)
        return;
    sPlan = CA.TeamOrderPlan;
    for (k = 0; k <= CA.m_iTeamPlanAt; k++)
    {
        if (sPlan == "")
        {
            log("[TeamTest] order: plan done");
            return;
        }
        i = InStr(sPlan, ",");
        if (i < 0)
        {
            sItem = sPlan;
            sPlan = "";
        }
        else
        {
            sItem = Left(sPlan, i);
            sPlan = Mid(sPlan, i + 1);
        }
    }
    CA.m_iTeamPlanAt++;
    i = InStr(sItem, ":");
    iCode = int(Left(sItem, i));
    sRest = Mid(sItem, i + 1);
    i = InStr(sRest, ":");
    if (i >= 0)
    {
        iMask = int(Left(sRest, i));
        bZulu = Mid(sRest, i + 1) ~= "z";
    }
    else
        iMask = int(sRest);
    if (CA.m_TeamX == None)
        CA.m_TeamX = new(None) class'SmartTargetCmdCtx';
    CA.m_TeamX.iTicks = iMask;
    class'SmartTargetTeamOrders'.static.FillTeams(CA, CA.m_TeamX);
    log("[TeamTest] order item=" $ sItem);
    class'SmartTargetTeamOrders'.static.Fire(CA, CA.m_TeamX, iCode, bZulu, false,
        class'SmartTargetTeamRows'.static.LabelOf(CA.m_TeamX, iCode, false));
}

static function SmartTargetInstaller Installer(SmartTargetCA CA)
{
    local int i;

    if (CA == None || CA.ViewportOwner == None)
        return None;
    for (i = 0; i < CA.ViewportOwner.LocalInteractions.Length; i++)
        if (SmartTargetInstaller(CA.ViewportOwner.LocalInteractions[i]) != None)
            return SmartTargetInstaller(CA.ViewportOwner.LocalInteractions[i]);
    return None;
}

// CmdTeamProbe_EX: one line with each team's state (game_smart_team_orders.rs reads it).
static function TeamProbe(SmartTargetCA CA)
{
    local int ti, iMask;
    local R6RainbowTeam T;
    local SmartTargetCmdCtx X;
    local SmartTargetInstaller I;
    local string s, sPawn, sPath;
    local int iPlanZulu, iPlanNode, iPlanPath, iZuluWait;

    if (CA == None || CA.m_Player == None)
        return;
    X = new(None) class'SmartTargetCmdCtx';
    class'SmartTargetTeamOrders'.static.FillTeams(CA, X);
    I = Installer(CA);
    if (I != None)
        iMask = I.m_iRoseOpen;
    sPawn = "None";
    if (CA.m_Player.Pawn != None)
        sPawn = string(CA.m_Player.Pawn.Name);
    CA.m_iTeamProbeN++;
    s = "[TeamTest] probe n=" $ CA.m_iTeamProbeN @ "player=" $ X.iPlayerSlot @ "pawn=" $ sPawn
        @ "map=" $ int(CA.m_Player.Level.m_bInGamePlanningActive) @ "mask=" $ iMask @ "queue=" $ CA.ZuluQueueCount()
        @ "trapdoor=" $ int(CA.m_TestTrapDoor != None && CA.DoorHasTrap(CA.m_TestTrapDoor));
    for (ti = 0; ti < 3; ti++)
    {
        T = class'SmartTargetTeamOrders'.static.TeamAt(CA, ti);
        iPlanZulu = -1;
        iPlanNode = -1;
        iPlanPath = -1;
        iZuluWait = 0;
        if (T != None)
        {
            iZuluWait = int(T.m_bCAWaitingForZuluGoCode);
            if (T.m_TeamPlanning != None)
            {
                iPlanZulu = int(T.m_TeamPlanning.m_eGoCodeState[3]);
                iPlanNode = T.m_TeamPlanning.m_iCurrentNode;
                iPlanPath = T.m_TeamPlanning.m_iCurrentPathIndex;
            }
        }
        s = s @ ti $ "=" $ X.TeamLive[ti] $ "," $ X.TeamPlayer[ti] $ "," $ X.TeamRoe[ti] $ "," $ X.TeamSpeed[ti]
            $ "," $ X.TeamSnipHold[ti] $ "," $ iZuluWait $ "," $ X.TeamHold[ti] $ "," $ X.TeamSearch[ti]
            $ "," $ iPlanZulu $ "," $ iPlanNode;
        if (ti > 0)
            sPath = sPath $ ",";
        sPath = sPath $ iPlanPath;
    }
    // Each team's plan path index (SkipDestination steps it before the node), apart from the ten slot fields.
    s = s @ "plan_path=" $ sPath;
    // Each team leader's controller state (Patrol: following its plan; HoldPosition: holding).
    s = s @ "leads=";
    for (ti = 0; ti < 3; ti++)
    {
        T = class'SmartTargetTeamOrders'.static.TeamAt(CA, ti);
        if (ti > 0)
            s = s $ ",";
        if (T != None && T.m_TeamLeader != None && T.m_TeamLeader.Controller != None)
            s = s $ T.m_TeamLeader.Controller.GetStateName();
        else
            s = s $ "None";
    }
    // The full HUD (F1, ShowCompleteHud: the console sets it on the press and clears it on the release), the
    // player's pawn (x,y) and his strafe input: what a key held across a page leaves behind (fix pass 2, M3).
    s = s @ "fullhud=" $ int(CA.m_Player.m_bShowCompleteHUD);
    if (CA.m_Player.Pawn != None)
        s = s @ "ploc=" $ int(CA.m_Player.Pawn.Location.X) $ "," $ int(CA.m_Player.Pawn.Location.Y);
    s = s @ "strafe=" $ int(CA.m_Player.aStrafe);
    log(s);
}

// CmdBulletSpent_EX, CmdBulletLive_EX, CmdBulletPool_EX, CmdBulletGrenade_EX: a bullet of a living terrorist's own weapon, about 1.5 m from the
// player: one that was fired and has hit (0), one that is still flying, slowly (1), or one that was never fired (2). The game
// keeps them all; where the last one lay before is in the log. Or a gas grenade of his (3).
static function Bullet(SmartTargetCA CA, int iKind)
{
    local R6Terrorist T, Of;
    local R6BulletManager M;
    local R6Bullet B;
    local vector vAt, vDir;
    local rotator R;
    local float fWas, fHome;
    local int i;

    foreach CA.m_Player.DynamicActors(class'R6Terrorist', T)
        if (T.IsAlive() && R6BulletManager(T.m_pBulletManager) != None)
            Of = T;
    if (Of == None || CA.m_Player.m_pawn == None)
    {
        log("[BulletTest] ok=False no terrorist with bullets");
        return;
    }
    M = R6BulletManager(Of.m_pBulletManager);
    // The way from the player that is free.
    for (i = 0; i < 8; i++)
    {
        R.Yaw = i * 8192;
        vDir = vector(R);
        vAt = CA.m_Player.m_pawn.Location + vDir * 150.0 + vect(0,0,40);
        if (CA.m_Player.FastTrace(vAt + vDir * 60.0, CA.m_Player.m_pawn.Location))
            break;
    }
    if (iKind == 2)
    {
        for (i = 19; i > 0 && (M.m_BulletArray[i].m_bBulletDeactivated || int(M.m_BulletArray[i].Physics) != 0); i--);
        B = M.m_BulletArray[i];
        fWas = VSize(B.Location - CA.m_Player.m_pawn.Location);
        fHome = VSize(B.Location - R6TerroristAI(Of.Controller).m_vSpawningPosition);
        B.SetLocation(vAt, true);
    }
    else if (iKind == 3)
    {
        B = CA.m_Player.Spawn(class'R6TearGasGrenade', Of,, vAt);
        if (B == None)
        {
            log("[BulletTest] ok=False no grenade");
            return;
        }
        B.Instigator = Of;
    }
    else
    {
        B = M.m_BulletArray[M.m_iCurrentBullet];
        M.SpawnBullet(vAt, R, 20.0, true);
        if (iKind == 0)
            B.DeactivateBullet();
    }
    log("[BulletTest] ok=True kind=" $ iKind @ "of=" $ Of.Name @ "dist=" $ int(VSize(B.Location - CA.m_Player.m_pawn.Location))
        @ "physics=" $ int(B.Physics) @ "deactivated=" $ B.m_bBulletDeactivated @ "his=" $ (B.Instigator == Of)
        @ "was=" $ int(fWas) @ "from_home=" $ int(fHome));
}

// CmdTeamKill_EX: every member of team slot ti dies.
static function TeamKill(SmartTargetCA CA, int ti)
{
    local R6RainbowTeam T;
    local R6Rainbow R;
    local int i, n;

    T = class'SmartTargetTeamOrders'.static.TeamAt(CA, ti);
    if (T == None)
        return;
    // Backwards: a member's death takes him out of the team's list.
    for (i = T.m_iMemberCount - 1; i >= 0; i--)
    {
        R = T.m_Team[i];
        if (R == None || !R.IsAlive() || R == CA.m_Player.Pawn)
            continue;
        R.ServerForceKillResult(4);
        R.R6TakeDamage(8000, 8000, R, R.Location, vect(0,0,0), 0);
        R.ServerForceKillResult(0);
        n++;
    }
    log("[TeamTest] kill slot=" $ ti @ "killed=" $ n);
}

// CmdTeamZuluArm_EX: every team waits on Zulu, as after a stock rose order given with a right click.
static function TeamZuluArm(SmartTargetCA CA)
{
    local int ti;
    local R6RainbowTeam T;

    for (ti = 0; ti < 3; ti++)
    {
        T = class'SmartTargetTeamOrders'.static.TeamAt(CA, ti);
        if (T == None || T.m_bCAWaitingForZuluGoCode)
            continue;
        T.m_bCAWaitingForZuluGoCode = true;
        T.m_eBackupGoCode = T.m_eGoCode;
        T.m_eGoCode = GOCODE_Zulu;
    }
    log("[TeamTest] zulu armed");
}

// CmdTeamPlanArm_EX: every team's plan waits on Zulu (the stock "waiting" go-code state).
static function TeamPlanArm(SmartTargetCA CA)
{
    local int ti;
    local R6RainbowTeam T;

    for (ti = 0; ti < 3; ti++)
    {
        T = class'SmartTargetTeamOrders'.static.TeamAt(CA, ti);
        if (T != None && T.m_TeamPlanning != None)
            T.m_TeamPlanning.m_eGoCodeState[3] = GOCODESTATE_Waiting;
    }
    log("[TeamTest] plan zulu armed");
}

// CmdTrapPlace_EX: a test trap (SmartTargetTestTrap) at the door ahead, just past it on the far side.
static function TrapPlace(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local Actor A;
    local vector n, P;

    D = CA.DoorAhead();
    if (D == None)
    {
        log("[TrapTest] place: no door ahead");
        return;
    }
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, CA.m_Player.m_pawn.Location);
    P = class'SmartTargetDoorKit'.static.SpotAt(D, n, 64.0, 48.0);
    P.Z = D.Location.Z;
    A = CA.m_Player.Spawn(class'SmartTargetTestTrap', , , P);
    CA.m_TestTrapDoor = D;
    log("[TrapTest] placed=" $ A @ "door=" $ D.Name);
}

// CmdDeviceRaised_EX, CmdDeviceFarUp_EX: a test device fUp over the player's own height, 200 units ahead, and the
// stock team order on it. At 110 the stock order's spot hangs in the air over a floor the team can reach (an intel
// laptop on a table); at 700 there is no floor to work it from.
static function DeviceOrder(SmartTargetCA CA, float fUp)
{
    local R6CircumstantialActionQuery Q;
    local SmartTargetTestTrap A;
    local rotator R;

    Q = CA.m_Player.m_CurrentCircumstantialAction;
    if (Q == None)
        return;
    R.Yaw = CA.m_Player.m_pawn.Rotation.Yaw;
    A = CA.m_Player.Spawn(class'SmartTargetTestTrap', , , CA.m_Player.m_pawn.Location + vector(R) * 200.0 + vect(0,0,1) * fUp, R);
    if (A == None)
    {
        log("[DeviceTest] no device");
        return;
    }
    A.SetCollision(false, false, false);
    log("[DeviceTest] order up=" $ int(fUp) @ "at" @ A.Location);
    Q.aQueryTarget = A;
    Q.iHasAction = 1;
    CA.m_Player.SetRequestedCircumstantialAction();
    CA.m_Player.m_TeamManager.TeamActionRequest(Q);
}

// CmdTrapRemove_EX: every test trap (SmartTargetTestTrap) is taken away, so a later scene at the same door
// sees it untrapped.
static function TrapRemove(SmartTargetCA CA)
{
    local SmartTargetTestTrap T;
    local int n;

    foreach CA.m_Player.DynamicActors(class'SmartTargetTestTrap', T)
    {
        T.Destroy();
        n++;
    }
    CA.m_TestTrapDoor = None;
    log("[TrapTest] removed=" $ n);
}

// CmdFaceDoorLeaf_EX: the player looks at the leaf of the nearest door (an open one too) within the door's
// circumstantial reach, and the query is refreshed at once so it names the door (press the cascade key in
// the same frame: the per-tick refresh does not keep an edge-on leaf under the aid's view). The yaw is swept
// all round, level and a little down; with no leaf in reach he first steps into the doorway (48 uu short of
// the leaf's closed centre, on his side).
static function FaceDoorLeaf(SmartTargetCA CA)
{
    local R6IORotatingDoor D, X;
    local vector vTo;
    local float f, fBest;

    if (CA == None || CA.m_Player == None || CA.m_Player.m_pawn == None)
        return;
    fBest = 1000000.0;
    foreach CA.m_Player.DynamicActors(class'R6IORotatingDoor', X)
    {
        f = VSize(X.Location - CA.m_Player.m_pawn.Location);
        if (f < fBest)
        {
            fBest = f;
            D = X;
        }
    }
    if (D == None)
    {
        log("[Cmd] test face leaf: no door");
        return;
    }
    if (LookAtLeaf(CA, D, "here"))
        return;
    vTo = CA.m_Player.m_pawn.Location - D.m_vVisibleCenter;
    vTo.Z = 0;
    vTo = D.m_vVisibleCenter + 48.0 * Normal(vTo);
    vTo.Z = CA.m_Player.m_pawn.Location.Z;
    if (!CA.m_Player.m_pawn.SetLocation(vTo))
        log("[Cmd] test face leaf: the doorway step was blocked");
    if (!LookAtLeaf(CA, D, "doorway"))
        log("[Cmd] test face leaf door=" $ D.Name @ "closed=" $ D.m_bIsDoorClosed $ ": not in reach");
}

static function bool LookAtLeaf(SmartTargetCA CA, R6IORotatingDoor D, string sWhere)
{
    local vector vEye, vHit, vNorm;
    local rotator R, R0;
    local int i, j;

    vEye = CA.m_Player.m_pawn.Location + CA.m_Player.m_pawn.EyePosition();
    R0 = CA.m_Player.Rotation;
    for (i = 0; i <= 180; i++)
    {
        for (j = 0; j < 2; j++)
        {
            R = R0;
            R.Pitch = -910 * j;
            // 0, +2, -2, +4, -4 ... degrees
            if (i % 2 == 1)
                R.Yaw += 364 * ((i + 1) / 2);
            else
                R.Yaw -= 364 * (i / 2);
            if (CA.m_Player.m_pawn.Trace(vHit, vNorm, vEye + vector(R) * D.m_fCircumstantialActionRange, vEye, true) == D)
            {
                CA.m_Player.SetRotation(R);
                CA.m_Player.ClientSetRotation(R);
                CA.m_Player.UpdateCircumstantialAction();
                log("[Cmd] test face leaf door=" $ D.Name @ "closed=" $ D.m_bIsDoorClosed @ "from=" $ sWhere @ "dist=" $ int(VSize(vHit - vEye))
                    @ "query=" $ CA.m_Player.m_CurrentCircumstantialAction.aQueryTarget);
                return true;
            }
        }
    }
    return false;
}

// CmdComplyProbe_EX: installs the Dynamic Ops HUD stand-in (SmartTargetComplyProbe).
static function ComplyProbe(SmartTargetCA CA)
{
    local Interaction I;

    if (CA == None || CA.m_Player == None || CA.m_Player.Player == None)
        return;
    I = CA.m_Player.m_InteractionMaster.AddInteraction("SmartTarget.SmartTargetComplyProbe", CA.m_Player.Player);
    log("[ComplyTest] probe installed=" $ (I != None));
}

// CmdFaceMember_EX (0), CmdFaceAiMember_EX (1), CmdFaceTerrorist_EX (2): a member of the player's team, the
// leader of the first AI team, or the nearest live terrorist is put 160 uu in front of the player, who looks
// at his chest, so the cascade opens on him (press the cascade key in the same frame: an AI pawn walks off
// the crosshair within frames). With a closed door ahead the player turns his back on it first: the
// circumstantial query looks past a pawn to the door, and a door outranks him in CmdTarget.
static function BringAhead(SmartTargetCA CA, int iWhat)
{
    local Pawn P;
    local R6Terrorist X;
    local R6RainbowTeam T;
    local int ti;
    local float f, fBest;
    local vector vAt, vEye, vHit, vNorm;
    local rotator R;
    local int k;

    if (CA == None || CA.m_Player == None || CA.m_Player.m_pawn == None)
        return;
    if (iWhat == 0 && CA.m_Player.m_TeamManager != None && CA.m_Player.m_TeamManager.m_iMemberCount > 1)
        P = CA.m_Player.m_TeamManager.m_Team[1];
    else if (iWhat == 1)
    {
        for (ti = 0; ti < 3 && P == None; ti++)
        {
            T = class'SmartTargetTeamOrders'.static.TeamAt(CA, ti);
            if (T != None && !T.m_bLeaderIsAPlayer && T.m_TeamLeader != None && T.m_TeamLeader.IsAlive())
                P = T.m_TeamLeader;
        }
    }
    else if (iWhat == 2)
    {
        fBest = 1000000.0;
        foreach CA.m_Player.DynamicActors(class'R6Terrorist', X)
        {
            if (!X.IsAlive())
                continue;
            f = VSize(X.Location - CA.m_Player.m_pawn.Location);
            if (f < fBest)
            {
                fBest = f;
                P = X;
            }
        }
    }
    if (P == None)
    {
        log("[Cmd] test bring ahead" @ iWhat $ ": none");
        return;
    }
    R = CA.m_Player.Rotation;
    R.Pitch = 0;
    if (CA.DoorAhead() != None)
        R.Yaw += 32768;
    // 160 uu ahead with nothing between the eye and him (a stacked team member, say); else a quarter turn.
    vEye = CA.m_Player.m_pawn.Location + CA.m_Player.m_pawn.EyePosition();
    for (k = 0; k < 4; k++)
    {
        vAt = CA.m_Player.m_pawn.Location + 160.0 * vector(R);
        if (P.SetLocation(vAt) && CA.m_Player.m_pawn.Trace(vHit, vNorm, P.Location, vEye, true) == P)
            break;
        R.Yaw += 16384;
    }
    if (k == 4)
        log("[Cmd] test bring ahead" @ iWhat $ ": no clear spot");
    // The query still names what the player faced until the native refreshes it next tick: a cascade
    // opened in this frame would take it.
    if (CA.m_Player.m_CurrentCircumstantialAction != None)
        CA.m_Player.m_CurrentCircumstantialAction.iHasAction = 0;
    R = rotator(P.Location - vEye);
    CA.m_Player.SetRotation(R);
    CA.m_Player.ClientSetRotation(R);
    log("[Cmd] test bring ahead" @ iWhat $ ":" @ P.Name);
}

// CmdOpenDoorStock_EX: the door ahead (or the breach test's door) opened the stock way (openDoor), so it is
// an open door to the game (m_bIsDoorClosed false), as after a team's Open.
static function OpenDoorStock(SmartTargetCA CA)
{
    local R6IORotatingDoor D;

    D = CA.m_BreachTestDoor;
    if (D == None)
        D = CA.DoorAhead();
    if (D == None || CA.m_Player.m_pawn == None)
    {
        log("[Cmd] test open door: none");
        return;
    }
    D.openDoor(CA.m_Player.m_pawn);
    log("[Cmd] test open door=" $ D.Name);
}

defaultproperties
{
}
