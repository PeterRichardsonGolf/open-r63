//=============================================================================
// SmartTargetSearch: the Search order for AI-led teams.
//
// "Search" sends AI-led teams to sweep the map for the remaining terrorists with no authored
// waypoints. The manager (one actor, made on the first order) does four things:
//   1. Sectors: the level's navigation points are grouped, once, into "rooms" (a sector is the
//      points one seed can see within a radius, on one floor).
//   2. Cleared set: every living Rainbow (the player's team too) marks navigation points seen as it
//      walks and looks; a sector with most of its points seen is cleared. A terrorist seen in a
//      sector makes it hot (uncleared, picked first).
//   3. Planner: a searching team's leader is sent to the nearest sector nobody has claimed or
//      cleared; the others follow their leader. A stalled team re-picks.
//   4. Rules: the count of terrorists left is known to the teams; with exactly one left they know
//      where he is (the game's own last-terrorist hunt does the same to the Rainbow side). A
//      searching team is forced to Assault and gets its own rules of engagement back at the end.
//
// Every event is one "[Search] search_<kind> key=value ..." log line: the launcher turns them into
// events.jsonl records and live.json's "search" field (docs/devenv.md).
//=============================================================================
class SmartTargetSearch extends Actor config(User);

// --- ini ([SmartTarget.SmartTargetSearch]) ---
var config int   OmniscientLast;     // 1: with one terrorist left the teams are told where he is
var config int   HintMode;           // 1: after HintAfter seconds bias toward a sector holding a terrorist
var config float HintAfter;
var config float SectorRadius;       // a seed absorbs points within this (uu)
var config float FloorHeight;        // points further apart than this in Z are another floor
var config float ClearedFraction;    // a sector is cleared at this share of its points seen

var SmartTargetCA m_CA;
var R6PlayerController m_PC;

// navigation points and sectors
var array<NavigationPoint> m_Nodes;
var array<int>    m_NodeSec;
var array<int>    m_NodeSeen;
var array<NavigationPoint> m_SecNode;
var array<vector> m_SecPos;
var array<int>    m_SecW;
var array<int>    m_SecSeen;
var array<int>    m_SecState;       // 0 not cleared, 1 cleared, 2 hot
var array<float>  m_SecStamp;       // when it was last cleared or seen
var array<int>    m_SecClaim;       // team number (1 + index) holding the claim, 0 none
var array<float>  m_SecClaimUntil;
var array<float>  m_SecCool;        // sector * 3 + team index: not before this time
var bool  m_bBuilt;
var int   m_iBuild, m_iBSeed, m_iBMerge, m_iBStartMs, m_iBDrop, m_iBMerged;
var bool  m_bOrderPending;          // the order waits for the sector build
var int   m_PendTeam[3];
var int   m_iNodeCur;               // where the seen scan went on
var int   m_iPawnCur;
var int   m_iPass;                  // 0 first sweep, 1 the revisit pass

// teams (index 0..2 = Green, Red, Gold)
var int   m_TOn[3];
var int   m_TSaved[3];              // the team's rules of engagement before the order
var int   m_TSpeed[3];              // the team's movement speed before the order
var int   m_TCareful[3];            // 1: Search carefully (the game's cautious speed)
var int   m_PendCareful[3];         // the pending order is the careful one
var int   m_TSec[3];                // target sector, -1 none
var float m_TPickAt[3];
var float m_TProgAt[3];
var float m_TLastD[3];
var float m_TStartAt[3];
var int   m_TCleared[3];
var int   m_TReissue[3];
var int   m_TStalls[3];
var vector m_TDest[3];
var vector m_TLastPos[3];
var int   m_TOmni[3];
var int   m_TOmniSec[3];
var float m_TOmniAt[3];

var int   m_iSampleN, m_iSampleMs, m_iSampleMax;   // the cleared-set scan's cost, wall ms
var int   m_iPassKeep;              // SearchArm_EX: the next order keeps the revisit pass as used
var int   m_iTestStage;             // SmartTargetSearchTest
var int   m_iLadderTest;            // SearchLadder_EX: 0 off, 1 armed (switch), 2 armed (watch), 4 armed (cut), 5 team probe, 3 logging
var float m_fLadderSwitchAt;        // when the ladder test hands the player the team
var int   m_iLadderPress;           // SearchLadder_EX presses so far (each arms the next mode)
var int   m_iLadderArm;             // the armed mode the test returns to after a log window (watch and cut go on)
var float m_fLadderTestEnd;         // when the ladder test's member log stops
var float m_fLadderTestNext;        // the next member log line
var int   m_iLadderTestTeam;        // the team the test watches (0 based, -1 all)
var float m_fActionBudget;          // a door action may run this long before the stall rule cuts it (s)
var float m_TActAt[3];              // when the team's current door action began, 0 none
var string m_sTActState[3];
var float m_TBlockAt[3];            // since when a pick waits for a member's door or ladder action
var string m_sTPickRead[3];         // what the last pick check read (action and team climbing flag), for its log line
var float m_TClimbAt[3];            // since when the team's climbing flag has had nobody on a ladder
var float m_TRootAt[12];            // since when a member (team * 4 + slot) has been in root motion with no climb or door state
var float m_TClimbZ[12];            // a climbing member's height at the last look (team * 4 + slot)
var float m_TClimbMoveAt[3];        // when a member of the team last moved on a ladder
var float m_TActClockAt[3];         // the action budget's clock: the action's start or the last climb movement
var float m_THangAt[12];            // since when a member in a ladder state has hung off the ladder's ends
var float m_TClimbSince[3];         // when the team's current climb began (someone on a ladder, gaps under 10 s)
var float m_TClimbOffAt[3];         // since when nobody of the team has been on a ladder (0: someone is)
var float m_TOffAt[3];              // when the team's search last ended (its cut climbs are still the order's)
var float m_fNextStrand;            // the next strand scan
var int   m_iStrandFixes;
var float m_TNextPick[3];           // no pick before this (every nearest sector had no route)
var int   m_iStalls;
var float m_fSearchStart;
var float m_fNextSecond;
var float m_fLastHud;
var int   m_iLastLeft;
var int   m_iTraceBudget;

//-----------------------------------------------------------------------------
// Entry
//-----------------------------------------------------------------------------

// The manager for this CA's level. It is rebound to the asking CA and its player on every call: the
// in-mission restart gives the player a new controller and a new CA while the manager stays.
static function SmartTargetSearch Get(SmartTargetCA CA)
{
    local SmartTargetSearch S, Found;

    S = CA.m_Search;
    if (S != None && S.bDeleteMe)
        S = None;
    if (S == None)
    {
        foreach CA.m_Player.AllActors(class'SmartTargetSearch', Found)
            if (S == None && !Found.bDeleteMe)
                S = Found;
    }
    if (S == None)
        S = CA.m_Player.Spawn(class'SmartTargetSearch');
    CA.m_Search = S;
    S.m_CA = CA;
    S.m_PC = CA.m_Player;
    return S;
}

// The in-mission restart (the menu's "restart action") resets the level in place: actors get this
// call, then pawns and controllers are destroyed, the player gets a new controller and a new CA, and
// garbage collection frees the old ones. The search ends here, while what it holds is still valid,
// and keeps nothing past it: the next order rebinds through Get. The sectors stay (navigation points
// do not change); what was cleared and claimed does not, since the terrorists are back.
function FirstPassReset()
{
    local int ti, i, n;

    for (ti = 0; ti < 3; ti++)
    {
        if (m_TOn[ti] != 0)
            n++;
        m_TOn[ti] = 0;
        m_PendTeam[ti] = 0;
        m_TSec[ti] = -1;
        m_TActAt[ti] = 0.0;
        m_TBlockAt[ti] = 0.0;
        m_TClimbAt[ti] = 0.0;
        m_TClimbMoveAt[ti] = 0.0;
        m_TActClockAt[ti] = 0.0;
        m_TClimbSince[ti] = 0.0;
        m_TClimbOffAt[ti] = 0.0;
        m_TOffAt[ti] = 0.0;
        m_TNextPick[ti] = 0.0;
        m_TOmni[ti] = 0;
        m_TCareful[ti] = 0;
        m_PendCareful[ti] = 0;
    }
    for (i = 0; i < m_SecW.Length; i++)
    {
        m_SecState[i] = 0;
        m_SecSeen[i] = 0;
        m_SecStamp[i] = 0.0;
        m_SecClaim[i] = 0;
        m_SecClaimUntil[i] = 0.0;
    }
    for (i = 0; i < m_SecCool.Length; i++)
        m_SecCool[i] = 0.0;
    for (i = 0; i < m_NodeSeen.Length; i++)
        m_NodeSeen[i] = 0;
    // The strand watch's per-member timers name pawns the reset destroys.
    for (i = 0; i < 12; i++)
    {
        m_TRootAt[i] = 0.0;
        m_THangAt[i] = 0.0;
        m_TClimbZ[i] = -99999.0;
    }
    m_bOrderPending = false;
    m_iPass = 0;
    m_iStalls = 0;
    m_iLastLeft = -1;
    SetTimer(0.0, false);
    if (m_CA != None && m_CA.m_Search == self)
        m_CA.m_Search = None;
    m_CA = None;
    m_PC = None;
    log("[Search] search_reset gt=" $ Level.TimeSeconds $ " teams_ended=" $ n);
    super.FirstPassReset();
}

// The state of one team's order for the F10 line and the tests.
function int TeamsOn()
{
    local int i, n;

    for (i = 0; i < 3; i++)
        if (m_TOn[i] != 0)
            n++;
    return n;
}

function R6RainbowTeam TeamAt(int i)
{
    return R6RainbowTeam(R6AbstractGameInfo(Level.Game).GetRainbowTeam(i));
}

