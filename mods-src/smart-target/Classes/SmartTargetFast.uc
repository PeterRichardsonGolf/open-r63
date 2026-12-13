//=============================================================================
// SmartTargetFast: the Fast token of an order. A Fast order is fast from the
// moment it is given until it really ends, so the order carries one token per team. The token is made BEFORE the
// order is dispatched (Begin) and ends at the order's real end (End): the breach runner's Finish, the team going
// idle after it moved (Watch), a newer order, the player taking the team, the team's death, the mission's end.
//
// The pace itself is ECTFixAI's (mods-src/ect-fix): this class pushes the token's generation into each living
// member's controller (property m_iFastGen), where the movement setter reads it, and reads the controller's
// counters back (m_iFastPromoted, m_iFastEx*) for the end line. A controller without that property (the stock
// Rainbow controller) is logged once per token as unsupported and the order is a normal one.
//=============================================================================
class SmartTargetFast extends Object;

const IDLE_FOR = 1.0;        // seconds idle (team idle, nobody moving) after it was busy: the order is over
const NEVER_BUSY = 4.0;      // seconds without the team ever leaving idle: a refused or lost order's token is dropped

var SmartTargetCA CA;
var int    m_iNext;          // the last generation given
var int    m_iGen[3];        // per team slot: 0 none
var int    m_eState[3];      // 0 none, 1 pending (queued on Zulu), 2 active
var string m_sRoute[3];
var float  m_fStart[3];
var float  m_fIdleAt[3];     // when the team went idle (0: not idle)
var int    m_iBusy[3];       // the team has moved or left its idle states since the order (or the Zulu go)
var int    m_iHand[3];       // the breach runner is done: the stock Clear that follows ends it by the team's state
var int    m_iZulu[3];
var int    m_iWarned[3];
var float  m_fSlowLog[3];
var int    m_iSeenZ[3];      // the Zulu wait was seen
var int    m_iLead[3];       // whether a player led the team when the token was made (a change is a team switch)
var float  m_fBegin[3];      // the first start (secs in the end line)
var int    m_iMove[12];      // slot * 4 + member: samples moving (they pick the lead), of those the Fast-leg ones
var int    m_iFast[12];      // (not exempt: they make the run share), and of those running
var int    m_iRun[12];
var int    m_iBase[18];      // slot * 6 + k: the controllers' counters at the start

static function string CounterName(int k)
{
    switch (k)
    {
        case 0: return "m_iFastPromoted";
        case 1: return "m_iFastExLadder";
        case 2: return "m_iFastExWounded";
        case 3: return "m_iFastExAction";
        case 4: return "m_iFastExAiming";
    }
    return "m_iFastExProne";
}

function bool Live(int iSlot)
{
    return m_iGen[iSlot] != 0;
}

function int GenOf(int iSlot)
{
    return m_iGen[iSlot];
}

function string StateName(int iSlot)
{
    if (m_eState[iSlot] == 1)
        return "pending";
    if (m_eState[iSlot] == 2)
        return "active";
    return "none";
}

function float Now()
{
    return CA.m_Player.Level.TimeSeconds;
}

function R6RainbowAI AIOf(R6RainbowTeam T, int i)
{
    if (T.m_Team[i] == None || T.m_Team[i].m_bIsPlayer || !T.m_Team[i].IsAlive())
        return None;
    return R6RainbowAI(T.m_Team[i].Controller);
}

// The sum over the team's controllers of counter k.
function int Sum(R6RainbowTeam T, int k)
{
    local int i, n;
    local R6RainbowAI AI;

    for (i = 0; i < T.m_iMemberCount && i < 4; i++)
    {
        AI = AIOf(T, i);
        if (AI != None)
            n += int(AI.GetPropertyText(CounterName(k)));
    }
    return n;
}

