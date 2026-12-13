//=============================================================================
// SmartTargetSearchTest: scaffolding for the Search order's headless mission tests, bound to a spare
// key as SearchTest_EX. Each press runs the next stage: kill all terrorists but the K farthest from
// the player (a forced kill through the game's own damage path), so the survivors stay where the map
// put them and the count the Search order reads is known. It does nothing in a normal game: no key is
// bound to the name.
//=============================================================================
class SmartTargetSearchTest extends Object abstract;

// Test aid (green team is holding on search and there is 3 terrorists left):
// every uncleared sector goes on its 60 s stall cool-down for every AI team, as after a stall on the
// last sector, so the next pick finds nothing it may take.
static function CoolAll(SmartTargetCA CA)
{
    local SmartTargetSearch Sr;
    local int s, ti, n;

    Sr = class'SmartTargetSearch'.static.Get(CA);
    if (!Sr.m_bBuilt)
    {
        log("[SearchTest] cool_all: sectors not built");
        return;
    }
    for (s = 0; s < Sr.m_SecW.Length; s++)
    {
        if (Sr.m_SecState[s] == 1)
            continue;
        n++;
        for (ti = 0; ti < 3; ti++)
            Sr.m_SecCool[s * 3 + ti] = Sr.Level.TimeSeconds + 60.0;
    }
    log("[SearchTest] cool_all sectors=" $ n);
}

static function Press(SmartTargetCA CA)
{
    local SmartTargetSearch S;

    S = class'SmartTargetSearch'.static.Get(CA);
    S.m_iTestStage++;
    switch (S.m_iTestStage)
    {
        case 1: Keep(CA, 3); break;
        case 2: Keep(CA, 2); break;
        case 3: Keep(CA, 1); break;
        default: log("[SearchTest] no more stages"); break;
    }
}

// SearchArm_EX: as if the map had been swept once and almost twice: every sector cleared except the
// one nearest each AI team's leader (the one it stands in), and the revisit pass already used, so the teams finish the sweep
// in a minute and the order ends "swept" with terrorists left. Needs the sectors built (one Search first).
static function Arm(SmartTargetCA CA)
{
    local SmartTargetSearch Sr;
    local int ti, sc, k, best, i;
    local float d, bestD;
    local array<int> Keepers;
    local R6RainbowTeam T;
    local bool bKeep;

    Sr = class'SmartTargetSearch'.static.Get(CA);
    if (!Sr.m_bBuilt)
    {
        log("[SearchTest] arm: sectors not built");
        return;
    }
    for (ti = 0; ti < 3; ti++)
    {
        T = Sr.TeamAt(ti);
        if (T == None || T.m_bLeaderIsAPlayer || T.m_TeamLeader == None)
            continue;
        for (k = 0; k < 1; k++)
        {
            best = -1;
            bestD = 99999999.0;
            for (sc = 0; sc < Sr.m_SecW.Length; sc++)
            {
                bKeep = false;
                for (i = 0; i < Keepers.Length; i++)
                    if (Keepers[i] == sc)
                        bKeep = true;
                d = VSize(Sr.m_SecNode[sc].Location - T.m_TeamLeader.Location);
                if (!bKeep && d < bestD)
                {
                    bestD = d;
                    best = sc;
                }
            }
            if (best >= 0)
                Keepers[Keepers.Length] = best;
        }
    }
    for (sc = 0; sc < Sr.m_SecW.Length; sc++)
    {
        bKeep = false;
        for (i = 0; i < Keepers.Length; i++)
            if (Keepers[i] == sc)
                bKeep = true;
        Sr.m_SecClaim[sc] = 0;
        if (bKeep)
            Sr.m_SecState[sc] = 0;
        else
            Sr.m_SecState[sc] = 1;
    }
    for (i = 0; i < Sr.m_Nodes.Length; i++)
        Sr.m_NodeSeen[i] = int(Sr.m_SecState[Sr.m_NodeSec[i]] == 1);
    Sr.m_iPass = 1;
    Sr.m_iPassKeep = 1;
    log("[SearchTest] armed: uncleared sectors" @ Keepers.Length @ "of" @ Sr.m_SecW.Length);
}

// SearchRestart_EX: the in-mission restart, the way the in-game menu's restart asks for it (the
// console resets the level on its next tick: actors reset, pawns and controllers destroyed and
// spawned again, then garbage collected; the player gets a new controller and a new SmartTargetCA).
static function Restart(SmartTargetCA CA)
{
    local R6Console C;

    C = R6Console(CA.ViewportOwner.Console);
    log("[SearchTest] restart");
    // The in-game menu's "restart action": the menu is open (the console in its UWindow state,
    // which runs the reset), and the mission restarts at the action, skipping planning.
    C.Master.m_StartGameInfo.m_SkipPlanningPhase = true;
    C.Master.m_StartGameInfo.m_ReloadPlanning = true;
    C.Master.m_StartGameInfo.m_ReloadActionPointOnly = true;
    C.LaunchUWindow();
    C.ResetR6Game();
}