function int TeamIndex(R6RainbowTeam T)
{
    local int i;

    // A team that is gone is no team (TeamAt of an empty slot is None too).
    if (T == None)
        return -1;
    for (i = 0; i < 3; i++)
        if (TeamAt(i) == T)
            return i;
    return -1;
}

function R6GameInfo GI()
{
    return R6GameInfo(Level.Game);
}

// Terrorists the game still counts (it drops one from its list when he dies or is arrested).
function int TerrosLeft()
{
    local int i, n;

    for (i = 0; i < GI().m_listAllTerrorists.Length; i++)
        if (GI().m_listAllTerrorists[i] != None && GI().m_listAllTerrorists[i].IsAlive())
            n++;
    return n;
}

function R6Terrorist LastOne()
{
    local int i;

    for (i = 0; i < GI().m_listAllTerrorists.Length; i++)
        if (GI().m_listAllTerrorists[i] != None && GI().m_listAllTerrorists[i].IsAlive())
            return GI().m_listAllTerrorists[i];
    return None;
}

function bool TeamUsable(R6RainbowTeam T)
{
    local int i, n;

    if (T == None || T.m_bLeaderIsAPlayer || T.m_TeamLeader == None)
        return false;
    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] != None && T.m_Team[i].IsAlive())
            n++;
    return n > 0 && T.m_TeamLeader.Controller != None;
}

function bool Escorting(R6RainbowTeam T)
{
    local int i, j;

    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] != None)
            for (j = 0; j < 4; j++)
                if (T.m_Team[i].m_aEscortedHostage[j] != None)
                    return true;
    return false;
}

function Say(string S)
{
    if (m_CA != None)
        m_CA.ShowHud(S);
    if (m_PC != None)
        m_PC.ClientMessage(S);
}