// Gives every living member's controller the generation g (0 clears it). Returns false when a controller has no
// m_iFastGen (not ECTFixAI): logged once per token.
function bool Push(R6RainbowTeam T, int iSlot, int g)
{
    local int i;
    local R6RainbowAI AI;
    local bool bOk;

    bOk = true;
    for (i = 0; i < T.m_iMemberCount && i < 4; i++)
    {
        AI = AIOf(T, i);
        if (AI == None)
            continue;
        if (AI.GetPropertyText("m_iFastGen") == "")
        {
            bOk = false;
            if (m_iWarned[iSlot] == 0 && g != 0)
            {
                m_iWarned[iSlot] = 1;
                log("[Fast] unsupported controller=" $ AI.Class.Name);
            }
            continue;
        }
        if (int(AI.GetPropertyText("m_iFastGen")) != g)
            AI.SetPropertyText("m_iFastGen", string(g));
    }
    return bOk;
}

// A new token for team T, made before its order is dispatched. A token the team already has ends first.
function Begin(R6RainbowTeam T, string sRoute, bool bZulu)
{
    local int iSlot, i, k;

    if (T == None || CA == None || CA.m_Player == None)
        return;
    iSlot = CA.TeamSlot(T);
    if (m_iGen[iSlot] != 0)
        End(iSlot, "new_order");
    m_iNext++;
    m_iGen[iSlot] = m_iNext;
    m_sRoute[iSlot] = sRoute;
    m_iZulu[iSlot] = 0;
    if (bZulu)
        m_iZulu[iSlot] = 1;
    m_eState[iSlot] = 2;
    if (bZulu)
        m_eState[iSlot] = 1;
    m_fStart[iSlot] = Now();
    m_fBegin[iSlot] = m_fStart[iSlot];
    m_fIdleAt[iSlot] = 0.0;
    m_iBusy[iSlot] = 0;
    m_iHand[iSlot] = 0;
    m_iWarned[iSlot] = 0;
    m_iLead[iSlot] = 0;
    m_iSeenZ[iSlot] = 0;
    if (T.m_bLeaderIsAPlayer)
        m_iLead[iSlot] = 1;
    for (i = 0; i < 4; i++)
    {
        m_iMove[iSlot * 4 + i] = 0;
        m_iFast[iSlot * 4 + i] = 0;
        m_iRun[iSlot * 4 + i] = 0;
    }
    for (k = 0; k < 6; k++)
        m_iBase[iSlot * 6 + k] = Sum(T, k);
    Push(T, iSlot, m_iGen[iSlot]);
    log("[Fast] token team=" $ T.m_iRainbowTeamName @ "gen=" $ m_iGen[iSlot] @ "route=" $ sRoute @ "state=" $ StateName(iSlot));
}

function End(int iSlot, string sWhy)
{
    local R6RainbowTeam T;
    local int i, iLead, k, a[6];
    local float fShare;
    local string sEx, sLead;

    if (m_iGen[iSlot] == 0)
        return;
    T = class'SmartTargetTeamOrders'.static.TeamAt(CA, iSlot);
    sLead = "none";
    iLead = -1;
    for (i = 0; i < 4; i++)
        if (m_iMove[iSlot * 4 + i] > 0 && (iLead < 0 || m_iMove[iSlot * 4 + i] > m_iMove[iSlot * 4 + iLead]))
            iLead = i;
    // The lead is picked by all his moving samples (R11: an exempt-heavy carrier stays the lead); his run share is over
    // his Fast-leg samples only (R10; none: the share stays 0, lead_fast=0 says why).
    if (iLead >= 0)
    {
        if (T != None && T.m_Team[iLead] != None)
            sLead = string(T.m_Team[iLead].Name);
        if (m_iFast[iSlot * 4 + iLead] > 0)
            fShare = float(m_iRun[iSlot * 4 + iLead]) / float(m_iFast[iSlot * 4 + iLead]);
    }
    if (T != None)
    {
        for (k = 0; k < 6; k++)
            a[k] = Sum(T, k) - m_iBase[iSlot * 6 + k];
        Push(T, iSlot, 0);
    }
    sEx = "ladder:" $ a[1] $ ",wounded:" $ a[2] $ ",action:" $ a[3] $ ",aiming:" $ a[4] $ ",prone:" $ a[5];
    log("[Fast] end team=" $ iSlot @ "gen=" $ m_iGen[iSlot] @ "why=" $ sWhy @ "route=" $ m_sRoute[iSlot] @ "promoted=" $ a[0]
        @ "exempt=" $ sEx @ "run_share=" $ class'SmartTargetDoorKit'.static.Secs(fShare) @ "lead=" $ sLead @ "lead_moving=" $ m_iMove[iSlot * 4 + Max(iLead, 0)]
        @ "lead_fast=" $ m_iFast[iSlot * 4 + Max(iLead, 0)]
        @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fBegin[iSlot]));
    m_iGen[iSlot] = 0;
    m_eState[iSlot] = 0;
}