// SearchLock_EX: every door in the level is locked and takes 12 s (times the pick's armour factor) to
// pick, so a searching team has to pick locks to get through and the pick is long enough to be cut
// short by a stall rule that does not know about it.
static function Lock(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local int n;

    foreach CA.m_Player.AllActors(class'R6IORotatingDoor', D)
    {
        if (D.m_bTreatDoorAsWindow)
            continue;
        D.m_bIsDoorLocked = true;
        D.m_fUnlockBaseTime = 12.0;
        D.SetDoorState(D.m_bIsDoorClosed);
        n++;
    }
    log("[SearchTest] locked" @ n @ "doors");
}

// SearchClimbFlag_EX: the leftover state a cut-short climb leaves (found in the field and in the
// Banking House runs, where Gold's leader sat in HoldPosition with the flag set): every AI team's
// "climbing a ladder" flag is set with nobody on a ladder.
static function ClimbFlag(SmartTargetCA CA)
{
    local int ti;
    local R6RainbowTeam T;

    for (ti = 0; ti < 3; ti++)
    {
        T = R6RainbowTeam(R6AbstractGameInfo(CA.m_Player.Level.Game).GetRainbowTeam(ti));
        if (T != None && !T.m_bLeaderIsAPlayer && T.m_iMemberCount > 0)
        {
            T.m_bTeamIsClimbingLadder = true;
            log("[SearchTest] climb flag set on team" @ (ti + 1));
        }
    }
}

// SearchLadder_EX: scaffolding for the ladder and teardown tests; each press arms the next mode.
//  1 cut and switch: the moment an AI team's member is in BeginClimbingLadder the team's sector counts as
//    cleared (m_TSec -1), so the order picks the team's next sector while the climb is under way (what
//    Progress did when the team reached the ladder's sector), and the player's control goes to that team
//    (our path); once.
//  2 watch: the first moment an AI team's member is on a ladder (a ladder state, PHYS_Ladder or a
//    root-motion climb animation); nothing is done; re-armed after each window.
//  3 cut: as 1 without the switch; re-armed after each window.
//  4 teardown probe: logs every team's order state every 0.5 s ("[SearchTest] tw").
//  5 strand: as 3, but the member beginning the climb is sent to FollowLeader (what a new order does to
//    him), which leaves him hanging on the ladder whatever the order does; re-armed after each window.
//  6 order on climb: the moment an AI team's member begins a climb the Search order is given (the reported
//    case: a team ordered to search while it climbs a long ladder single file), then the team is logged
//    for 150 s; once (watch afterwards).
//  7 order on climb and hang: as 6, then the probe hangs a climber mid-ladder in ApproachLadder aimed at the top
//    end (what a cut climb left in our Embassy session) and stops every search at once.
// Modes 1 to 3 then log every member of the team for 30 s ("[SearchTest] lw": state, physics, base,
// location, the pawn's own climbing flag, and the ladder approach's inputs: LadderFields). The tests fail on a member left floating (Walking with no
// base, or Falling) or in root motion or on a ladder with no ladder state for more than 2 s.
static function LadderArm(SmartTargetCA CA)
{
    local SmartTargetSearch S;

    S = class'SmartTargetSearch'.static.Get(CA);
    S.m_iLadderPress++;
    if (S.m_iLadderPress == 1)
        S.m_iLadderArm = 1;
    else if (S.m_iLadderPress == 2)
        S.m_iLadderArm = 2;
    else if (S.m_iLadderPress == 3)
        S.m_iLadderArm = 4;
    else if (S.m_iLadderPress == 4)
    {
        // The probe has a timer of its own: the order's idles once every search has ended.
        S.m_iLadderArm = 5;
        CA.m_Player.Spawn(class'SmartTargetProbe').Start(S);
    }
    else if (S.m_iLadderPress == 5)
        S.m_iLadderArm = 6;
    else if (S.m_iLadderPress == 6)
        S.m_iLadderArm = 7;
    else
        S.m_iLadderArm = 8;
    S.m_iLadderTest = S.m_iLadderArm;
    S.m_iLadderTestTeam = -1;
    log("[SearchTest] ladder test armed mode=" $ S.m_iLadderArm);
}