// Starts a search for the team: ti is 0..2. Careful: at the game's own cautious speed (1.60's
// GetTeamPace walks crouched and enters rooms crouched at it), Search carefully.
function bool StartTeam(int ti, optional bool bCareful)
{
    local R6RainbowTeam T;

    T = TeamAt(ti);
    if (T == None || T.m_iMemberCount <= 0)
        return false;
    if (T.m_bLeaderIsAPlayer)
    {
        Say("Search: you lead that team");
        log("[Search] search_refused team=" $ (ti + 1) $ " why=player_team");
        return false;
    }
    if (Escorting(T))
    {
        Say("Search refused: escorting");
        log("[Search] search_refused team=" $ (ti + 1) $ " why=escorting");
        return false;
    }
    if (!TeamUsable(T))
    {
        log("[Search] search_refused team=" $ (ti + 1) $ " why=no_leader");
        return false;
    }
    if (m_TOn[ti] == 0)
    {
        m_TSaved[ti] = int(T.m_eMovementMode);
        m_TSpeed[ti] = int(T.m_eMovementSpeed);
        m_TCleared[ti] = 0;
        m_TStalls[ti] = 0;
    }
    m_TOn[ti] = 1;
    m_TSec[ti] = -1;
    m_TReissue[ti] = 0;
    m_TOmni[ti] = 0;
    m_TStartAt[ti] = Level.TimeSeconds;
    m_TPickAt[ti] = 0.0;
    m_TNextPick[ti] = 0.0;
    m_TActAt[ti] = 0.0;
    T.m_bTeamIsHoldingPosition = false;
    T.m_eMovementMode = MOVE_Assault;
    m_TCareful[ti] = int(bCareful);
    if (bCareful)
        T.m_eMovementSpeed = SPEED_Cautious;
    else
        SetSpeed(T, m_TSpeed[ti]);
    // Search takes the team off its plan: a plan go code it waits for would hold every door entry.
    log("[Search] search_plan gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " go=" $ int(T.m_eGoCode) $ " plan_action=" $ int(T.m_ePlanAction) $ " leader_state=" $ T.m_TeamLeader.Controller.GetStateName() $ " speed_was=" $ m_TSpeed[ti] $ " speed=" $ int(T.m_eMovementSpeed));
    T.ResetTeamGoCode();
    return true;
}

// The command: every AI-led team, or the teams of the selected operators; with iMask (the TEAM page's
// ticked slots, bit per slot) only those teams. The first order builds the sectors (a few timer ticks)
// and starts when they are ready.
function Order(optional bool bCareful, optional int iMask)
{
    local int i, ti;
    local R6RainbowTeam T;

    if (iMask != 0)
    {
        for (ti = 0; ti < 3; ti++)
        {
            T = TeamAt(ti);
            if ((iMask & (1 << ti)) != 0 && T != None && T.m_iMemberCount > 0 && !T.m_bLeaderIsAPlayer)
            {
                m_PendTeam[ti] = 1;
                m_PendCareful[ti] = int(bCareful);
            }
        }
    }
    else if (m_CA.GroupActive())
    {
        for (i = 0; i < m_CA.m_Group.Length; i++)
        {
            if (m_CA.m_Group[i] == None)
                continue;
            ti = TeamIndex(m_CA.m_Group[i].m_TeamManager);
            if (ti >= 0)
            {
                m_PendTeam[ti] = 1;
                m_PendCareful[ti] = int(bCareful);
            }
        }
    }
    else
    {
        for (ti = 0; ti < 3; ti++)
        {
            T = TeamAt(ti);
            if (T != None && T.m_iMemberCount > 0 && !T.m_bLeaderIsAPlayer)
            {
                m_PendTeam[ti] = 1;
                m_PendCareful[ti] = int(bCareful);
            }
        }
    }
    // A breach order still running on a team Search now takes (one that became AI-led after a team switch) would
    // take it back with its stock Clear: Search is the later order, so the breach stops (audit R2).
    for (ti = 0; ti < 3; ti++)
        if (m_PendTeam[ti] == 1)
            m_CA.BreachCancel(TeamAt(ti), "search");
    m_bOrderPending = true;
    if (m_iBuild == 0)
    {
        StartBuild();
        Say("Search: mapping");
    }
    SetTimer(0.1, true);
}

function Launch()
{
    local int ti, n;
    local string sScope;

    m_bOrderPending = false;
    if (m_SecW.Length == 0)
    {
        Say("Search: no map data");
        for (ti = 0; ti < 3; ti++)
            m_PendTeam[ti] = 0;
        return;
    }
    if (TeamsOn() == 0)
    {
        m_fSearchStart = Level.TimeSeconds;
        if (m_iPassKeep == 0)
            m_iPass = 0;
        m_iPassKeep = 0;
        m_iStalls = 0;
    }
    for (ti = 0; ti < 3; ti++)
    {
        if (m_PendTeam[ti] == 0)
            continue;
        m_PendTeam[ti] = 0;
        if (StartTeam(ti, m_PendCareful[ti] == 1))
        {
            n++;
            if (sScope != "")
                sScope = sScope $ ",";
            sScope = sScope $ (ti + 1);
            Ack(ti);
        }
    }
    if (n == 0)
    {
        if (TeamsOn() == 0)
            Say("Search: no AI team");
        SetTimer(0.25, true);
        return;
    }
    m_iLastLeft = TerrosLeft();
    log("[Search] search_start gt=" $ Level.TimeSeconds $ " scope=" $ sScope $ " left=" $ m_iLastLeft $ " sectors=" $ m_SecW.Length $ " hold_end=1" $ " roe=" $ RoeText() $ " careful=" $ CarefulText());
    if (CarefulText() != "")
        Say("Search carefully: " $ m_iLastLeft $ " left");
    else
        Say("Search: " $ m_iLastLeft $ " left");
    SetTimer(0.25, true);
    m_fNextSecond = 0.0;
}

// Sets the team's movement speed from its saved number (EMovementSpeed: Blitz 0, Normal 1,
// Cautious 2; the compiler casts no int to an enum).
static function SetSpeed(R6RainbowTeam T, int iSpeed)
{
    if (iSpeed == 0)
        T.m_eMovementSpeed = SPEED_Blitz;
    else if (iSpeed == 2)
        T.m_eMovementSpeed = SPEED_Cautious;
    else
        T.m_eMovementSpeed = SPEED_Normal;
}

// Sets the team's rules of engagement from its number (EMovementMode: Assault 0, Infiltrate 1, Recon 2).
static function SetRoe(R6RainbowTeam T, int iRoe)
{
    if (iRoe == 1)
        T.m_eMovementMode = MOVE_Infiltrate;
    else if (iRoe == 2)
        T.m_eMovementMode = MOVE_Recon;
    else
        T.m_eMovementMode = MOVE_Assault;
}

// The team's movement speed now, for the log ("none" without a team).
function string SpeedText(R6RainbowTeam T)
{
    if (T == None)
        return "none";
    return string(int(T.m_eMovementSpeed));
}

// The careful teams, "2,3" (empty: none).
function string CarefulText()
{
    local int ti;
    local string S;

    for (ti = 0; ti < 3; ti++)
        if (m_TOn[ti] != 0 && m_TCareful[ti] == 1)
        {
            if (S != "")
                S = S $ ",";
            S = S $ (ti + 1);
        }
    return S;
}

function string RoeText()
{
    local int ti;
    local string S;

    for (ti = 0; ti < 3; ti++)
        if (m_TOn[ti] != 0)
        {
            if (S != "")
                S = S $ ",";
            S = S $ (ti + 1) $ ":" $ m_TSaved[ti];
        }
    return S;
}

// The four acks of a start: the lead's receive-order line, the Go hand signal. (Text is in Order;
// the haptic pulse is the launcher's, from the search_start event.)
function Ack(int ti)
{
    local R6RainbowTeam T;

    T = TeamAt(ti);
    if (T.m_MemberVoicesMgr != None && T.m_TeamLeader != None)
        T.m_MemberVoicesMgr.PlayRainbowMemberVoices(T.m_TeamLeader, RMV_TeamReceiveOrder);
    if (T.m_TeamLeader != None)
        T.m_TeamLeader.PlayCommunicationAnimation(COM_Go);
}

//-----------------------------------------------------------------------------
// Sectors
//-----------------------------------------------------------------------------

function int Ms()
{
    return Level.Second * 1000 + Level.Millisecond;
}

function bool Ok(NavigationPoint N)
{
    return N != None && !N.bBlocked && !N.IsA('Ladder');
}

function bool SeesPoint(vector vA, vector vB)
{
    return FastTrace(vB + vect(0,0,40), vA + vect(0,0,40));
}

// Building runs in steps of a bounded amount of work per timer tick: one script call may run only a
// million loop iterations, and a map has hundreds of points. m_iBuild: 0 not started, 1 grow sectors,
// 2 merge the small ones, 3 finish, 4 done.
function StartBuild()
{
    local NavigationPoint N;

    if (m_iBuild != 0)
        return;
    m_iBuild = 1;
    m_iBStartMs = Ms();
    foreach AllActors(class'NavigationPoint', N)
    {
        if (!Ok(N))
        {
            m_iBDrop++;
            continue;
        }
        m_Nodes[m_Nodes.Length] = N;
        m_NodeSec[m_NodeSec.Length] = -1;
        m_NodeSeen[m_NodeSeen.Length] = 0;
    }
    m_iBSeed = 0;
    m_iBMerge = 0;
}

function bool Building()
{
    return m_iBuild > 0 && m_iBuild < 4;
}

function BuildStep()
{
    local int work;

    while (work < 60000 && m_iBuild > 0 && m_iBuild < 4)
    {
        if (m_iBuild == 1)
            work += GrowOne();
        else if (m_iBuild == 2)
            work += MergeOne();
        else
        {
            FinishBuild();
            work += m_Nodes.Length * 3;
        }
    }
}

// The next unassigned node seeds a sector that takes the unassigned points near it on its floor and
// in its sight. Returns the work done.
function int GrowOne()
{
    local int i, j, s, n;
    local float d;

    n = m_Nodes.Length;
    i = m_iBSeed;
    if (i >= n)
    {
        m_iBuild = 2;
        return 1;
    }
    m_iBSeed++;
    if (m_NodeSec[i] >= 0)
        return 1;
    s = m_SecW.Length;
    m_SecW[s] = 0;
    for (j = i; j < n; j++)
    {
        if (m_NodeSec[j] >= 0)
            continue;
        d = VSize(m_Nodes[j].Location - m_Nodes[i].Location);
        if (j != i && (d > SectorRadius || Abs(m_Nodes[j].Location.Z - m_Nodes[i].Location.Z) > FloorHeight))
            continue;
        if (j != i && !SeesPoint(m_Nodes[i].Location, m_Nodes[j].Location))
            continue;
        m_NodeSec[j] = s;
        m_SecW[s] = m_SecW[s] + 1;
    }
    return n - i;
}

// A sector of one or two points joins the nearest bigger sector within sight, so closets are not
// sectors of their own. One sector per call.
function int MergeOne()
{
    local int i, j, s, best, n;
    local float d, bestD;

    s = m_iBMerge;
    if (s >= m_SecW.Length)
    {
        m_iBuild = 3;
        return 1;
    }
    m_iBMerge++;
    if (m_SecW[s] == 0 || m_SecW[s] > 2)
        return 1;
    n = m_Nodes.Length;
    best = -1;
    bestD = 900.0;
    for (i = 0; i < n; i++)
    {
        if (m_NodeSec[i] != s)
            continue;
        for (j = 0; j < n; j++)
        {
            if (m_NodeSec[j] == s || m_NodeSec[j] < 0 || m_SecW[m_NodeSec[j]] <= 2)
                continue;
            d = VSize(m_Nodes[j].Location - m_Nodes[i].Location);
            if (d < bestD && Abs(m_Nodes[j].Location.Z - m_Nodes[i].Location.Z) <= FloorHeight && SeesPoint(m_Nodes[i].Location, m_Nodes[j].Location))
            {
                bestD = d;
                best = m_NodeSec[j];
            }
        }
    }
    if (best >= 0)
    {
        for (i = 0; i < n; i++)
            if (m_NodeSec[i] == s)
                m_NodeSec[i] = best;
        m_SecW[best] = m_SecW[best] + m_SecW[s];
        m_SecW[s] = 0;
        m_iBMerged++;
    }
    return 3 * n;
}

// Drops the empty sectors, numbers the rest from 0, gives each its centre node and floor point.
function FinishBuild()
{
    local int i, s, j, nOld, c;
    local array<int> Map;
    local array<vector> Sum;
    local array<float> BestD;
    local array<int> Cnt;
    local vector vC, vF;

    nOld = m_SecW.Length;
    j = 0;
    for (s = 0; s < nOld; s++)
    {
        Map[s] = -1;
        if (m_SecW[s] > 0)
        {
            Map[s] = j;
            j++;
        }
    }
    for (i = 0; i < m_Nodes.Length; i++)
        m_NodeSec[i] = Map[m_NodeSec[i]];
    m_SecW.Length = 0;
    for (s = 0; s < j; s++)
    {
        Sum[s] = vect(0,0,0);
        Cnt[s] = 0;
        BestD[s] = 99999999.0;
        m_SecW[s] = 0;
        m_SecSeen[s] = 0;
        m_SecState[s] = 0;
        m_SecStamp[s] = 0.0;
        m_SecClaim[s] = 0;
        m_SecClaimUntil[s] = 0.0;
        m_SecNode[s] = None;
    }
    for (i = 0; i < m_Nodes.Length; i++)
    {
        c = m_NodeSec[i];
        Sum[c] = Sum[c] + m_Nodes[i].Location;
        Cnt[c]++;
    }
    for (s = 0; s < j; s++)
    {
        m_SecW[s] = Cnt[s];
        Sum[s] = Sum[s] / float(Cnt[s]);
    }
    for (i = 0; i < m_Nodes.Length; i++)
    {
        c = m_NodeSec[i];
        if (VSize(m_Nodes[i].Location - Sum[c]) < BestD[c])
        {
            BestD[c] = VSize(m_Nodes[i].Location - Sum[c]);
            m_SecNode[c] = m_Nodes[i];
        }
    }
    for (s = 0; s < j; s++)
    {
        // The floor under the node: the move order's target stands 80 uu above it (the way the
        // game's own team move does), so a node's own height is not used.
        if (m_CA.FloorBelow(m_SecNode[s].Location + vect(0,0,16), vF))
            m_SecPos[s] = vF;
        else
            m_SecPos[s] = m_SecNode[s].Location - vect(0,0,80);
    }
    m_SecCool.Length = j * 3;
    m_iBuild = 4;
    m_bBuilt = true;
    vC = vect(0,0,0);
    log("[Search] search_sectors count=" $ j $ " nodes=" $ m_Nodes.Length $ " dropped_nodes=" $ m_iBDrop $ " merged=" $ m_iBMerged $ " build_ms=" $ (Ms() - m_iBStartMs));
}

// The sector of the node nearest a point on its floor, -1 when none is near.
function int SectorAt(vector vP)
{
    local int i, best;
    local float d, bestD;

    best = -1;
    bestD = 700.0;
    for (i = 0; i < m_Nodes.Length; i++)
    {
        if (Abs(m_Nodes[i].Location.Z - vP.Z) > 160.0)
            continue;
        d = VSize(m_Nodes[i].Location - vP);
        if (d < bestD)
        {
            bestD = d;
            best = m_NodeSec[i];
        }
    }
    return best;
}

//-----------------------------------------------------------------------------
// The cleared set
//-----------------------------------------------------------------------------

function MarkSeen(int i, int ti, string sHow)
{
    local int s;

    if (m_NodeSeen[i] != 0)
        return;
    m_NodeSeen[i] = 1;
    s = m_NodeSec[i];
    m_SecSeen[s] = m_SecSeen[s] + 1;
    m_SecStamp[s] = Level.TimeSeconds;
    if (m_SecState[s] != 1 && float(m_SecSeen[s]) >= ClearedFraction * float(m_SecW[s]))
        Clear(s, ti, sHow);
}

function Clear(int s, int ti, string sHow)
{
    local int i, nCl;

    m_SecState[s] = 1;
    m_SecStamp[s] = Level.TimeSeconds;
    m_SecClaim[s] = 0;
    if (ti >= 0 && ti < 3)
        m_TCleared[ti] = m_TCleared[ti] + 1;
    for (i = 0; i < m_SecW.Length; i++)
        if (m_SecState[i] == 1)
            nCl++;
    log("[Search] search_cleared gt=" $ Level.TimeSeconds $ " sector=" $ s $ " by=" $ (ti + 1) $ " how=" $ sHow $ " cleared_total=" $ nCl $ " uncleared_total=" $ (m_SecW.Length - nCl));
}

function Dirty(int s, string sWhy)
{
    local int i;

    if (m_SecState[s] == 2)
        return;
    m_SecState[s] = 2;
    m_SecSeen[s] = 0;
    for (i = 0; i < m_Nodes.Length; i++)
        if (m_NodeSec[i] == s)
            m_NodeSeen[i] = 0;
    log("[Search] search_dirty gt=" $ Level.TimeSeconds $ " sector=" $ s $ " reason=" $ sWhy);
}

// All living Rainbows, the player's pawn included.
function int Rainbows(out array<R6Rainbow> L, out array<int> Ti)
{
    local int k, i;
    local R6RainbowTeam T;

    L.Length = 0;
    Ti.Length = 0;
    for (k = 0; k < 3; k++)
    {
        T = TeamAt(k);
        if (T == None)
            continue;
        for (i = 0; i < T.m_iMemberCount; i++)
            if (T.m_Team[i] != None && T.m_Team[i].IsAlive())
            {
                L[L.Length] = T.m_Team[i];
                Ti[Ti.Length] = k;
            }
    }
    return L.Length;
}

// One pawn per call, round robin: marks the points it stands near or sees, and terrorists it sees.
function SamplePawn(R6Rainbow P, int ti)
{
    local int i, n, ts, s;
    local vector vEye, vDir, vTo;
    local float dH, dist;
    local R6Terrorist Ter;

    vEye = P.Location + P.EyePosition();
    vDir = vector(P.GetViewRotation());
    n = m_Nodes.Length;
    m_iTraceBudget = 24;
    for (i = 0; i < n; i++)
    {
        s = (m_iNodeCur + i) % n;
        if (m_NodeSeen[s] != 0)
            continue;
        vTo = m_Nodes[s].Location - P.Location;
        if (Abs(vTo.Z) > 160.0)
            continue;
        dH = Sqrt(vTo.X * vTo.X + vTo.Y * vTo.Y);
        if (dH < 150.0)
        {
            MarkSeen(s, ti, "walked");
            continue;
        }
        if (dH > 1500.0 || Normal(vTo) dot vDir < -0.17)
            continue;
        if (m_iTraceBudget <= 0)
        {
            m_iNodeCur = s;
            break;
        }
        m_iTraceBudget--;
        if (FastTrace(m_Nodes[s].Location + vect(0,0,60), vEye))
            MarkSeen(s, ti, "seen");
    }
    if (i >= n)
        m_iNodeCur = (m_iNodeCur + n / 3) % n;
    // Terrorists in sight make their sector hot.
    for (i = 0; i < GI().m_listAllTerrorists.Length; i++)
    {
        Ter = GI().m_listAllTerrorists[i];
        if (Ter == None || !Ter.IsAlive())
            continue;
        vTo = Ter.Location - P.Location;
        dist = VSize(vTo);
        if (dist > 1800.0 || Normal(vTo) dot vDir < -0.17)
            continue;
        if (!FastTrace(Ter.Location, vEye))
            continue;
        ts = SectorAt(Ter.Location);
        if (ts >= 0 && m_SecState[ts] != 2)
            Dirty(ts, "sighting");
    }
}

function Sample()
{
    local array<R6Rainbow> L;
    local array<int> Ti;
    local int n;

    local int iMs;

    if (m_iLadderTest != 0)
        class'SmartTargetSearchTest'.static.LadderTick(self);
    StrandWatch();
    n = Rainbows(L, Ti);
    if (n == 0)
        return;
    iMs = Ms();
    m_iPawnCur = (m_iPawnCur + 1) % n;
    SamplePawn(L[m_iPawnCur], Ti[m_iPawnCur]);
    iMs = Ms() - iMs;
    if (iMs < 0)
        iMs = iMs + 60000;
    m_iSampleN++;
    m_iSampleMs = m_iSampleMs + iMs;
    if (iMs > m_iSampleMax)
        m_iSampleMax = iMs;
}

//-----------------------------------------------------------------------------
// The planner
//-----------------------------------------------------------------------------

function int Uncleared()
{
    local int s, n;

    for (s = 0; s < m_SecW.Length; s++)
        if (m_SecState[s] != 1)
            n++;
    return n;
}

function int HotCount()
{
    local int s, n;

    for (s = 0; s < m_SecW.Length; s++)
        if (m_SecState[s] == 2)
            n++;
    return n;
}

// Pick the next sector for team ti, or -1.
function int PickFor(int ti, out string sReason, out float fCost, out int nCand, out int nClaimed, optional out int nCooled)
{
    local int s, best, other;
    local float c, bestC;
    local R6RainbowTeam T;
    local vector vL;
    local R6Terrorist Ter;
    local int hintSec, k, nSh, nUnr;
    local int shS[4];
    local float shC[4];
    local R6RainbowAI AI;

    T = TeamAt(ti);
    vL = T.m_TeamLeader.Location;
    best = -1;
    bestC = 99999999.0;
    sReason = "nearest";
    hintSec = -1;
    Ter = LastOne();
    if (HintMode != 0 && Level.TimeSeconds - m_fSearchStart > HintAfter && Ter != None)
        hintSec = SectorAt(Ter.Location);
    for (s = 0; s < m_SecW.Length; s++)
    {
        if (m_SecState[s] == 1)
            continue;
        nCand++;
        if (m_SecClaim[s] != 0 && m_SecClaim[s] != ti + 1 && m_SecClaimUntil[s] > Level.TimeSeconds)
        {
            nClaimed++;
            continue;
        }
        if (m_SecCool[s * 3 + ti] > Level.TimeSeconds)
        {
            nCooled++;
            continue;
        }
        c = VSize(m_SecNode[s].Location - vL);
        if (Abs(m_SecNode[s].Location.Z - vL.Z) > FloorHeight)
            c = c + 600.0;
        // the four nearest by straight line go on to the path check
        if (nSh < 4)
            nSh++;
        else if (c >= shC[3])
            continue;
        k = nSh - 1;
        while (k > 0 && shC[k - 1] > c)
        {
            shC[k] = shC[k - 1];
            shS[k] = shS[k - 1];
            k--;
        }
        shC[k] = c;
        shS[k] = s;
    }
    AI = R6RainbowAI(T.m_TeamLeader.Controller);
    for (k = 0; k < nSh; k++)
    {
        s = shS[k];
        // The route cache gives the walked distance (RouteDist); no route drops the sector for a while.
        c = shC[k];
        if (AI != None)
        {
            if (AI.FindPathToward(m_SecNode[s], true) == None)
            {
                m_SecCool[s * 3 + ti] = Level.TimeSeconds + 60.0;
                nUnr++;
                log("[Search] search_unreachable gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " sector=" $ s $ " why=no_route");
                continue;
            }
            c = AI.RouteDist;
            if (Abs(m_SecNode[s].Location.Z - vL.Z) > FloorHeight)
                c = c + 300.0;
        }
        if (m_SecState[s] == 2)
            c = c - 400.0;
        if (s == hintSec)
            c = c - 1500.0;
        // spread: another team's current target near this one costs more
        for (other = 0; other < 3; other++)
            if (other != ti && m_TOn[other] != 0 && m_TSec[other] >= 0 && VSize(m_SecNode[m_TSec[other]].Location - m_SecNode[s].Location) < 1200.0)
                c = c + 500.0;
        if (c < bestC)
        {
            bestC = c;
            best = s;
            if (m_SecState[s] == 2)
                sReason = "hot";
            else if (s == hintSec)
                sReason = "hint";
            else
                sReason = "nearest";
        }
    }
    // Every near sector had no route from where the leader stands: wait before looking at the next four
    // (the leader may be on a ladder or in a pocket), instead of burning through the map in one second.
    if (best < 0 && nUnr > 0)
        m_TNextPick[ti] = Level.TimeSeconds + 5.0;
    fCost = bestC;
    return best;
}

// Sends the leader to the point and the rest after him (the way is spike-decided, see the spec).
function IssueMove(int ti, vector vFloor)
{
    local R6RainbowTeam T;
    local R6RainbowAI AI;
    local int i;

    T = TeamAt(ti);
    AI = R6RainbowAI(T.m_TeamLeader.Controller);
    if (AI == None)
        return;
    m_TDest[ti] = vFloor;
    T.m_bTeamIsHoldingPosition = false;
    T.ResetTeamGoCode();
    T.m_iTeamAction = 256;
    T.m_vActionLocation = vFloor + vect(0,0,80);
    if (AI.IsInState('TeamMoveTo'))
        AI.ResetTeamMoveTo();
    AI.GotoState('TeamMoveTo');
    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] != None && T.m_Team[i] != T.m_TeamLeader && T.m_Team[i].IsAlive() && T.m_Team[i].Controller != None)
            T.m_Team[i].Controller.GotoState('FollowLeader');
}