// An order dispatched by a route that makes no token: the team's token ends, unless it was made this very instant (it
// is that order's own).
function Drop(R6RainbowTeam T)
{
    if (T != None && CA != None)
        DropSlot(CA.TeamSlot(T));
}

function DropSlot(int iSlot)
{
    if (m_iGen[iSlot] != 0 && m_fBegin[iSlot] != Now())
        End(iSlot, "new_order");
}

function EndTeam(R6RainbowTeam T, string sWhy)
{
    if (T != None && CA != None)
        End(CA.TeamSlot(T), sWhy);
}

function EndAll(string sWhy)
{
    local int i;

    for (i = 0; i < 3; i++)
        End(i, sWhy);
}

// The breach runner finished: a breach that went in (or the door opened) is followed by the stock Clear, so the
// token then ends by the team's state; any other outcome ends it now.
function OrderOver(R6RainbowTeam T, string sOutcome)
{
    local int iSlot;

    if (T == None || CA == None)
        return;
    iSlot = CA.TeamSlot(T);
    if (m_iGen[iSlot] == 0 || m_sRoute[iSlot] != "breach")
        return;
    // The new order's own start cancels the team's old runner, in the same instant: that is not this token's end.
    if (Left(sOutcome, 9) == "cancelled" && m_fBegin[iSlot] == Now())
        return;
    if (sOutcome == "entered" || sOutcome == "breached")
    {
        m_iHand[iSlot] = 1;
        m_fStart[iSlot] = Now();
        m_iBusy[iSlot] = 0;
        m_fIdleAt[iSlot] = 0.0;
        return;
    }
    End(iSlot, "finish");
}

static function bool IdleState(int s)
{
    return s == 0 || s == 1 || s == 2 || s == 4 || s == 19;
}