static function bool MemberOnLadder(SmartTargetSearch S, R6Rainbow P)
{
    local R6RainbowAI AI;

    if (P == None || !P.IsAlive())
        return false;
    AI = R6RainbowAI(P.Controller);
    return P.Physics == PHYS_Ladder || P.Physics == PHYS_RootMotion || (AI != None && S.OnLadderStates(AI));
}

static function TeamProbe(SmartTargetSearch S)
{
    local int ti;
    local R6RainbowTeam T;
    local string sLead;

    // The probe's own 0.5 s timer paces it (the member log's clock is not shared: the two run together).
    for (ti = 0; ti < 3; ti++)
    {
        T = S.TeamAt(ti);
        if (T == None || T.m_iMemberCount <= 0 || T.m_TeamLeader == None)
            continue;
        sLead = "none";
        if (T.m_TeamLeader.Controller != None)
            sLead = string(T.m_TeamLeader.Controller.GetStateName());
        log("[SearchTest] tw gt=" $ S.Level.TimeSeconds $ " team=" $ (ti + 1) $ " search=" $ S.m_TOn[ti] $ " action=" $ T.m_iTeamAction $ " leader=" $ sLead $ " player_led=" $ int(T.m_bLeaderIsAPlayer) $ " climbing=" $ int(T.m_bTeamIsClimbingLadder) $ " holding=" $ int(T.m_bTeamIsHoldingPosition));
    }
}

// The ladder approach's inputs on a member log line: the pawn's potential action (1.60's approach climbs only when
// it is the ladder's volume), his physics volume, the ladder node he aims at, his destination, speed and acceleration.
static function string LadderFields(R6Rainbow P)
{
    local R6AIController AI;
    local string s;

    AI = R6AIController(P.Controller);
    s = " pa=" $ P.m_potentialActionActor $ " pv=" $ P.PhysicsVolume $ " vel=" $ int(VSize(P.Velocity)) $ " acc=" $ int(VSize(P.Acceleration));
    if (AI != None)
        s = s $ " tl=" $ AI.m_TargetLadder $ " dest=" $ int(AI.Destination.X) $ "," $ int(AI.Destination.Y) $ "," $ int(AI.Destination.Z);
    return s;
}