function Pick(int ti)
{
    local int s, nCand, nClaimed, nCooled;
    local string sReason;
    local float fCost;
    local R6RainbowTeam T;
    local vector vFloor;

    if (Level.TimeSeconds < m_TNextPick[ti])
        return;
    T = TeamAt(ti);
    s = PickFor(ti, sReason, fCost, nCand, nClaimed, nCooled);
    if (s < 0)
    {
        if (Uncleared() == 0)
            Swept(ti);
        // Every sector this team may take is cooling down after a stall (another team's claims aside): it
        // would stand idle until the cool-down ends and then go back to the same stalled sector, round and
        // round (green team is holding on search and there is 3 terrorists left). It
        // takes the swept path instead: the revisit pass, or the swept end once that pass is used.
        else if (nCooled > 0 && nCooled + nClaimed >= nCand && m_TNextPick[ti] <= Level.TimeSeconds)
        {
            log("[Search] search_cooled gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " candidates=" $ nCand $ " cooled=" $ nCooled $ " claimed_by_others=" $ nClaimed);
            Swept(ti);
        }
        return;
    }
    m_TSec[ti] = s;
    m_TPickAt[ti] = Level.TimeSeconds;
    m_TProgAt[ti] = Level.TimeSeconds;
    m_TLastPos[ti] = T.m_TeamLeader.Location;
    m_SecClaim[s] = ti + 1;
    m_SecClaimUntil[s] = Level.TimeSeconds + 90.0;
    m_TReissue[ti] = 0;
    // The next action starts its own block clock: an old one (a pick made after the last action's budget ran
    // out) made a later climb read as long overdue and cut it at once.
    m_TBlockAt[ti] = 0;
    vFloor = m_SecPos[s];
    log("[Search] search_pick gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " sector=" $ s $ " cost=" $ int(fCost) $ " mode=" $ int(T.m_eMovementMode) $ " speed=" $ int(T.m_eMovementSpeed) $ " reason=" $ sReason $ " candidates=" $ nCand $ " claimed_by_others=" $ nClaimed);
    IssueMove(ti, vFloor);
}

// Every sector is cleared. The first time with terrorists left: a second pass, oldest first.
function Swept(int ti)
{
    local int s, left;

    left = TerrosLeft();
    if (left > 0 && m_iPass == 0)
    {
        m_iPass = 1;
        for (s = 0; s < m_SecW.Length; s++)
        {
            m_SecState[s] = 0;
            m_SecSeen[s] = 0;
        }
        for (s = 0; s < m_Nodes.Length; s++)
            m_NodeSeen[s] = 0;
        log("[Search] search_revisit gt=" $ Level.TimeSeconds $ " left=" $ left);
        Say("Search: swept, " $ left $ " left. Going round again");
        return;
    }
    EndTeam(ti, "swept");
}

// The name of the door action a member of the team is in (lock pick, breach charge, door open), or
// "". A team in one is working, not stalled: cutting a lock pick short restarts it from the beginning.
function string InAction(R6RainbowTeam T)
{
    local int i;
    local R6RainbowAI AI;

    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None || !T.m_Team[i].IsAlive())
            continue;
        AI = R6RainbowAI(T.m_Team[i].Controller);
        if (AI == None)
            continue;
        if (AI.IsInState('LockPickDoor'))
            return "LockPickDoor";
        if (AI.IsInState('PlaceBreachingCharge'))
            return "PlaceBreachingCharge";
        if (AI.IsInState('DetonateBreachingCharge'))
            return "DetonateBreachingCharge";
        if (AI.IsInState('OpenDoor'))
            return "OpenDoor";
        // A climb in progress is not interrupted either (a member on a ladder, or on his way to one).
        if (OnLadderStates(AI) || T.m_Team[i].Physics == PHYS_Ladder)
            return "Ladder";
    }
    // Nor is the team's climb: 1.60 sets the team's climbing flag for the whole team climb (its leader waits for it in
    // WaitForTeam) and clears it when every member is on his side. In between, a member waiting for his turn can be
    // in no ladder state for a moment (1.60's FindPathToTarget detour inside TeamClimbLadder); a pick then sent the
    // leader back down the ladder while his team was still coming up. A flag left set with nobody climbing is
    // cleared by ClimbWatch.
    if (T.m_bTeamIsClimbingLadder)
        return "Ladder";
    return "";
}