// Once a frame: keeps the controllers' generation, samples the lead's pace, ends tokens whose order is over.
function Tick()
{
    local int iSlot, i, iLive;
    local R6RainbowTeam T;
    local R6Rainbow R;
    local R6RainbowAI AI;
    local vector V;
    local float fNow, f;
    local bool bMoving, bIdle;

    if (CA == None || CA.m_Player == None || CA.m_Player.Level == None)
        return;
    fNow = Now();
    for (iSlot = 0; iSlot < 3; iSlot++)
    {
        if (m_iGen[iSlot] == 0)
            continue;
        T = class'SmartTargetTeamOrders'.static.TeamAt(CA, iSlot);
        iLive = 0;
        if (T != None)
            for (i = 0; i < T.m_iMemberCount && i < 4; i++)
                if (T.m_Team[i] != None && T.m_Team[i].IsAlive())
                    iLive++;
        if (T == None || iLive == 0)
        {
            End(iSlot, "dead");
            continue;
        }
        if (T.m_bLeaderIsAPlayer != (m_iLead[iSlot] != 0))
        {
            End(iSlot, "team_switch");
            continue;
        }
        Push(T, iSlot, m_iGen[iSlot]);
        bMoving = false;
        for (i = 0; i < T.m_iMemberCount && i < 4; i++)
        {
            R = T.m_Team[i];
            AI = AIOf(T, i);
            if (AI == None)
                continue;
            V = R.Velocity;
            V.Z = 0.0;
            f = VSize(V);
            if (f > 30.0)
            {
                bMoving = true;
                m_iMove[iSlot * 4 + i]++;
                // Every moving sample picks the lead, but the run share counts only the Fast
                // legs: a sample while the member's move is exempt (the controller's m_iFastExNow: ladder, wounded, an
                // action such as the charge placement, aiming, prone) is not a Fast-leg sample.
                if (int(AI.GetPropertyText("m_iFastExNow")) != 0)
                    continue;
                m_iFast[iSlot * 4 + i]++;
                if (!R.bIsWalking)
                    m_iRun[iSlot * 4 + i]++;
                else if (fNow - m_fSlowLog[iSlot] >= 1.0)
                {
                    // A member that walks under a token (a pace the hook did not see, or an exemption): why, at most once a second.
                    m_fSlowLog[iSlot] = fNow;
                    log("[Fast] walking team=" $ iSlot @ "gen=" $ m_iGen[iSlot] @ "pawn=" $ R.Name @ "state=" $ AI.GetStateName() @ "pace=" $ int(R.m_eMovementPace)
                        @ "health=" $ int(R.m_eHealth) @ "controller=" $ AI.Class.Name @ "gen_on_ai=" $ AI.GetPropertyText("m_iFastGen")
                        @ "team_state=" $ int(T.m_eTeamState) @ "anim=" $ R.m_bPlayingComAnimation @ "device=" $ R.m_bInteractingWithDevice
                        @ "reload=" $ R.m_bReloadingWeapon @ "change=" $ R.m_bChangingWeapon @ "aim=" $ AI.m_bAimingWeaponAtEnemy @ "firing=" $ R.m_bIsFiringState
                        @ "ladder=" $ R.m_bIsClimbingLadder);
                }
            }
        }
        // A breach order's runner ends it (OrderOver), until it hands over to the stock Clear. Checked before the
        // Zulu wait: a refused or cancelled order must not leave a pending token.
        if (m_sRoute[iSlot] == "breach" && m_iHand[iSlot] == 0)
        {
            if (CA.m_Breach[iSlot] == None || !CA.m_Breach[iSlot].Active())
            {
                End(iSlot, "finish");
                continue;
            }
        }
        // Queued on Zulu: pending until the go code (the flag seen set, then cleared). The team may move before it
        // waits (a breach walks to the door first): that is still the Fast order, promoted. The wait is a hold, and
        // no timer runs in it.
        if (m_iZulu[iSlot] != 0 && m_eState[iSlot] == 1)
        {
            if (T.m_bCAWaitingForZuluGoCode)
            {
                m_iSeenZ[iSlot] = 1;
                m_fStart[iSlot] = fNow;
                continue;
            }
            if (m_iSeenZ[iSlot] != 0)
            {
                m_eState[iSlot] = 2;
                m_fStart[iSlot] = fNow;
                m_iBusy[iSlot] = 0;
                log("[Fast] go team=" $ iSlot @ "gen=" $ m_iGen[iSlot] @ "state=active");
            }
            else
                continue;
        }
        if (m_sRoute[iSlot] == "breach" && m_iHand[iSlot] == 0)
            continue;
        bIdle = IdleState(int(T.m_eTeamState)) && !bMoving;
        if (!bIdle)
        {
            m_iBusy[iSlot] = 1;
            m_fIdleAt[iSlot] = 0.0;
        }
        else if (m_iBusy[iSlot] != 0)
        {
            if (m_fIdleAt[iSlot] == 0.0)
                m_fIdleAt[iSlot] = fNow;
            else if (fNow - m_fIdleAt[iSlot] >= IDLE_FOR)
                End(iSlot, "finish");
        }
        else if (fNow - m_fStart[iSlot] > NEVER_BUSY)
            End(iSlot, "finish");
    }
}
