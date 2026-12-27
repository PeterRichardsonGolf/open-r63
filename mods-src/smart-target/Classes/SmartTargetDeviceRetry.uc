//=============================================================================
// SmartTargetDeviceRetry: a second try for a teammate's order on a device (plant, defuse, collect intel).
//
// The stock order (R6RainbowTeam.TeamActionRequest and its rose twin) sends the man to a point 80 units behind the
// device, at the device's own height, and R6RainbowAI.TeamMoveTo gives up when that point has no path. A laptop that a
// mission puts on a table fails that way: the point is over the table top, though the floor in front is free.
//
// The voice guard hands the refusal here (Refused). On the next tick, because ActionCompleted clears the team's order
// right after the voice, the same man gets the same order with a spot he can reach (PickSpot). One retry for each
// refusal: when no spot fits, or the second try fails too, the game's "can't do that" plays.
//=============================================================================
class SmartTargetDeviceRetry extends Object;

const ACTION_BOMB = 4096;      // R6RainbowTeam.m_iTeamAction: disarm a bomb
const ACTION_DEVICE = 8192;    // R6RainbowTeam.m_iTeamAction: use a device
const EYE_HEIGHT = 60.0;       // a standing man's eyes over his centre
const SEEN_WITHIN = 48.0;      // a sight line that ends this close to the device has reached it (it may hit its own mesh)

var SmartTargetCA CA;
var R6Rainbow  m_Man;          // who gets the retry
var R6IOObject m_Device;
var int        m_iAction;
var vector     m_vSpot;        // his centre at the spot
var bool       m_bPending;     // sent on the next Tick
var bool       m_bTrying;      // the retry is running

function Clear()
{
    m_Man = None;
    m_Device = None;
    m_bPending = false;
    m_bTrying = false;
}

// The team's lead refused an order. True when a retry will go out (the guard then keeps quiet).
function bool Refused(SmartTargetCA C, R6Pawn P)
{
    local R6RainbowTeam T;
    local R6RainbowAI AI;
    local int iAction;
    local bool bSecond;

    CA = C;
    if (CA == None || CA.m_Player == None || R6Rainbow(P) == None)
        return false;
    T = CA.m_Player.m_TeamManager;
    AI = R6RainbowAI(P.Controller);
    if (T == None || AI == None)
        return false;
    bSecond = m_bTrying && T.m_vActionLocation == m_vSpot;
    Clear();
    iAction = T.m_iTeamAction & (ACTION_BOMB | ACTION_DEVICE);
    if (bSecond || iAction == 0 || R6IOObject(AI.m_ActionTarget) == None || !R6IOObject(AI.m_ActionTarget).m_bIsActivated)
        return false;
    m_Device = R6IOObject(AI.m_ActionTarget);
    if (!PickSpot(AI, m_Device, m_vSpot))
    {
        log("[SmartTarget] device order: no spot to reach" @ m_Device);
        Clear();
        return false;
    }
    m_Man = R6Rainbow(P);
    m_iAction = iAction;
    m_bPending = true;
    return true;
}

// The nearest place around the device where the man can stand, get to, and see the device from.
function bool PickSpot(R6RainbowAI AI, R6IOObject D, out vector vBest)
{
    local int i, k;
    local rotator R;
    local vector vTop, vFloor;
    local float fD, fBest;
    local bool bFound;

    for (k = 0; k < 3 && !bFound; k++)
    {
        for (i = 0; i < 8; i++)
        {
            R.Yaw = D.Rotation.Yaw + i * 8192;
            vTop = D.Location + vector(R) * (60 + 25 * k);
            if (!CA.FloorBelow(vTop, vFloor))
                continue;
            vFloor.Z += AI.Pawn.CollisionHeight + 1.0;
            fD = VSize(vFloor - AI.Pawn.Location);
            if (bFound && fD >= fBest)
                continue;
            if (!SeesDevice(AI.Pawn, vFloor, D))
                continue;
            if (!AI.pointReachable(vFloor) && AI.FindPathTo(vFloor) == None)
                continue;
            fBest = fD;
            vBest = vFloor;
            bFound = true;
        }
    }
    return bFound;
}

function bool SeesDevice(Pawn P, vector vSpot, R6IOObject D)
{
    local vector vHit, vNorm;

    if (P.Trace(vHit, vNorm, D.Location, vSpot + vect(0,0,1) * EYE_HEIGHT, false) == None)
        return true;
    return VSize(vHit - D.Location) <= SEEN_WITHIN;
}

function Tick()
{
    local R6RainbowTeam T;
    local R6RainbowAI AI;
    local int i;

    if (!m_bPending && !m_bTrying)
        return;
    if (CA.m_Player == None || CA.m_Player.m_TeamManager == None)
    {
        Clear();
        return;
    }
    T = CA.m_Player.m_TeamManager;
    if (m_bTrying)
    {
        if (T.m_vActionLocation != m_vSpot || (T.m_iTeamAction & m_iAction) == 0)
            Clear();
        return;
    }
    m_bPending = false;
    // A new order, a death or a change of lead in between: the old order is over.
    if (m_Man == None || !m_Man.IsAlive() || T.m_iMemberCount < 2 || T.m_Team[1] != m_Man || T.m_iTeamAction != 0
        || m_Device == None || !m_Device.m_bIsActivated)
    {
        Clear();
        return;
    }
    AI = R6RainbowAI(m_Man.Controller);
    if (AI == None)
    {
        Clear();
        return;
    }
    // The tail of R6RainbowTeam.MoveTeamTo, without its voices: they played when the order went out.
    T.TeamIsSeparatedFromLead(true);
    T.m_bTeamIsHoldingPosition = false;
    T.m_iTeamAction = m_iAction;
    T.m_vActionLocation = m_vSpot;
    AI.m_ActionTarget = m_Device;
    AI.GotoState('TeamMoveTo');
    for (i = 2; i < T.m_iMemberCount; i++)
        T.m_Team[i].Controller.GotoState('FollowLeader');
    m_bTrying = true;
    log("[SmartTarget] device order: retry at" @ m_vSpot @ "for" @ m_Device @ "by" @ m_Man);
}

defaultproperties
{
}