// One word per member for the stall detail: AI state, physics, the pawn's own climbing flag.
function string MemberText(R6RainbowTeam T)
{
    local int i;
    local string S;

    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None || !T.m_Team[i].IsAlive() || T.m_Team[i].Controller == None)
            continue;
        if (S != "")
            S = S $ ",";
        S = S $ T.m_Team[i].Controller.GetStateName() $ "/" $ int(T.m_Team[i].Physics) $ "/" $ int(T.m_Team[i].m_bIsClimbingLadder);
    }
    return S;
}

function bool OnLadderStates(R6RainbowAI AI)
{
    return AI.IsInState('ApproachLadder') || AI.IsInState('WaitToClimbLadder') || AI.IsInState('BeginClimbingLadder')
        || AI.IsInState('EndClimbingLadder') || AI.IsInState('TeamClimbLadder') || AI.IsInState('TeamClimbStartNoLeader')
        || AI.IsInState('TeamClimbEndNoLeader') || LadderDetour(AI);
}

// 1.60's team climb finds a path to the ladder's end when it cannot walk there directly (FindPathToTarget, then
// back to the state it came from): the member is still on his way to the ladder.
function bool LadderDetour(R6RainbowAI AI)
{
    local name N;

    if (!AI.IsInState('FindPathToTarget'))
        return false;
    N = AI.m_PostFindPathToState;
    return N == 'TeamClimbLadder' || N == 'ApproachLadder' || N == 'WaitToClimbLadder' || N == 'TeamClimbStartNoLeader'
        || N == 'TeamClimbEndNoLeader';
}

// True when nobody of the team is on a ladder or going to one.
function bool NobodyClimbing(R6RainbowTeam T)
{
    local int i;
    local R6RainbowAI AI;

    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None || !T.m_Team[i].IsAlive())
            continue;
        // Only a pawn really on a ladder counts: its own climbing flag can be stale too.
        if (T.m_Team[i].Physics == PHYS_Ladder)
            return false;
        AI = R6RainbowAI(T.m_Team[i].Controller);
        if (AI != None && OnLadderStates(AI))
            return false;
    }
    return true;
}

// The team's "climbing a ladder" flag can be left set when a climb is cut short (a stalled team, a new
// order). While it is set the game skips the team's door entries and its leader waits for a climb that is
// not happening, so every re-pick fails. Nobody on a ladder for 4 s: finish the climb the way the game does.
function ClimbWatch(int ti, R6RainbowTeam T)
{
    local int i;

    if (!T.m_bTeamIsClimbingLadder || !NobodyClimbing(T))
    {
        m_TClimbAt[ti] = 0.0;
        return;
    }
    if (m_TClimbAt[ti] == 0.0)
    {
        m_TClimbAt[ti] = Level.TimeSeconds;
        return;
    }
    if (Level.TimeSeconds - m_TClimbAt[ti] < 4.0)
        return;
    m_TClimbAt[ti] = 0.0;
    log("[Search] search_climb_clear gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " leader_state=" $ T.m_TeamLeader.Controller.GetStateName());
    // The members' own flags are stale as well (nobody is on a ladder): clear them, as the game's end of a
    // climb would have.
    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] != None && T.m_Team[i].m_bIsClimbingLadder)
            T.m_Team[i].m_bIsClimbingLadder = false;
    T.TeamFinishedClimbingLadder();
}

function string DoorLocked(R6RainbowTeam T)
{
    local int i;
    local R6RainbowAI AI;

    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None)
            continue;
        AI = R6RainbowAI(T.m_Team[i].Controller);
        if (AI != None && AI.m_RotatingDoor != None)
            return string(AI.m_RotatingDoor.m_bIsDoorLocked);
    }
    return "none";
}