static function LadderTick(SmartTargetSearch S)
{
    local int ti, i, k;
    local R6RainbowTeam T;
    local R6Rainbow P;
    local string sState, sBase;
    local SmartTargetCA CA;
    local int iGap;
    local Actor aHit;
    local vector vHit, vNorm;

    CA = S.m_CA;
    if (CA == None || CA.m_Player == None)
        return;
    if (S.m_iLadderTest == 5)
        return;
    if (S.m_iLadderTest == 1 || S.m_iLadderTest == 2 || S.m_iLadderTest == 4 || S.m_iLadderTest == 6 || S.m_iLadderTest == 7 || S.m_iLadderTest == 8)
    {
        for (ti = 0; ti < 3; ti++)
        {
            T = S.TeamAt(ti);
            if (T == None || T.m_bLeaderIsAPlayer)
                continue;
            for (i = 0; i < T.m_iMemberCount; i++)
            {
                if (!MemberOnLadder(S, T.m_Team[i]))
                    continue;
                if ((S.m_iLadderTest == 4 || S.m_iLadderTest == 1 || S.m_iLadderTest == 6 || S.m_iLadderTest == 7 || S.m_iLadderTest == 8) && !T.m_Team[i].Controller.IsInState('BeginClimbingLadder'))
                    continue;
                log("[SearchTest] ladder seen gt=" $ S.Level.TimeSeconds $ " team=" $ (ti + 1) $ " pawn=" $ T.m_Team[i].Name $ " state=" $ T.m_Team[i].Controller.GetStateName() $ " phys=" $ int(T.m_Team[i].Physics));
                S.m_iLadderTestTeam = ti;
                if (S.m_iLadderTest == 1)
                    S.m_fLadderSwitchAt = S.Level.TimeSeconds + 3.0;
                if (S.m_iLadderTest == 4 || S.m_iLadderTest == 1)
                {
                    log("[SearchTest] ladder cut gt=" $ S.Level.TimeSeconds $ " team=" $ (ti + 1) $ " sector " $ S.m_TSec[ti] $ " cleared while " $ T.m_Team[i].Name $ " begins its climb");
                    S.m_TSec[ti] = -1;
                }
                if (S.m_iLadderTest == 6)
                {
                    log("[SearchTest] ladder strand gt=" $ S.Level.TimeSeconds $ " team=" $ (ti + 1) $ " " $ T.m_Team[i].Name $ " is sent to FollowLeader as it begins its climb");
                    T.m_Team[i].Controller.GotoState('FollowLeader');
                }
                if (S.m_iLadderTest == 7 || S.m_iLadderTest == 8)
                {
                    log("[SearchTest] ladder order gt=" $ S.Level.TimeSeconds $ " team=" $ (ti + 1) $ " ordered to search as " $ T.m_Team[i].Name $ " begins its climb");
                    S.Order();
                    S.m_iLadderArm = 2;
                    S.m_iLadderTest = 3;
                    S.m_fLadderTestEnd = S.Level.TimeSeconds + 150.0;
                    S.m_fLadderTestNext = 0.0;
                    return;
                }
                S.m_iLadderTest = 3;
                S.m_fLadderTestEnd = S.Level.TimeSeconds + 30.0;
                S.m_fLadderTestNext = 0.0;
                return;
            }
        }
        return;
    }
    if (S.Level.TimeSeconds > S.m_fLadderTestEnd)
    {
        log("[SearchTest] ladder test over");
        S.m_iLadderTest = S.m_iLadderArm;
        if (S.m_iLadderTest == 1)
            S.m_iLadderTest = 0;
        return;
    }
    if (S.m_fLadderSwitchAt != 0.0 && S.Level.TimeSeconds >= S.m_fLadderSwitchAt)
    {
        // Three seconds after the cut: the player takes over the team (ChangeTeams cycles to the next
        // team: at most three presses reach it).
        S.m_fLadderSwitchAt = 0.0;
        T = S.TeamAt(S.m_iLadderTestTeam);
        for (k = 0; k < 3 && CA.m_Player.m_TeamManager != T; k++)
            CA.m_Player.ChangeTeams(true);
        log("[SearchTest] ladder switch gt=" $ S.Level.TimeSeconds $ " player now " $ CA.m_Player.Pawn.Name $ " team=" $ CA.m_Player.m_TeamManager);
    }
    if (S.Level.TimeSeconds < S.m_fLadderTestNext)
        return;
    S.m_fLadderTestNext = S.Level.TimeSeconds + 0.5;
    T = S.TeamAt(S.m_iLadderTestTeam);
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        P = T.m_Team[i];
        if (P == None || !P.IsAlive())
            continue;
        sState = "none";
        if (P.Controller != None)
            sState = string(P.Controller.GetStateName());
        sBase = string(P.Base);
        // The gap between the pawn's feet and the floor below him (-1: none within 400 uu).
        iGap = -1;
        aHit = P.Trace(vHit, vNorm, P.Location - vect(0,0,400), P.Location, true);
        if (aHit != None)
            iGap = int(P.Location.Z - vHit.Z - P.CollisionHeight);
        log("[SearchTest] lw gt=" $ S.Level.TimeSeconds $ " team=" $ (S.m_iLadderTestTeam + 1) $ " pawn=" $ P.Name $ " player=" $ int(P.Controller == CA.m_Player) $ " state=" $ sState $ " phys=" $ int(P.Physics) $ " base=" $ sBase $ " gap=" $ iGap $ " floor=" $ aHit $ " climbing=" $ int(P.m_bIsClimbingLadder) $ " loc=" $ int(P.Location.X) $ "," $ int(P.Location.Y) $ "," $ int(P.Location.Z) $ LadderFields(P));
    }
}

static function Keep(SmartTargetCA CA, int K)
{
    local R6GameInfo G;
    local array<R6Terrorist> L;
    local int i, j, nKept;
    local R6Terrorist T;
    local vector vP;

    G = R6GameInfo(CA.m_Player.Level.Game);
    vP = CA.m_Player.Pawn.Location;
    for (i = 0; i < G.m_listAllTerrorists.Length; i++)
        if (G.m_listAllTerrorists[i] != None && G.m_listAllTerrorists[i].IsAlive())
            L[L.Length] = G.m_listAllTerrorists[i];
    // insertion sort, farthest first
    for (i = 1; i < L.Length; i++)
    {
        T = L[i];
        j = i - 1;
        while (j >= 0 && VSize(L[j].Location - vP) < VSize(T.Location - vP))
        {
            L[j + 1] = L[j];
            j--;
        }
        L[j + 1] = T;
    }
    for (i = 0; i < L.Length; i++)
    {
        if (i < K)
        {
            nKept++;
            log("[SearchTest] keep" @ L[i].Name @ "at" @ L[i].Location @ "dist" @ int(VSize(L[i].Location - vP)));
            continue;
        }
        L[i].ServerForceKillResult(4);
        L[i].R6TakeDamage(1, 1, CA.m_Player.Pawn, L[i].Location, vect(0,0,0), 0);
    }
    log("[SearchTest] stage kept" @ nKept @ "of" @ L.Length @ "list now" @ G.m_listAllTerrorists.Length);
}

defaultproperties
{
}
