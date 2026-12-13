//=============================================================================
// SmartTargetProbe: test scaffolding. A timer of its own for SearchLadder_EX's team probe, which has to
// go on logging after every search has ended (the Search order's own timer idles then). Spawned only by
// that command; nothing in a normal game makes one.
//=============================================================================
class SmartTargetProbe extends Info;

var SmartTargetSearch m_Search;
var bool  m_bOrderMode;   // the order-on-climb mode was armed
var int   m_iSpent;       // 0 not yet, 1 the action budget is spent (restored at m_fRestoreAt), 2 done
var float m_fRestoreAt;
var float m_fBudget;
var float m_fClimbSince;
var R6Rainbow m_Climber;
var bool  m_bHangMode;    // the order-on-climb-and-hang mode was armed
var int   m_iHangs;       // climbers hung so far (one)
var R6Rainbow m_Hung;     // the last one hung (not hung twice)
var int   m_iTopClears;   // top-of-ladder approachers whose potential climb was cleared so far (one)
var int   m_iDetours;     // team climbs sent through 1.60's path-finding detour so far (one)

function Start(SmartTargetSearch S)
{
    m_Search = S;
    SetTimer(0.5, true);
}

event Timer()
{
    if (m_Search == None)
        return;
    class'SmartTargetSearchTest'.static.TeamProbe(m_Search);
    // The order-on-climb mode waits for a climb before any search runs (the order's own tick would not call it).
    if (m_Search.m_iLadderTest == 7 || m_Search.m_iLadderTest == 8)
    {
        m_bOrderMode = true;
        m_bHangMode = m_Search.m_iLadderTest == 8;
        class'SmartTargetSearchTest'.static.LadderTick(m_Search);
    }
    else if (m_bHangMode)
        ForceHang();
    else if (m_bOrderMode)
    {
        SpendBudget();
        ForceClimbDetour();
    }
}

// Every frame (the step onto the ladder follows the approach's last move within a frame or two): the top-of-ladder
// stall set up once in the order-on-climb mode.
event Tick(float Dt)
{
    if (m_Search != None && m_bOrderMode && !m_bHangMode && m_iTopClears < 1)
        ClearTopPotential();
}