function Progress(int ti)
{
    local R6RainbowTeam T;
    local R6RainbowAI AI;
    local int s, i;
    local float d;
    local bool bNear;
    local Name N;
    local string sAct;

    T = TeamAt(ti);
    AI = R6RainbowAI(T.m_TeamLeader.Controller);
    s = m_TSec[ti];
    if (s >= 0)
    {
        // A claim lasts while the team works on the sector (a hot sector holds a team for minutes).
        m_SecClaim[s] = ti + 1;
        m_SecClaimUntil[s] = Level.TimeSeconds + 90.0;
        for (i = 0; i < T.m_iMemberCount; i++)
            if (T.m_Team[i] != None && T.m_Team[i].IsAlive() && VSize(T.m_Team[i].Location - m_SecNode[s].Location) < 300.0)
                bNear = true;
        if (m_SecState[s] == 1 || (bNear && m_SecState[s] == 0))
        {
            // Standing in the room counts as visiting it: its points were walked or in view.
            if (m_SecState[s] == 0)
                Clear(s, ti, "arrived");
            if (m_SecClaim[s] == ti + 1)
                m_SecClaim[s] = 0;
            m_TSec[ti] = -1;
            m_TPickAt[ti] = 0.0;
            return;
        }
        // A hot sector is not cleared by standing in it (a terrorist was seen there): the team stays
        // until it is seen again, and the stall rule below frees it after 8 s without movement.
        // Progress is the leader getting somewhere: 120 uu from where he was, not nearer the target
        // (a route winds, and a ladder or a door does not shorten the line).
        d = VSize(T.m_TeamLeader.Location - m_TLastPos[ti]);
        if (d > 120.0)
        {
            m_TLastPos[ti] = T.m_TeamLeader.Location;
            m_TProgAt[ti] = Level.TimeSeconds;
        }
        sAct = InAction(T);
        if (sAct != "")
        {
            if (m_TActAt[ti] == 0.0)
            {
                m_TActAt[ti] = Level.TimeSeconds;
                m_TActClockAt[ti] = Level.TimeSeconds;
                m_sTActState[ti] = sAct;
                m_TProgAt[ti] = Level.TimeSeconds;
                log("[Search] search_action gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " state=" $ sAct $ " sector=" $ s $ " door_locked=" $ DoorLocked(T));
            }
            // Working: the 8 s without movement does not apply, only the action's own budget. A climb that is
            // moving restarts it: a team of four on a long ladder climbs single file for longer than the budget,
            // and the pick that follows an interrupt would cut the member on the ladder off mid-climb. The
            // restarts end 180 s (four default budgets) after the climb began (ClimbMoving's own clock), so a climb
            // that retries for ever is cut at most one budget after that.
            if (ClimbMoving(ti, T))
                m_TActClockAt[ti] = Level.TimeSeconds;
            if (Level.TimeSeconds - m_TActClockAt[ti] < m_fActionBudget)
                return;
            m_iStalls++;
            m_TStalls[ti]++;
            m_SecCool[s * 3 + ti] = Level.TimeSeconds + 60.0;
            if (m_SecClaim[s] == ti + 1)
                m_SecClaim[s] = 0;
            log("[Search] search_stall gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " sector=" $ s $ " state=" $ sAct $ " secs=" $ int(Level.TimeSeconds - m_TActAt[ti]) $ " action=interrupt");
            ActionOver(ti, "interrupted");
            m_TSec[ti] = -1;
            m_TPickAt[ti] = 0.0;
            return;
        }
        if (m_TActAt[ti] != 0.0)
        {
            ActionOver(ti, "finished");
            m_TProgAt[ti] = Level.TimeSeconds;
        }
        if (AI != None && !AI.IsInState('TeamMoveTo') && Level.TimeSeconds - m_TProgAt[ti] > 3.0 && m_TReissue[ti] < 2)
        {
            m_TReissue[ti]++;
            // The second try aims at the navigation point itself (a floor point can be one a route
            // search finds no way to, on stairs for example).
            IssueMove(ti, m_SecNode[s].Location - vect(0,0,80));
            m_TProgAt[ti] = Level.TimeSeconds;
            return;
        }
        if (Level.TimeSeconds - m_TProgAt[ti] > 8.0)
        {
            m_iStalls++;
            // The leader's controller may be another mod's class (not an R6RainbowAI).
            if (AI != None)
            {
                N = AI.GetStateName();
                log("[Search] search_stall_detail gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " next=" $ AI.NextState $ " action=" $ T.m_iTeamAction $ " tstate=" $ int(T.m_eTeamState) $ " moveres=" $ int(AI.m_eMoveToResult) $ " climbing=" $ T.m_bTeamIsClimbingLadder $ " go=" $ int(T.m_eGoCode) $ " zulu=" $ T.m_bCAWaitingForZuluGoCode $ " members=" $ MemberText(T));
            }
            else
            {
                N = T.m_TeamLeader.Controller.GetStateName();
                log("[Search] search_stall_detail gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " controller=" $ T.m_TeamLeader.Controller.Class $ " action=" $ T.m_iTeamAction $ " tstate=" $ int(T.m_eTeamState) $ " climbing=" $ T.m_bTeamIsClimbingLadder $ " go=" $ int(T.m_eGoCode) $ " members=" $ MemberText(T));
            }
            m_TStalls[ti]++;
            m_SecCool[s * 3 + ti] = Level.TimeSeconds + 60.0;
            if (m_SecClaim[s] == ti + 1)
                m_SecClaim[s] = 0;
            log("[Search] search_stall gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " sector=" $ s $ " state=" $ N $ " secs=" $ int(Level.TimeSeconds - m_TPickAt[ti]) $ " action=repick");
            m_TSec[ti] = -1;
            m_TPickAt[ti] = 0.0;
        }
    }
}

// A door action ended: logged with the door's state. Cutting it short is safe: the lock pick's own
// state end stops its sound and its animation, so the move that follows leaves the team clean.
function ActionOver(int ti, string sHow)
{
    local R6RainbowTeam T;

    T = TeamAt(ti);
    log("[Search] search_action_end gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " state=" $ m_sTActState[ti] $ " secs=" $ int(Level.TimeSeconds - m_TActAt[ti]) $ " how=" $ sHow $ " door_locked=" $ DoorLocked(T));
    m_TActAt[ti] = 0.0;
}

// What the order leaves behind is finished with the game's own team functions (ending the bookkeeping
// alone left the leader walking to the last sector's point in TeamMoveTo with the Search move still the
// team's action, and a climbing flag set on a team the player had taken over, which the game's own orders
// to a team return at once on):
//  - a climbing flag with nobody on a ladder: TeamFinishedClimbingLadder (a climb in progress is left to
//    finish: the game ends it by itself);
//  - a stop, a finish or a retirement of an AI-led team: the Search move is completed (ActionCompleted: the
//    action is cleared, the followers regroup) and the team holds (AITeamHoldPosition leaves TeamMoveTo
//    and interrupts a lock pick; it does nothing while a climb is under way or a charge is being set);
//  - a player order (order, hold) or a swept ending (which holds below) gets the ladder step only.
function Teardown(int ti, R6RainbowTeam T, string sWhy)
{
    local int i;
    local string sDid;

    m_TClimbSince[ti] = 0.0;
    m_TClimbOffAt[ti] = 0.0;
    m_TBlockAt[ti] = 0.0;
    if (T == None || T.m_iMemberCount <= 0 || T.m_TeamLeader == None)
        return;
    if (m_TActAt[ti] != 0.0)
        ActionOver(ti, "ended");
    if (T.m_bTeamIsClimbingLadder)
    {
        if (NobodyClimbing(T))
        {
            for (i = 0; i < T.m_iMemberCount; i++)
                if (T.m_Team[i] != None && T.m_Team[i].m_bIsClimbingLadder)
                    T.m_Team[i].m_bIsClimbingLadder = false;
            T.TeamFinishedClimbingLadder();
            sDid = sDid $ "climb_finished,";
        }
        else
            sDid = sDid $ "climb_left,";
    }
    if (!T.m_bLeaderIsAPlayer && sWhy != "order" && sWhy != "hold")
    {
        if (T.m_iTeamAction == 256)
        {
            T.ActionCompleted(true);
            sDid = sDid $ "action_cleared,";
        }
        if (sWhy != "swept" && !T.m_bTeamIsClimbingLadder)
        {
            T.AITeamHoldPosition();
            sDid = sDid $ "held,";
        }
    }
    if (sDid != "")
        log("[Search] search_teardown gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " reason=" $ sWhy $ " did=" $ Left(sDid, Len(sDid) - 1));
}

function EndTeam(int ti, string sWhy)
{
    local R6RainbowTeam T;
    local int s;
    local string sThen;

    if (m_TOn[ti] == 0)
        return;
    m_TOn[ti] = 0;
    m_TOffAt[ti] = Level.TimeSeconds;
    // A team ordered again starts with a fresh climb clock.
    m_TClimbSince[ti] = 0.0;
    m_TClimbOffAt[ti] = 0.0;
    m_TBlockAt[ti] = 0.0;
    T = TeamAt(ti);
    if (T != None)
        {
        SetRoe(T, m_TSaved[ti]);
        SetSpeed(T, m_TSpeed[ti]);
    }
    m_TCareful[ti] = 0;
    for (s = 0; s < m_SecW.Length; s++)
        if (m_SecClaim[s] == ti + 1)
            m_SecClaim[s] = 0;
    m_TSec[ti] = -1;
    Teardown(ti, T, sWhy);
    sThen = "none";
    if (sWhy == "swept" && T != None && TeamUsable(T))
        sThen = "hold";
    log("[Search] search_end gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " then=" $ sThen $ " reason=" $ sWhy $ " secs=" $ int(Level.TimeSeconds - m_TStartAt[ti]) $ " sectors_cleared_by_team=" $ m_TCleared[ti] $ " roe_restored=" $ m_TSaved[ti] $ " speed_restored=" $ SpeedText(T) $ " left=" $ TerrosLeft());
    if (sWhy == "swept" && T != None && TeamUsable(T))
    {
        // Swept: the team holds where it finished (the rules of engagement are back already).
        T.AITeamHoldPosition();
        Say("Area secure. Holding");
        if (T.m_MemberVoicesMgr != None && T.m_TeamLeader != None)
            T.m_MemberVoicesMgr.PlayRainbowMemberVoices(T.m_TeamLeader, RMV_TeamRegroupOnLead);
        if (T.m_TeamLeader != None)
            T.m_TeamLeader.PlayCommunicationAnimation(COM_Regroup);
    }
}

// A player order for a team ends its search (the commands and roses call this).
function CancelTeam(R6RainbowTeam T, string sWhy)
{
    local int ti;

    ti = TeamIndex(T);
    if (ti < 0)
        return;
    if (m_TOn[ti] != 0)
    {
        EndTeam(ti, sWhy);
        if (T.m_MemberVoicesMgr != None && T.m_TeamLeader != None && sWhy == "hold")
            T.m_MemberVoicesMgr.PlayRainbowMemberVoices(T.m_TeamLeader, RMV_TeamHoldUp);
    }
}

// Stop Search for the TEAM page's ticked slots only (bit per slot); the other teams keep searching.
function StopTeams(int iMask)
{
    local int ti;

    for (ti = 0; ti < 3; ti++)
        if ((iMask & (1 << ti)) != 0 && m_TOn[ti] != 0)
            CancelTeam(TeamAt(ti), "cancelled");
}

// A per-team ROE or speed order during that team's search: the search restores this value at its end
// instead of the one it saved at its start (-1 keeps the saved one). No search, nothing to keep.
function SetSaved(int ti, int iRoe, int iSpeed)
{
    if (ti < 0 || ti > 2 || m_TOn[ti] == 0)
        return;
    if (iRoe >= 0)
        m_TSaved[ti] = iRoe;
    if (iSpeed >= 0)
        m_TSpeed[ti] = iSpeed;
}

function CancelAll(string sWhy)
{
    local int ti;

    for (ti = 0; ti < 3; ti++)
        if (m_TOn[ti] != 0)
            CancelTeam(TeamAt(ti), sWhy);
}

// One terrorist left: the teams are told where he is (the game's own last-terrorist hunt does the
// same to the Rainbow side). The leader is sent to his place every 3 s while he lives; the team's own
// engagement does the rest. Logged once per team and a pick line when his sector changes, so the
// choice is never silent.
// A climb holds the order's moves for as long as a pick waits for one (TryPick's clock: restarted while the climb
// moves, ClimbMoving's cap, then one budget), so the last-terrorist move does not cut a team climb either.
function bool ClimbHolds(int ti, R6RainbowTeam T)
{
    if (InAction(T) == "Ladder")
    {
        if (m_TBlockAt[ti] == 0.0 || ClimbMoving(ti, T))
            m_TBlockAt[ti] = Level.TimeSeconds;
        return Level.TimeSeconds - m_TBlockAt[ti] < m_fActionBudget;
    }
    m_TBlockAt[ti] = 0.0;
    return false;
}

function OmniTick(int ti, R6Terrorist Ter)
{
    local int sec;
    local vector vF;

    if (m_TOmni[ti] == 0)
    {
        m_TOmni[ti] = 1;
        m_TOmniSec[ti] = -1;
        m_TOmniAt[ti] = 0.0;
        log("[Search] search_omniscient gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " pawn=" $ Ter.Name $ " left=1");
    }
    if (Level.TimeSeconds - m_TOmniAt[ti] < 3.0)
        return;
    if (ClimbHolds(ti, TeamAt(ti)))
        return;
    m_TOmniAt[ti] = Level.TimeSeconds;
    sec = SectorAt(Ter.Location);
    if (sec != m_TOmniSec[ti])
    {
        m_TOmniSec[ti] = sec;
        log("[Search] search_pick gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " sector=" $ sec $ " cost=" $ int(VSize(Ter.Location - TeamAt(ti).m_TeamLeader.Location)) $ " mode=" $ int(TeamAt(ti).m_eMovementMode) $ " reason=omniscient candidates=0 claimed_by_others=0");
    }
    if (!m_CA.FloorBelow(Ter.Location + vect(0,0,16), vF))
        vF = Ter.Location - vect(0,0,80);
    m_TSec[ti] = -1;
    IssueMove(ti, vF);
}

function Tick1(int ti)
{
    local R6RainbowTeam T;
    local int i, nAlive;

    T = TeamAt(ti);
    if (!TeamUsable(T))
    {
        EndTeam(ti, "retired");
        return;
    }
    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] != None && T.m_Team[i].IsAlive())
            nAlive++;
    if (T.m_bTeamIsHoldingPosition)
    {
        CancelTeam(T, "hold");
        return;
    }
    ClimbWatch(ti, T);
    // Forced Assault: a plan node may have reset it.
    T.m_eMovementMode = MOVE_Assault;
    if (int(T.m_eTeamState) == 6)
    {
        // Engaging: no re-pick, no stall timer; the contact's sector is hot.
        m_TProgAt[ti] = Level.TimeSeconds;
        if (T.m_TeamLeader != None && SectorAt(T.m_TeamLeader.Location) >= 0 && m_SecState[SectorAt(T.m_TeamLeader.Location)] == 1)
            Dirty(SectorAt(T.m_TeamLeader.Location), "contact");
        return;
    }
    if (OmniscientLast != 0 && TerrosLeft() == 1 && LastOne() != None)
    {
        OmniTick(ti, LastOne());
        return;
    }
    if (m_TSec[ti] < 0)
    {
        TryPick(ti, T);
    }
    else
        Progress(ti);
    // Progress may have cleared the sector (the team stands in it): the next pick waits for a member's
    // ladder or door action to end as well. A pick here once cut a leader's ladder climb short (his sector
    // counted as reached at the foot of the ladder) and left him hanging in root motion.
    if (m_TSec[ti] < 0 && m_TOn[ti] != 0)
        TryPick(ti, T);
}

// A member of the team is on a ladder (ladder physics, or the climb's start or end) and one of them has moved
// up or down it in the last 5 s. A pawn hung on a ladder does not count: it is not moving. One clock per climb
// (from the first member on a ladder until nobody has been on one for 10 s, so a team climbing single file is one
// climb) ends it 180 s (four default budgets) after the climb began: the budget then runs, and a climb that
// retries for ever is cut at most one budget later (225 s in all with the default budget).
function bool ClimbMoving(int ti, R6RainbowTeam T)
{
    local int i, k;
    local R6Rainbow P;
    local R6RainbowAI AI;
    local bool bOn;

    for (i = 0; i < T.m_iMemberCount && i < 4; i++)
    {
        k = ti * 4 + i;
        P = T.m_Team[i];
        if (P == None || !P.IsAlive())
            continue;
        AI = R6RainbowAI(P.Controller);
        if (P.Physics != PHYS_Ladder && (AI == None || !(AI.IsInState('BeginClimbingLadder') || AI.IsInState('EndClimbingLadder'))))
        {
            // Off the ladder: the next climb starts from a fresh height (a stale one, or none yet (0), would read
            // as movement).
            m_TClimbZ[k] = -99999.0;
            continue;
        }
        bOn = true;
        if (m_TClimbZ[k] != -99999.0 && m_TClimbZ[k] != 0.0 && Abs(P.Location.Z - m_TClimbZ[k]) > 4.0)
            m_TClimbMoveAt[ti] = Level.TimeSeconds;
        m_TClimbZ[k] = P.Location.Z;
    }
    if (bOn)
    {
        if (m_TClimbSince[ti] == 0.0)
            m_TClimbSince[ti] = Level.TimeSeconds;
        m_TClimbOffAt[ti] = 0.0;
    }
    else if (m_TClimbOffAt[ti] == 0.0)
        m_TClimbOffAt[ti] = Level.TimeSeconds;
    else if (Level.TimeSeconds - m_TClimbOffAt[ti] > 10.0)
        m_TClimbSince[ti] = 0.0;
    return bOn && Level.TimeSeconds - m_TClimbMoveAt[ti] < 5.0
        && Level.TimeSeconds - m_TClimbSince[ti] < 4.0 * default.m_fActionBudget;
}

// A pick, not while a member is on a ladder or at a door: a new order would cut the climb or the pick
// short. A member stuck in one is waited for only as long as an action may take.
function TryPick(int ti, R6RainbowTeam T)
{
    local string sAct, sRead;
    local bool bPick;

    sAct = InAction(T);
    if (sAct != "")
    {
        // A climb under way is not cut: the budget counts from its last movement (ClimbMoving caps that).
        if (m_TBlockAt[ti] == 0.0 || ClimbMoving(ti, T))
            m_TBlockAt[ti] = Level.TimeSeconds;
    }
    else
        m_TBlockAt[ti] = 0.0;
    bPick = m_TBlockAt[ti] == 0.0 || Level.TimeSeconds - m_TBlockAt[ti] >= m_fActionBudget;
    // Logged when it picks and when what it reads changes: each member's state/physics/climbing flag, the team's
    // climbing flag and the budget clock.
    sRead = sAct $ "/" $ int(T.m_bTeamIsClimbingLadder);
    if (bPick || sRead != m_sTPickRead[ti])
        log("[Search] search_trypick gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " action=" $ sAct $ " team_climbing=" $ int(T.m_bTeamIsClimbingLadder) $ " block_at=" $ m_TBlockAt[ti] $ " budget=" $ m_fActionBudget $ " pick=" $ int(bPick) $ " members=" $ MemberText(T));
    m_sTPickRead[ti] = sRead;
    if (bPick)
        Pick(ti);
}

// A member of a team (not the player) that has been in root motion or on a ladder (physics) for 3 s with no
// ladder state and no door action is stranded: a climb's start or end animation was cut by a new order, the pawn hangs where it
// was (the leader of our Gold team hung mid-ladder for 270 s, in HoldPosition, and fell out of the
// world when the player took him over). He is put on the nearer end of the nearest ladder, on his feet.
function bool DoorState(R6RainbowAI AI)
{
    return AI.IsInState('LockPickDoor') || AI.IsInState('PlaceBreachingCharge') || AI.IsInState('DetonateBreachingCharge') || AI.IsInState('OpenDoor');
}

// Where a member is put at a ladder's end node: on the end's own floor, under the node or 64 uu from it along or
// across its facing (a top node sits over the shaft's lip: the floor under it is the other end's, hundreds of uu
// below, and the node itself is the lip, where he would block the ladder's exit). The first point whose floor is
// within 100 uu below the node (40 above at most) is used; the node itself when none is.
function vector EndSpot(R6Ladder E, R6Rainbow P)
{
    local vector vFloor, vDir, vSide, vTry;
    local int i;

    vDir = vector(E.Rotation);
    vDir.Z = 0.0;
    vDir = Normal(vDir);
    vSide = vDir cross vect(0,0,1);
    for (i = 0; i < 5; i++)
    {
        vTry = E.Location;
        if (i == 1)
            vTry += 64.0 * vDir;
        else if (i == 2)
            vTry -= 64.0 * vDir;
        else if (i == 3)
            vTry += 64.0 * vSide;
        else if (i == 4)
            vTry -= 64.0 * vSide;
        if (m_CA.FloorBelow(vTry + vect(0,0,16), vFloor) && E.Location.Z - vFloor.Z < 100.0 && E.Location.Z - vFloor.Z > -40.0)
            return vFloor + vect(0,0,1) * (P.CollisionHeight + 2.0);
    }
    return E.Location;
}

// A team whose search ended in the last 30 s (the ladder watches still run for it).
function bool InGrace()
{
    local int ti;

    for (ti = 0; ti < 3; ti++)
        if (m_TOn[ti] == 0 && Watched(ti))
            return true;
    return false;
}

// The order's members only: a team searching, or one whose search ended in the last 30 s (a climb the order cut
// can be left behind by the order's end). A team the player sends up a ladder himself is not the order's to move.
function bool Watched(int ti)
{
    return m_TOn[ti] != 0 || (m_TOffAt[ti] > 0.0 && Level.TimeSeconds - m_TOffAt[ti] < 30.0);
}

// A member in a ladder state that walks to a ladder or waits at one (not the climb itself) while he hangs in
// the ladder's shaft, away from both ends, for 3 s: a climb cut short mid-ladder (by a new order) left him
// there, and the state aims him at an end he cannot walk to from the shaft (ApproachLadder's move to the end
// node fails and retries every second, for ever; our Embassy session: 4 s and more at Z 452 on the
// ladder from -81 to 609, aiming at the top). While he hangs he also holds the ladder for his team, so
// the team waits with him. He is put on the end his state aims at (the nearer end otherwise), on his feet,
// and the state goes on from there. True when the member was put back.
function bool HangWatch(int ti, int k, R6Rainbow P, R6RainbowAI AI)
{
    local R6Ladder L, E;
    local R6LadderVolume V;
    local vector vFrom, vTo, vXY;
    local int iPhys;

    E = None;
    if (AI.IsInState('ApproachLadder') || AI.IsInState('WaitToClimbLadder') || AI.IsInState('TeamClimbLadder')
        || AI.IsInState('TeamClimbStartNoLeader') || AI.IsInState('TeamClimbEndNoLeader'))
    {
        L = AI.m_TargetLadder;
        if (L == None)
            L = P.m_Ladder;
        if (L != None)
            V = R6LadderVolume(L.MyLadder);
        if (V != None && V.m_TopLadder != None && V.m_BottomLadder != None)
        {
            vXY = P.Location - L.Location;
            vXY.Z = 0.0;
            if (VSize(vXY) < 150.0 && Abs(P.Location.Z - V.m_TopLadder.Location.Z) > 120.0
                && Abs(P.Location.Z - V.m_BottomLadder.Location.Z) > 120.0)
            {
                E = L;
                if (E != V.m_TopLadder && E != V.m_BottomLadder)
                {
                    E = V.m_BottomLadder;
                    if (Abs(P.Location.Z - V.m_TopLadder.Location.Z) < Abs(P.Location.Z - V.m_BottomLadder.Location.Z))
                        E = V.m_TopLadder;
                }
            }
        }
    }
    if (E == None)
    {
        m_THangAt[k] = 0.0;
        return false;
    }
    if (m_THangAt[k] == 0.0)
    {
        m_THangAt[k] = Level.TimeSeconds;
        return false;
    }
    if (Level.TimeSeconds - m_THangAt[k] < 3.0)
        return false;
    m_THangAt[k] = 0.0;
    vFrom = P.Location;
    iPhys = int(P.Physics);
    vTo = EndSpot(E, P);
    P.bCollideWorld = true;
    if (!P.SetLocation(vTo) && !P.SetLocation(vTo + vect(0,0,24)))
    {
        log("[Search] search_hang_fix gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " pawn=" $ P.Name $ " failed=no_room to=" $ int(vTo.X) $ "," $ int(vTo.Y) $ "," $ int(vTo.Z));
        return false;
    }
    // Out of every climber list he is on: the one his approach added him to, and the one his ladder physics did.
    V.RemoveClimber(P);
    if (P.OnLadder != None && P.OnLadder != V)
        R6LadderVolume(P.OnLadder).RemoveClimber(P);
    P.m_bIsClimbingLadder = false;
    P.OnLadder = None;
    P.SetPhysics(PHYS_Walking);
    P.PlayPostRootMotionAnimation(P.m_standDefaultAnimName);
    m_iStrandFixes++;
    log("[Search] search_hang_fix gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " pawn=" $ P.Name $ " state=" $ AI.GetStateName() $ " phys_was=" $ iPhys $ " from=" $ int(vFrom.X) $ "," $ int(vFrom.Y) $ "," $ int(vFrom.Z) $ " to=" $ int(P.Location.X) $ "," $ int(P.Location.Y) $ "," $ int(P.Location.Z) $ " ladder=" $ E $ " total=" $ m_iStrandFixes);
    return true;
}

function StrandWatch()
{
    local int ti, i, k;
    local R6RainbowTeam T;
    local R6Rainbow P;
    local R6RainbowAI AI;
    local R6Ladder L, Best;
    local float d, bestD;
    local vector vFrom, vTo;

    if (Level.TimeSeconds < m_fNextStrand)
        return;
    m_fNextStrand = Level.TimeSeconds + 0.5;
    for (ti = 0; ti < 3; ti++)
    {
        T = TeamAt(ti);
        if (T == None)
            continue;
        if (!Watched(ti))
        {
            for (i = 0; i < 4; i++)
            {
                m_TRootAt[ti * 4 + i] = 0.0;
                m_THangAt[ti * 4 + i] = 0.0;
            }
            continue;
        }
        for (i = 0; i < T.m_iMemberCount && i < 4; i++)
        {
            k = ti * 4 + i;
            P = T.m_Team[i];
            AI = None;
            if (P != None)
                AI = R6RainbowAI(P.Controller);
            if (P != None && P.IsAlive() && AI != None && HangWatch(ti, k, P, AI))
                continue;
            if (P == None || !P.IsAlive() || AI == None || (P.Physics != PHYS_RootMotion && P.Physics != PHYS_Ladder)
                || (OnLadderStates(AI) && !LadderDetour(AI)) || (P.Physics == PHYS_RootMotion && DoorState(AI)))
            {
                m_TRootAt[k] = 0.0;
                continue;
            }
            if (m_TRootAt[k] == 0.0)
            {
                m_TRootAt[k] = Level.TimeSeconds;
                continue;
            }
            if (Level.TimeSeconds - m_TRootAt[k] < 3.0)
                continue;
            m_TRootAt[k] = 0.0;
            bestD = 99999999.0;
            Best = None;
            foreach AllActors(class'R6Ladder', L)
            {
                d = VSize(L.Location - P.Location);
                if (d < bestD)
                {
                    bestD = d;
                    Best = L;
                }
            }
            vFrom = P.Location;
            if (P.m_Ladder != None)
                Best = P.m_Ladder;
            vTo = P.Location;
            if (Best != None)
            {
                // The ladder's end node, on the floor below it (its height is the node's, not the pawn's).
                vTo = EndSpot(Best, P);
                P.bCollideWorld = true;
                if (!P.SetLocation(vTo) && !P.SetLocation(vTo + vect(0,0,24)))
                {
                    log("[Search] search_strand_fix gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " pawn=" $ P.Name $ " failed=no_room to=" $ int(vTo.X) $ "," $ int(vTo.Y) $ "," $ int(vTo.Z));
                    continue;
                }
                if (P.OnLadder != None)
                    R6LadderVolume(P.OnLadder).RemoveClimber(P);
            }
            P.m_bIsClimbingLadder = false;
            P.OnLadder = None;
            P.m_Ladder = None;
            P.bCollideWorld = true;
            P.SetPhysics(PHYS_Walking);
            P.PlayPostRootMotionAnimation(P.m_standDefaultAnimName);
            m_iStrandFixes++;
            log("[Search] search_strand_fix gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " pawn=" $ P.Name $ " state=" $ AI.GetStateName() $ " from=" $ int(vFrom.X) $ "," $ int(vFrom.Y) $ "," $ int(vFrom.Z) $ " to=" $ int(P.Location.X) $ "," $ int(P.Location.Y) $ "," $ int(P.Location.Z) $ " ladder=" $ Best $ " total=" $ m_iStrandFixes);
        }
    }
}

function StateLine()
{
    local int s, nCl;

    for (s = 0; s < m_SecW.Length; s++)
        if (m_SecState[s] == 1)
            nCl++;
    log("[Search] search_state teams=" $ TeamsOn() $ " sectors=" $ m_SecW.Length $ " cleared=" $ nCl $ " hot=" $ HotCount() $ " left=" $ TerrosLeft() $ " stalls=" $ m_iStalls $ " pass=" $ m_iPass $ " samples=" $ m_iSampleN $ " sample_ms=" $ m_iSampleMs $ " sample_max_ms=" $ m_iSampleMax);
}

function Timer()
{
    local int ti, left;

    // Nobody to answer to (after a level reset, until the next order rebinds the manager).
    if (m_CA == None || m_PC == None)
    {
        SetTimer(0.0, false);
        return;
    }
    if (Building())
    {
        BuildStep();
        return;
    }
    if (m_bOrderPending)
    {
        Launch();
        return;
    }

    if (TeamsOn() == 0)
    {
        // A member the order's last cut left on a ladder is still the order's for 30 s after its end.
        if (InGrace())
        {
            if (m_iLadderTest != 0)
                class'SmartTargetSearchTest'.static.LadderTick(self);
            StrandWatch();
        }
        if (Level.TimeSeconds >= m_fNextSecond)
        {
            m_fNextSecond = Level.TimeSeconds + 1.0;
            if (m_bBuilt && m_iLastLeft >= 0)
            {
                StateLine();
                m_iLastLeft = -1;
            }
        }
        return;
    }
    Sample();
    left = TerrosLeft();
    for (ti = 0; ti < 3; ti++)
        if (m_TOn[ti] != 0 && left > 0)
            Tick1(ti);
    if (Level.TimeSeconds < m_fNextSecond)
        return;
    m_fNextSecond = Level.TimeSeconds + 1.0;
    if (left == 0)
    {
        for (ti = 0; ti < 3; ti++)
            if (m_TOn[ti] != 0)
                EndTeam(ti, "done");
        StateLine();
        return;
    }
    if (left != m_iLastLeft)
    {
        m_iLastLeft = left;
        Say("Search: " $ left $ " left");
    }
    StateLine();
    if (TeamsOn() == 0)
    {
        // the last state line shows teams=0 so the launcher drops its overlay line
        m_iLastLeft = -1;
        StateLine();
    }
}

defaultproperties
{
    bHidden=True
    RemoteRole=ROLE_None
    OmniscientLast=1
    HintMode=0
    HintAfter=120.0
    SectorRadius=700.0
    FloorHeight=200.0
    ClearedFraction=0.85
    m_iLastLeft=-1
    m_fActionBudget=45.0
}