// Once, in the order-on-climb mode: the top-of-ladder stall as the runs met it. A member making
// his approach's last move, to the step-on spot of a ladder's top end (ApproachLadder aimed at the top node, walking,
// his destination the spot 50 uu out from the node along its facing, and nearly there), is put on the spot at rest
// with no potential climb: a pawn that left the ladder's volume and walked back in has none (the volume's leave
// clears it; walking in with his back to the wall does not set it; the node's touch, which does, came before and
// does not come again while he stands on the spot, still touching the node). 1.60's approach then waits there for
// ever. At rest, so no further move of his can carry him off the node and back (which gives the climb back by a
// new touch). Logged for the test.
function ClearTopPotential()
{
    local int ti, i;
    local R6RainbowTeam T;
    local R6Rainbow P;
    local R6RainbowAI AI;
    local vector vSpot, D;

    for (ti = 0; ti < 3; ti++)
    {
        T = m_Search.TeamAt(ti);
        if (T == None || T.m_bLeaderIsAPlayer)
            continue;
        for (i = 0; i < T.m_iMemberCount; i++)
        {
            P = T.m_Team[i];
            AI = None;
            if (P != None)
                AI = R6RainbowAI(P.Controller);
            if (P == None || !P.IsAlive() || AI == None || !AI.IsInState('ApproachLadder') || AI.m_TargetLadder == None
                || !AI.m_TargetLadder.m_bIsTopOfLadder || P.Physics != PHYS_Walking || P.m_bIsClimbingLadder)
                continue;
            vSpot = AI.m_TargetLadder.Location + 50.0 * vector(AI.m_TargetLadder.Rotation);
            vSpot.Z = P.Location.Z;
            D = AI.Destination - vSpot;
            D.Z = 0;
            if (VSize(D) > 1.0)
                continue;
            D = P.Location - vSpot;
            D.Z = 0;
            if (VSize(D) > 30.0)
                continue;
            m_iTopClears++;
            P.SetLocation(vSpot);
            P.Velocity = vect(0,0,0);
            P.Acceleration = vect(0,0,0);
            P.m_potentialActionActor = None;
            log("[SearchTest] ladder top potential cleared gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " pawn=" $ P.Name $ " at=" $ int(P.Location.X) $ "," $ int(P.Location.Y) $ "," $ int(P.Location.Z) $ " ladder=" $ AI.m_TargetLadder);
            return;
        }
    }
}

// Once, in the order-on-climb mode: while the searching team climbs (its climbing flag set, the leader waiting for
// it in WaitForTeam) and nobody is on the ladder itself, every member waiting for his turn (TeamClimbLadder) takes
// 1.60's own path-finding detour (FindPathToTargetLocation to the ladder's end on his side: FindPathToTarget, then
// back to TeamClimbLadder), as 1.60's team climb does when that end is not directly reachable. For that moment no
// member is in a ladder state, though the team is still climbing. Logged for the test.
function ForceClimbDetour()
{
    local int ti, i, nWait;
    local R6RainbowTeam T;
    local R6Rainbow P;
    local R6RainbowAI AI;
    local R6LadderVolume V;
    local R6Ladder E;
    local string sWho;

    if (m_iDetours >= 1)
        return;
    for (ti = 0; ti < 3; ti++)
    {
        T = m_Search.TeamAt(ti);
        if (T == None || m_Search.m_TOn[ti] == 0 || !T.m_bTeamIsClimbingLadder || T.m_TeamLadder == None
            || T.m_TeamLeader == None || T.m_TeamLeader.Controller == None || !T.m_TeamLeader.Controller.IsInState('WaitForTeam'))
            continue;
        V = R6LadderVolume(T.m_TeamLadder.MyLadder);
        if (V == None)
            continue;
        nWait = 0;
        for (i = 0; i < T.m_iMemberCount; i++)
        {
            P = T.m_Team[i];
            if (P == None || !P.IsAlive() || P == T.m_TeamLeader)
                continue;
            AI = R6RainbowAI(P.Controller);
            if (AI == None)
                continue;
            if (P.Physics == PHYS_Ladder || P.m_bIsClimbingLadder || (m_Search.OnLadderStates(AI) && !AI.IsInState('TeamClimbLadder')))
            {
                nWait = -1;
                break;
            }
            if (AI.IsInState('TeamClimbLadder') && Abs(P.Location.Z - T.m_TeamLeader.Location.Z) > 80)
                nWait++;
        }
        if (nWait <= 0)
            continue;
        m_iDetours++;
        for (i = 0; i < T.m_iMemberCount; i++)
        {
            P = T.m_Team[i];
            if (P == None || !P.IsAlive() || P == T.m_TeamLeader)
                continue;
            AI = R6RainbowAI(P.Controller);
            if (AI == None || !AI.IsInState('TeamClimbLadder'))
                continue;
            // As 1.60 takes the detour: one member, whose climb is still ahead of him (not on his leader's side
            // yet), to the ladder end on his own side. A member who already climbed waits on the leader's side; a
            // detour sent him to the shaft's mouth, on the head of the next man coming up.
            if (Abs(P.Location.Z - T.m_TeamLeader.Location.Z) <= 80)
                continue;
            E = V.m_BottomLadder;
            if (P.Location.Z > V.Location.Z)
                E = V.m_TopLadder;
            AI.FindPathToTargetLocation(E.Location, E);
            sWho = sWho $ P.Name $ ",";
            break;
        }
        log("[SearchTest] ladder climb detour forced gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " members=" $ sWho $ " team_climbing=" $ int(T.m_bTeamIsClimbingLadder));
        return;
    }
}

// A searching team's member 2.5 s into a climb and away from both ends is hung in the shaft: no physics (he stays
// where he is), sent to ApproachLadder aimed at the top end, as a climb cut mid-ladder leaves him; then every
// search is stopped at once (the order's last cut: the hang is the order's to fix after its end too). Logged with
// the end he aims at, for the test to compare with where the order puts him.
function ForceHang()
{
    local int ti, i;
    local R6RainbowTeam T;
    local R6Rainbow P;
    local R6RainbowAI AI;
    local R6LadderVolume V;
    local R6Ladder E;

    if (m_iHangs >= 1)
        return;
    for (ti = 0; ti < 3; ti++)
    {
        T = m_Search.TeamAt(ti);
        if (T == None || m_Search.m_TOn[ti] == 0)
            continue;
        for (i = 0; i < T.m_iMemberCount; i++)
        {
            P = T.m_Team[i];
            AI = None;
            if (P != None)
                AI = R6RainbowAI(P.Controller);
            if (P == None || !P.IsAlive() || AI == None || P == m_Hung || P.Physics != PHYS_Ladder
                || !AI.IsInState('BeginClimbingLadder') || R6LadderVolume(P.OnLadder) == None)
            {
                if (P == m_Climber)
                    m_Climber = None;
                continue;
            }
            if (m_Climber != P)
            {
                m_Climber = P;
                m_fClimbSince = Level.TimeSeconds;
                continue;
            }
            V = R6LadderVolume(P.OnLadder);
            if (Level.TimeSeconds - m_fClimbSince < 2.5 || Abs(P.Location.Z - V.m_TopLadder.Location.Z) < 150.0
                || Abs(P.Location.Z - V.m_BottomLadder.Location.Z) < 150.0)
                continue;
            E = V.m_TopLadder;
            m_iHangs++;
            m_Hung = P;
            m_Climber = None;
            P.SetPhysics(PHYS_None);
            P.Velocity = vect(0,0,0);
            P.Acceleration = vect(0,0,0);
            AI.MoveTarget = E;
            AI.GotoState('ApproachLadder');
            log("[SearchTest] ladder hang forced gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " pawn=" $ P.Name $ " at=" $ int(P.Location.X) $ "," $ int(P.Location.Y) $ "," $ int(P.Location.Z) $ " aim=" $ E $ " end=" $ int(E.Location.X) $ "," $ int(E.Location.Y) $ "," $ int(E.Location.Z));
            class'SmartTargetCmds'.static.SearchStop(m_Search.m_CA);
            log("[SearchTest] ladder search stopped gt=" $ Level.TimeSeconds $ " teams_on=" $ m_Search.TeamsOn());
            return;
        }
    }
}

// After the order: the moment a member of the searching team is well into his climb (2.5 s on the ladder), the
// order's action budget runs out (it is set to 0.5 s for 2 s, then back): what happens when a team of four climbs
// a long ladder for longer than the budget, at a moment the test chooses instead of one the ladder's length does.
function SpendBudget()
{
    local int ti, i;
    local R6RainbowTeam T;
    local R6Rainbow P;

    if (m_iSpent == 1)
    {
        if (Level.TimeSeconds >= m_fRestoreAt)
        {
            m_Search.m_fActionBudget = m_fBudget;
            m_iSpent = 2;
            log("[SearchTest] ladder budget back gt=" $ Level.TimeSeconds $ " budget=" $ m_fBudget);
        }
        return;
    }
    if (m_iSpent != 0)
        return;
    for (ti = 0; ti < 3; ti++)
    {
        T = m_Search.TeamAt(ti);
        if (T == None || m_Search.m_TOn[ti] == 0)
            continue;
        for (i = 0; i < T.m_iMemberCount; i++)
        {
            P = T.m_Team[i];
            if (P == None || !P.IsAlive() || P.Controller == None || P.Physics != PHYS_Ladder || !P.Controller.IsInState('BeginClimbingLadder'))
            {
                if (P == m_Climber)
                    m_Climber = None;
                continue;
            }
            if (m_Climber != P)
            {
                m_Climber = P;
                m_fClimbSince = Level.TimeSeconds;
                continue;
            }
            if (Level.TimeSeconds - m_fClimbSince < 2.5)
                continue;
            m_fBudget = m_Search.m_fActionBudget;
            m_Search.m_fActionBudget = 0.5;
            m_fRestoreAt = Level.TimeSeconds + 2.0;
            m_iSpent = 1;
            log("[SearchTest] ladder budget spent gt=" $ Level.TimeSeconds $ " team=" $ (ti + 1) $ " while " $ P.Name $ " climbs at z=" $ int(P.Location.Z));
            return;
        }
    }
}

defaultproperties
{
    bHidden=True
    RemoteRole=ROLE_None
}
