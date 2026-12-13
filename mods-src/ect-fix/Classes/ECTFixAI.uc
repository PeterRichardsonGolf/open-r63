//=============================================================================
// ECTFixAI: companion patch for Elite Counter-Terror's squad AI (our own code, written from
// the behaviour read in ECT 2.074 and the 1.60 R6 scripts; nothing of ECT is copied).
//
// It extends ECTPerformance.ECTOptimizedAI and is put in place by the launcher, which points
// the active .mod's m_DefaultRainbowAI at it. Every change is a small override that falls back
// to ECT's own code, and each has a switch in ECTFix.ini (bEnabled turns the lot off).
//
//  0. Telemetry only (bHitLog, bPathLog, bSquadLog): who hit an operator, how long each follower path
//     search took, and for fSquadWindow seconds after a team's leader goes down what each living member
//     is doing (state, Enemy, whether it sees the killer, fire, clip).
//  1. Ladder wait on empty escort slots. After a team has climbed, ECT's WaitForTeam asks, for
//     each of the last member's four escort slots, whether the hostage and the operator are on
//     the same end of the ladder. An empty slot is None and reads as height 0, so on a ladder
//     above 0 (operator at the bottom) or below 0 (at the top) the answer is "same end" for the
//     empty slot and the team waits for ever. An empty slot never holds the team here.
//  2. Watchdog for WaitForTeam: no progress (no operator or escorted hostage on a ladder, nobody
//     approaching it, nobody moving) and no go code pending for fTeamWaitLimit seconds of IDLE
//     time, over at least iIdleSamples samples in a row, ends the wait the way ECT's own exit
//     does (log line "[ECTFix] watchdog"). Time spent while the team is making progress never counts.
//  3. A follower that has not moved for fStuckWindow seconds, far from its pace member, with
//     no path to it (the "insufficient pathnodes" loop) is put back after iStuckLimit tries:
//     moved to a checked spot beside the pace member (floor under it, clear line to the pace
//     member, room for the pawn, no door leaf) when no player can see it; with no such spot, or
//     when seen, sent back through FollowLeader without moving. A door opening or closing near
//     either pawn, or a ladder in use, is a legitimate wait and clears the count. The path
//     searches are staggered (one per frame, by pawn) and logged with a begin and an end line.
//  4. A climbing flag left set on a pawn that is not on a ladder (an interrupted climb) is
//     cleared, as followers wait for ever on a pace member that "is climbing".
//  5. Combat on a ladder: an operator that sees or is hit by an enemy while on a ladder (flag,
//     ladder physics, OnLadder or a ladder state) finishes the climb, steps clear, and then
//     reacts: the hit through ECT's IsBeingAttacked, the sight (kept only when the enemy is
//     alive, hostile and armed-or-not-a-hostage) through ECT's own SeePlayer, so its rules of
//     engagement still decide. ECT would turn him and fire mid-ladder, which stops him.
//  6. Return fire: an operator hit in the last fHitMemory seconds keeps engaging whatever the
//     rules of engagement say, and a loud primary under Infiltrate or Recon puts the team on
//     Assault (what 1.60 does when the team is spotted). Otherwise ECT's rules stand.
//  7. Door ends: ECT finds the ends of a room's door wall by tracing along it from the door;
//     a door leaf swung into the room ends the trace at the leaf, a few units from the door,
//     so the operators line up at the handle. A leaf within fDoorLeafReach is traced past.
//  8. Ladder top (1.60's own approach): ApproachLadder steps onto a ladder only once the pawn's
//     potential action is the ladder's volume. At the top end only the top node's touch sets it
//     (the volume sets it only for a pawn facing the wall, and a pawn about to climb down faces
//     away), and leaving the volume clears it. A pawn that walks out of the volume and back in
//     while still touching the node gets no new touch, and stands at the step-on spot for ever
//     (Embassy's long ladder: the step-on spot lies on the volume's edge). A pawn in
//     ApproachLadder aimed at a top node he touches, walking and not climbing, gets it back the
//     way the touch gives it.
//  9. Fast orders (SmartTarget's Fast token): while this pawn's team has a
//     token (m_iFastGen, set by the SmartTarget mod) every movement call, which all pass through
//     R6SetMovement, goes out as a run instead of a walk (crouch-walk as crouch-run). Exempt, per call: a
//     pawn on a ladder, wounded or down, in an action (a device, a reload, a weapon change or the charge placement),
//     or aiming or firing at an enemy (its next move after that is fast again), and prone (no run pace).
//     Each promotion and exemption is counted; the mod reads the counts back when the token ends.
//=============================================================================
class ECTFixAI extends ECTPerformance.ECTOptimizedAI config(ECTFix);

var config bool  bEnabled;
var config bool  bTrace;
var config bool  bSelfTest;
var config bool  bFixHostageWait;
var config bool  bFixTeamWaitWatchdog;
var config bool  bFixPathRetry;
var config bool  bFixClimbFlag;
var config bool  bFixClimbCombat;
var config bool  bFixReturnFire;
var config bool  bFixDoorTrace;
var config bool  bFixLadderTop;
var config bool  bFixFast;
var config bool  bFastLog;
var config bool  bPathLog;
var config bool  bHitLog;
var config bool  bSquadLog;
var config float fSquadWindow;
var config float fHitLogGap;
var config int   iIdleSamples;
var config int   iFreeSamples;
var config float fTeamWaitLimit;
var config float fStuckWindow;
var config int   iStuckLimit;
var config float fHitMemory;
var config float fDoorLeafReach;

var name   m_nLastState;
var float  m_fWaitTeam;
var float  m_fIdle;
var int    m_iIdleRun;
var Vector m_vLastMember;
var int    m_iFreeRun;
var float  m_fHitLogged;
var float  m_fLastPathAt;
var float  m_fLeaderDownAt;
var float  m_fTick;
var int    m_iSample;
var Vector m_vStuckAt;
var float  m_fStuck;
var int    m_iStuck;
var float  m_fFlagStale;
var float  m_fHitTime;
var Pawn   m_DeferredAttacker;
var Pawn   m_DeferredSeen;
var bool   m_bSelfTestDone;
var int    m_iFastGen;         // the Fast token's generation for this pawn's team (0: none), written by SmartTarget
var int    m_iFastPromoted;    // moves this pawn was made to run under a token (read by SmartTarget, which keeps a baseline)
var int    m_iFastExLadder;
var int    m_iFastExWounded;
var int    m_iFastExAction;
var int    m_iFastExAiming;
var int    m_iFastExProne;
var int    m_iFastExNow;       // this pawn's exemption right now (0: none), every frame: a Fast token's run share skips it

function Possess(Pawn aPawn)
{
    Super.Possess(aPawn);
    if (bEnabled && bTrace)
        log("[ECTFix] AI class active for" @ aPawn @ "as" @ Class);
}

// ---- decisions, kept apart from the state code so the self test can call them -------------

// True when an escort slot keeps the team waiting at a ladder: the hostage and the operator
// are on the same end of it (ECT's rule). With the fix an empty slot or ladder never does.
function bool HostageHoldsTeam(R6LadderVolume Ladder, R6Hostage aHostage, float PawnZ)
{
    local bool bHostageTop, bPawnTop;

    if (bEnabled && bFixHostageWait && (aHostage == None || Ladder == None))
        return false;
    bHostageTop = aHostage.Location.Z > Ladder.Location.Z;
    bPawnTop = PawnZ > Ladder.Location.Z;
    return bHostageTop == bPawnTop;
}

// Idle is the time since the last sign of progress, IdleRun the samples in a row without one: the
// wait ends only when both are over their limits and nobody is on a ladder or has a go code due.
function bool TeamWaitExpired(float Idle, int IdleRun, bool bAnyoneClimbing, bool bGoCodePending)
{
    return bEnabled && bFixTeamWaitWatchdog && !bAnyoneClimbing && !bGoCodePending
        && Idle >= fTeamWaitLimit && IdleRun >= iIdleSamples;
}

function bool StuckTooLong(int Tries)
{
    return bEnabled && bFixPathRetry && Tries >= iStuckLimit;
}

function bool HitRecently(float Now, float HitAt)
{
    return bEnabled && bFixReturnFire && HitAt > 0.0 && Now - HitAt < fHitMemory;
}

function bool IsDoorLeaf(Actor A)
{
    return A != None && A.IsA('R6IORotatingDoor');
}

// ---- Fast orders ---------------------------------------------------------------------------

// Why a move under a Fast token is not made fast: 0 nothing, 1 ladder, 2 wounded or down, 3 in an action,
// 4 aiming or firing.
function int FastExemption(bool bLadder, bool bWounded, bool bAction, bool bAiming)
{
    if (bLadder)
        return 1;
    if (bWounded)
        return 2;
    if (bAction)
        return 3;
    if (bAiming)
        return 4;
    return 0;
}

// The pace a move goes out with under a token: walk (4) runs (5), crouch-walk (2) crouch-runs (3); prone (1),
// the runs, and "follow the pace member" (0) are as they were. An exempt move keeps its pace.
function int FastPaceOut(int ePace, int iExempt)
{
    if (iExempt != 0)
        return ePace;
    if (ePace == 4 || ePace == 2)
        return ePace + 1;
    return ePace;
}

// (m_bPlayingComAnimation is not an action: it is the hand signal a pawn plays as an order starts, and the leader
// walked its whole first leg because of it in the first run, lead run share 0.0.)
// The charge placement (stock state PlaceBreachingCharge) is an action from its first leg: the state walks to the door
// node, re-checks a 30-unit arrival and backs off 60 units when it misses. At a run every leg stopped 13 to 37 units
// short of the node and the loop drifted away until the runner's stall fallback set the charge (2026-12-08, bFastLog).
function int FastExemptNow()
{
    return FastExemption(m_pawn.m_bIsClimbingLadder || InStr(string(GetStateName()), "Ladder") >= 0,
        int(m_pawn.m_eHealth) > 0,
        m_pawn.m_bInteractingWithDevice || m_pawn.m_bReloadingWeapon || m_pawn.m_bChangingWeapon
            || GetStateName() == 'PlaceBreachingCharge',
        m_bAimingWeaponAtEnemy || m_pawn.m_bIsFiringState);
}

function FastCount(int iExempt)
{
    switch (iExempt)
    {
        case 0: m_iFastPromoted++; break;
        case 1: m_iFastExLadder++; break;
        case 2: m_iFastExWounded++; break;
        case 3: m_iFastExAction++; break;
        case 4: m_iFastExAiming++; break;
    }
}

// The inherited R6SetMovement with pace i (2 crouch walk, 3 crouch run, 4 walk, 5 run, 1 prone, 0 follow).
function SuperPace(int i)
{
    switch (i)
    {
        case 0: Super.R6SetMovement(m_pawn.eMovementPace.PACE_None); break;
        case 1: Super.R6SetMovement(m_pawn.eMovementPace.PACE_Prone); break;
        case 2: Super.R6SetMovement(m_pawn.eMovementPace.PACE_CrouchWalk); break;
        case 3: Super.R6SetMovement(m_pawn.eMovementPace.PACE_CrouchRun); break;
        case 4: Super.R6SetMovement(m_pawn.eMovementPace.PACE_Walk); break;
        default: Super.R6SetMovement(m_pawn.eMovementPace.PACE_Run); break;
    }
}

// bFastLog: one line per movement call under a token, with where the pawn stands and how far its action target is
// (a stock state that re-checks its arrival, such as the charge placement's 30-unit check, calls again from there).
function FastLogCall(int iPace, int iEx)
{
    local string sTarget;

    sTarget = "none";
    if (m_ActionTarget != None)
        sTarget = m_ActionTarget.Name $ ":" $ int(DistanceTo(m_ActionTarget));
    log("[ECTFix] fast call pawn=" $ m_pawn.Name @ "state=" $ GetStateName() @ "pace_in=" $ iPace @ "exempt=" $ iEx
        @ "pace_now=" $ int(m_pawn.m_eMovementPace) @ "walking=" $ m_pawn.bIsWalking
        @ "at=" $ int(m_pawn.Location.X) $ "," $ int(m_pawn.Location.Y) @ "target=" $ sTarget
        @ "t=" $ Level.TimeSeconds);
}

// Every movement call of the stock and ECT states ends here (R6PreMoveTo, R6PreMoveToward; ECT's own states call
// those). A follower (pace 0) copies its pace member's pace in the inherited code; if that is a walk (the pace
// member is the player, or not under the token) it is promoted after.
function R6SetMovement(R6Pawn.eMovementPace ePace)
{
    local int iEx, iOut;

    if (!bEnabled || !bFixFast || m_iFastGen == 0 || m_pawn == None)
    {
        Super.R6SetMovement(ePace);
        return;
    }
    if (int(ePace) == 1)
    {
        m_iFastExProne++;
        Super.R6SetMovement(ePace);
        return;
    }
    iEx = FastExemptNow();
    if (bFastLog)
        FastLogCall(int(ePace), iEx);
    if (int(ePace) == 0)
    {
        Super.R6SetMovement(ePace);
        // The inherited follower code returns early with no pace member or leader: m_eMovementPace is stale then.
        if (m_PaceMember == None || m_TeamLeader == None)
            return;
        iOut = FastPaceOut(int(m_pawn.m_eMovementPace), iEx);
        if (iOut != int(m_pawn.m_eMovementPace))
        {
            FastCount(iEx);
            SuperPace(iOut);
        }
        return;
    }
    iOut = FastPaceOut(int(ePace), iEx);
    if (iOut != int(ePace) || iEx != 0)
        FastCount(iEx);
    SuperPace(iOut);
}

// A pace is set when a leg starts and stays for all of it, so a move that began while the pawn was in an action (a
// weapon change at the start, a door animation) walks its whole leg. A pawn under a token that is moving at a walk
// and is not exempt now is given the run (every frame; no other call is needed, no count is kept).
function FastRefresh()
{
    local int iOut;
    local Vector V;

    m_iFastExNow = 0;
    if (!bEnabled || !bFixFast || m_iFastGen == 0 || m_pawn == None || !m_pawn.IsAlive())
        return;
    // The exemption of the moment, published for the token's run share (only Fast legs count);
    // prone (pace 1) has no run pace, so it is exempt too (5).
    m_iFastExNow = FastExemptNow();
    if (m_iFastExNow == 0 && int(m_pawn.m_eMovementPace) == 1)
        m_iFastExNow = 5;
    iOut = int(m_pawn.m_eMovementPace);
    if (iOut != 2 && iOut != 4)
        return;
    V = m_pawn.Velocity;
    V.Z = 0.0;
    if (VSize(V) < 30.0 || FastExemptNow() != 0)
        return;
    SuperPace(iOut + 1);
}

// ---- state code overrides -----------------------------------------------------------------

state WaitForTeam
{
    function bool WaitForHostage(R6LadderVolume Ladder, R6Hostage aHostage)
    {
        if (!HostageHoldsTeam(Ladder, aHostage, m_pawn.Location.Z))
            return false;
        m_pawn.bWantsToCrouch = true;
        return true;
    }
}

// ---- door ends ----------------------------------------------------------------------------

function Vector TraceAlong(Vector vStart, Vector vEnd)
{
    local Vector vHit, vNorm, vLast, vDir;
    local Actor A;
    local int n;

    vDir = Normal(vEnd - vStart);
    A = R6Trace(vHit, vNorm, vEnd, vStart);
    if (bEnabled && bTrace)
        log("[ECTFix] door-trace from" @ vStart @ "hit" @ A @ "at" @ vHit @ "dist" @ VSize(vHit - vStart));
    if (!(bEnabled && bFixDoorTrace))
        return vHit;
    // A door leaf swung into the room ends the trace close to the door. Carry on behind it, a few
    // times (the leaf has two faces); a leaf far from the door is a wall end in its own right,
    // and if nothing is behind the leaf the leaf stays the end.
    while (IsDoorLeaf(A) && n < 4 && VSize(vHit - vStart) < fDoorLeafReach)
    {
        n++;
        vLast = vHit;
        A = R6Trace(vHit, vNorm, vEnd, vLast + vDir * 16.0);
        if (bTrace)
            log("[ECTFix] door-trace past a door leaf, next hit" @ A @ "at" @ vHit);
        if (A == None)
        {
            vHit = vLast;
            break;
        }
    }
    if (bTrace)
        log("[ECTFix] door-trace result from" @ vStart @ "end" @ vHit @ "dist" @ VSize(vHit - vStart) @ "leaves passed" @ n);
    return vHit;
}

function Vector TraceRight(Vector vStart, Vector vEnd)
{
    return TraceAlong(vStart, vEnd);
}

function Vector TraceLeft(Vector vStart, Vector vEnd)
{
    return TraceAlong(vStart, vEnd);
}

function Vector TraceStraight(Vector vStart, Vector vEnd)
{
    return TraceAlong(vStart, vEnd);
}

// ---- combat: ladders and return fire ------------------------------------------------------

// A pawn is on a ladder when any of the engine's signs says so: the climbing flag is cleared
// before the pawn has stepped off, the physics and OnLadder are not.
function bool PawnOnLadder(R6Pawn P)
{
    return P != None && (P.m_bIsClimbingLadder || P.Physics == PHYS_Ladder || P.OnLadder != None);
}

function bool IsLadderState(name N)
{
    return N == 'ApproachLadder' || N == 'BeginClimbingLadder' || N == 'EndClimbingLadder'
        || N == 'WaitToClimbLadder' || N == 'TeamClimbLadder' || N == 'TeamClimbStartNoLeader'
        || N == 'TeamClimbEndNoLeader';
}

// This operator is on a ladder or in a ladder state.
function bool OnLadderNow()
{
    return m_pawn != None && (PawnOnLadder(m_pawn) || IsLadderState(GetStateName()));
}

// Combat reactions wait while on a ladder, and for iFreeSamples samples after it (the sampler
// counts them), so the step off the ladder is done before the pawn turns or fires.
function bool ClimbCombatHold()
{
    if (OnLadderNow())
        return true;
    return (m_DeferredAttacker != None || m_DeferredSeen != None) && m_iFreeRun < iFreeSamples;
}

// A sight worth keeping for after the climb: alive, hostile, not a hostage, not surrendered.
function bool WorthRemembering(Pawn seen)
{
    local R6Pawn aPawn;

    aPawn = R6Pawn(seen);
    return aPawn != None && m_pawn != None && m_pawn.IsEnemy(seen) && aPawn.IsAlive()
        && aPawn.m_ePawnType != PAWN_Hostage && !aPawn.m_bIsKneeling;
}

event SeePlayer(Pawn seen)
{
    if (bEnabled && bFixClimbCombat && ClimbCombatHold())
    {
        // Kept apart from the damage attacker. ECT's own SeePlayer judges it after the climb.
        if (WorthRemembering(seen))
            m_DeferredSeen = seen;
        return;
    }
    Super.SeePlayer(seen);
}

function IsBeingAttacked(Pawn attacker)
{
    if (bEnabled && bFixClimbCombat && ClimbCombatHold())
    {
        m_DeferredAttacker = attacker;
        return;
    }
    Super.IsBeingAttacked(attacker);
}

event AttackTimer()
{
    if (bEnabled && bFixClimbCombat && ClimbCombatHold())
    {
        if (bFire == 1)
            StopFiring();
        return;
    }
    Super.AttackTimer();
}

// After the climb: the hit first (it names who is shooting), then the sight if it still holds.
function ReplayDeferred()
{
    local Pawn A, S;

    A = m_DeferredAttacker;
    S = m_DeferredSeen;
    m_DeferredAttacker = None;
    m_DeferredSeen = None;
    if (A != None)
        Super.IsBeingAttacked(A);
    if (WorthRemembering(S) && LineOfSightTo(S))
        Super.SeePlayer(S);
}

function bool EnemyIsAThreat()
{
    if (HitRecently(Level.TimeSeconds, m_fHitTime) && Enemy != None)
        return R6Pawn(Enemy).IsAlive() && !R6Pawn(Enemy).m_bIsKneeling;
    return Super.EnemyIsAThreat();
}

function R6DamageAttitudeTo(Pawn instigatedBy, Actor.eKillResult eKillFromTable, Actor.eStunResult eStunFromTable, Vector vBulletMomentum)
{
    local string sBy;
    local int iDist;

    Super.R6DamageAttitudeTo(instigatedBy, eKillFromTable, eStunFromTable, vBulletMomentum);
    if (bEnabled && bHitLog && Level.TimeSeconds - m_fHitLogged >= fHitLogGap)
    {
        // Who hurt this operator and how, for the session's rainbow_hit events (the engine keeps
        // no record of it once the pawn is down).
        m_fHitLogged = Level.TimeSeconds;
        iDist = -1;
        if (instigatedBy != None)
        {
            sBy = instigatedBy @ "class" @ instigatedBy.Class;
            iDist = int(VSize(instigatedBy.Location - Pawn.Location));
        }
        else
            sBy = "none";
        log("[ECTFix] hit" @ m_pawn @ "by" @ sBy @ "kill" @ int(eKillFromTable)
            @ "stun" @ int(eStunFromTable) @ "part" @ int(m_pawn.m_eLastHitPart)
            @ "dist" @ iDist
            @ "state" @ GetStateName() @ "t" @ Level.TimeSeconds);
    }
    if (!(bEnabled && bFixReturnFire))
        return;
    m_fHitTime = Level.TimeSeconds;
    // 1.60 puts a spotted team on Assault; ECT's rules keep it quiet until an enemy is seen.
    if (m_TeamManager != None && m_TeamManager.m_eMovementMode != MOVE_Assault
        && Pawn != None && Pawn.EngineWeapon != None && !Pawn.EngineWeapon.m_bIsSilenced)
    {
        if (bTrace)
            log("[ECTFix] return-fire:" @ Pawn @ "was hit with a loud weapon, team to Assault");
        m_TeamManager.m_eMovementMode = MOVE_Assault;
        ROEswitch = 0;
    }
}

// ---- the sampler: watchdogs and the trace -------------------------------------------------

// Anyone of the team or an escorted hostage on a ladder.
function bool AnyoneClimbing()
{
    local int i, h;
    local R6Rainbow M;

    for (i = 0; i < m_TeamManager.m_iMemberCount; i++)
    {
        M = m_TeamManager.m_Team[i];
        if (M == None || !M.IsAlive())
            continue;
        if (PawnOnLadder(M))
            return true;
        for (h = 0; h < 4; h++)
        {
            if (M.m_aEscortedHostage[h] != None && PawnOnLadder(M.m_aEscortedHostage[h]))
                return true;
        }
    }
    return false;
}

// Something the team does at the ladder that counts as progress: a member in a ladder state, or
// the last member (and its hostages) on the move since the last sample.
function bool LadderProgress()
{
    local int i, h;
    local R6Rainbow M;
    local bool bMoved;

    i = m_TeamManager.m_iMemberCount - 1;
    M = m_TeamManager.m_Team[i];
    if (M != None)
    {
        bMoved = VSize(M.Location - m_vLastMember) > 20.0;
        m_vLastMember = M.Location;
    }
    for (i = 0; i < m_TeamManager.m_iMemberCount; i++)
    {
        M = m_TeamManager.m_Team[i];
        if (M == None || !M.IsAlive())
            continue;
        if (M.Controller != None && IsLadderState(M.Controller.GetStateName()))
            return true;
        for (h = 0; h < 4; h++)
        {
            if (M.m_aEscortedHostage[h] != None && M.m_aEscortedHostage[h].IsAlive()
                && VSize(M.m_aEscortedHostage[h].Velocity) > 5.0)
                return true;
        }
    }
    return bMoved;
}

function WaitForTeamWatch(float Dt)
{
    local int i;
    local bool bClimbing;

    m_fWaitTeam += Dt;
    bClimbing = AnyoneClimbing();
    // Idle time counts from the last sign of progress, not from the state's entry: a long
    // descent with gaps between the climbers is not a stall.
    if (bClimbing || LadderProgress())
    {
        m_fIdle = 0.0;
        m_iIdleRun = 0;
    }
    else
    {
        m_fIdle += Dt;
        m_iIdleRun++;
    }
    if (bTrace && (m_iSample % 4) == 0)
    {
        log("[ECTFix] WaitForTeam" @ m_pawn @ "waited" @ m_fWaitTeam @ "idle" @ m_fIdle @ "run" @ m_iIdleRun
            @ "finished" @ m_TeamManager.TeamHasFinishedClimbingLadder()
            @ "pawnZ" @ m_pawn.Location.Z @ "ladderZ" @ m_TeamManager.m_TeamLadder.MyLadder.Location.Z
            @ "anyoneClimbing" @ bClimbing);
        i = m_TeamManager.m_iMemberCount - 1;
        log("[ECTFix]   last member" @ m_TeamManager.m_Team[i] @ "slots" @ m_TeamManager.m_Team[i].m_aEscortedHostage[0]
            @ m_TeamManager.m_Team[i].m_aEscortedHostage[1] @ m_TeamManager.m_Team[i].m_aEscortedHostage[2]
            @ m_TeamManager.m_Team[i].m_aEscortedHostage[3]);
    }
    if (TeamWaitExpired(m_fIdle, m_iIdleRun, bClimbing, m_TeamManager.m_bCAWaitingForZuluGoCode))
    {
        log("[ECTFix] watchdog:" @ m_pawn @ "left WaitForTeam after" @ m_fWaitTeam @ "s, idle" @ m_fIdle @ "s (team climbing flag"
            @ m_TeamManager.m_bTeamIsClimbingLadder $ ")");
        m_fWaitTeam = 0.0;
        m_fIdle = 0.0;
        m_iIdleRun = 0;
        m_pawn.m_Ladder = None;
        if (m_TeamManager.m_bTeamIsClimbingLadder)
            m_TeamManager.TeamFinishedClimbingLadder();
        if (m_TeamManager.m_bAllTeamsHold)
            m_TeamManager.AITeamHoldPosition();
        else
            GotoState('Patrol');
    }
}

// A door of the level opening or closing near a point: its crossing is a wait, not a stall.
function bool DoorMovingNear(Vector V)
{
    local R6IORotatingDoor D;

    foreach RadiusActors(class'R6IORotatingDoor', D, 400.0, V)
    {
        if (D.m_bInProcessOfOpening || D.m_bInProcessOfClosing)
            return true;
    }
    return false;
}

// A place beside the pace member the follower can be put on: room for the pawn there, a floor
// under it, a clear line to the pace member (no wall, no closed door between) and no door leaf
// at hand. False when none of the candidates passes; the pawn is not moved then.
function bool RegroupSpot(out Vector vOut)
{
    local Vector vFwd, vSide, vC, vExt, vHit, vNorm;
    local int i;
    local R6IORotatingDoor D;
    local bool bLeaf;

    vFwd = Vector(m_PaceMember.Rotation);
    vFwd.Z = 0.0;
    vFwd = Normal(vFwd);
    vSide = vFwd cross Vect(0, 0, 1);
    vExt = Vect(1, 1, 0) * Pawn.CollisionRadius + Vect(0, 0, 1) * Pawn.CollisionHeight;
    for (i = 0; i < 4; i++)
    {
        switch (i)
        {
            case 0: vC = m_PaceMember.Location - vFwd * 100.0; break;
            case 1: vC = m_PaceMember.Location + vSide * 100.0; break;
            case 2: vC = m_PaceMember.Location - vSide * 100.0; break;
            default: vC = m_PaceMember.Location - vFwd * 180.0; break;
        }
        if (!Pawn.FindSpot(vC, vExt))
            continue;
        if (VSize(vC - m_PaceMember.Location) > 260.0 || Abs(vC.Z - m_PaceMember.Location.Z) > 60.0)
            continue;
        if (!m_PaceMember.FastTrace(vC, m_PaceMember.Location))
            continue;
        if (Trace(vHit, vNorm, vC - Vect(0, 0, 120), vC, false) == None)
            continue;
        bLeaf = false;
        foreach RadiusActors(class'R6IORotatingDoor', D, 60.0, vC)
            bLeaf = true;
        if (bLeaf)
            continue;
        vOut = vC;
        return true;
    }
    return false;
}

// One FindPathToward, with a begin and an end line the launcher stamps with host time
// (the events `ect_path`): the search is native and its cost is not visible to script profiling.
function bool PathToPace()
{
    local bool bFound;

    if (bPathLog)
        log("[ECTFix] path-begin" @ m_pawn);
    bFound = FindPathToward(m_PaceMember, true) != None;
    if (bPathLog)
        log("[ECTFix] path-end" @ m_pawn @ "found" @ bFound @ "t" @ Level.TimeSeconds);
    return bFound;
}

function FollowerWatch(float Dt)
{
    local Vector vTo;

    if (m_PaceMember == None || OnLadderNow() || PawnOnLadder(m_PaceMember) || m_TeamManager.m_bTeamIsClimbingLadder
        || m_TeamManager.m_bCAWaitingForZuluGoCode || DistanceTo(m_PaceMember) < 300.0
        || VSize(Pawn.Location - m_vStuckAt) > 30.0
        || DoorMovingNear(Pawn.Location) || DoorMovingNear(m_PaceMember.Location))
    {
        m_vStuckAt = Pawn.Location;
        m_fStuck = 0.0;
        m_iStuck = 0;
        return;
    }
    m_fStuck += Dt;
    if (m_fStuck < fStuckWindow)
        return;
    // Staggered: one search a frame in the whole level, and a pawn's turn comes one sample in four.
    if (!PathSearchDue())
        return;
    m_fStuck = 0.0;
    default.m_fLastPathAt = Level.TimeSeconds;
    if (PathToPace())
    {
        m_iStuck = 0;
        return;
    }
    m_iStuck++;
    if (bTrace)
        log("[ECTFix] no path:" @ m_pawn @ "at" @ Pawn.Location @ "to" @ m_PaceMember @ "try" @ m_iStuck);
    if (!StuckTooLong(m_iStuck))
        return;
    m_iStuck = 0;
    if (!Pawn.PlayerCanSeeMe() && RegroupSpot(vTo))
    {
        if (Pawn.SetLocation(vTo))
            log("[ECTFix] regroup:" @ m_pawn @ "moved to" @ vTo @ "beside" @ m_PaceMember);
        else
        {
            log("[ECTFix] regroup:" @ m_pawn @ "could not be placed at" @ vTo @ "beside" @ m_PaceMember @ "; trying again");
            m_iStuck = iStuckLimit - 1;
        }
    }
    else
    {
        log("[ECTFix] regroup:" @ m_pawn @ "sent back through FollowLeader (no move)");
        GotoState('FollowLeader');
    }
}

// This pawn's turn for a path search: its slot in the sample cycle, and no other search this frame.
function bool PathSearchDue()
{
    return (m_iSample % 4) == (m_pawn.m_iID % 4) && default.m_fLastPathAt != Level.TimeSeconds;
}

function ClimbFlagWatch(float Dt)
{
    if (m_pawn.m_bIsClimbingLadder && m_pawn.Physics != PHYS_Ladder && m_pawn.OnLadder == None
        && m_nLastState != 'ApproachLadder' && m_nLastState != 'BeginClimbingLadder'
        && m_nLastState != 'EndClimbingLadder' && m_nLastState != 'WaitToClimbLadder')
    {
        m_fFlagStale += Dt;
        if (m_fFlagStale > 6.0)
        {
            m_fFlagStale = 0.0;
            log("[ECTFix] cleared a stale climbing flag on" @ m_pawn @ "in" @ m_nLastState);
            m_pawn.m_bIsClimbingLadder = false;
        }
    }
    else
        m_fFlagStale = 0.0;
}

// Fix 8: the potential climb a top node's touch gave, given back to a pawn still touching the node after
// leaving the ladder's volume took it away (see the header). Only in ApproachLadder at a top node.
function LadderTopWatch()
{
    local R6Ladder L;

    if (!IsInState('ApproachLadder') || m_TargetLadder == None || !m_TargetLadder.m_bIsTopOfLadder
        || m_pawn.m_bIsClimbingLadder || m_pawn.Physics != PHYS_Walking || m_TargetLadder.MyLadder == None
        || m_pawn.m_potentialActionActor == m_TargetLadder.MyLadder)
        return;
    foreach m_pawn.TouchingActors(class'R6Ladder', L)
    {
        if (L == m_TargetLadder)
        {
            log("[ECTFix] ladder top: potential climb restored on" @ m_pawn @ "at" @ m_pawn.Location @ "was"
                @ m_pawn.m_potentialActionActor @ "ladder" @ m_TargetLadder);
            m_pawn.PotentialClimbLadder(m_TargetLadder.MyLadder);
            return;
        }
    }
}

function string YesNo(bool b)
{
    if (b)
        return "yes";
    return "no";
}

// The leader's slot holds a dead operator (the player, or an AI leader, went down).
function bool LeaderIsDown()
{
    local R6Rainbow L;

    L = m_TeamManager.m_Team[0];
    return L != None && !L.IsAlive();
}

// For fSquadWindow seconds after the leader goes down, once a second per living member: what the
// member is doing and whether it can see and answer the killer. Logging only; changes nothing.
// (A four-man team was lost in 7 s to one terrorist at 23 m and the telemetry could not say
// whether the survivors were engaging.)
function SquadWatch()
{
    local R6Pawn K;
    local int clip;
    local bool bLos, bCan;

    if (default.m_fLeaderDownAt == 0.0 || Level.TimeSeconds - default.m_fLeaderDownAt > fSquadWindow + 30.0)
    {
        if (!LeaderIsDown())
            return;
        default.m_fLeaderDownAt = Level.TimeSeconds;
        log("[ECTFix] squad leader down" @ m_TeamManager.m_Team[0] @ "killer" @ m_TeamManager.m_Team[0].m_KilledBy
            @ "t" @ Level.TimeSeconds);
    }
    if (Level.TimeSeconds - default.m_fLeaderDownAt > fSquadWindow || (m_iSample % 2) != 0)
        return;
    K = m_TeamManager.m_Team[0].m_KilledBy;
    if (K != None)
    {
        bLos = LineOfSightTo(K);
        bCan = CanSee(K);
    }
    if (Pawn != None && Pawn.EngineWeapon != None)
        clip = Pawn.EngineWeapon.NumberOfBulletsLeftInClip();
    log("[ECTFix] squad" @ m_pawn @ "state" @ GetStateName() @ "enemy" @ Enemy @ "killer" @ K @ "los" @ YesNo(bLos)
        @ "cansee" @ YesNo(bCan) @ "fire" @ int(bFire) @ "clip" @ clip @ "mode" @ int(m_TeamManager.m_eMovementMode)
        @ "since" @ (Level.TimeSeconds - default.m_fLeaderDownAt));
}

function string Verdict(bool bOk)
{
    if (bOk)
        return "PASS";
    return "FAIL";
}

function SelfTest()
{
    local R6LadderVolume V;
    local float z;
    local bool ok;

    default.m_bSelfTestDone = true;
    foreach AllActors(class'R6LadderVolume', V)
        break;
    if (V == None)
        log("[ECTFix] selftest hostage-empty-slot: SKIP (no ladder in this level)");
    else
    {
        // The operator at the end of the ladder that makes ECT's rule say "same end" for height 0.
        if (V.Location.Z > 0.0)
            z = V.Location.Z - 100.0;
        else
            z = V.Location.Z + 100.0;
        ok = !HostageHoldsTeam(V, None, z);
        log("[ECTFix] selftest hostage-empty-slot:" @ Verdict(ok));
    }
    ok = TeamWaitExpired(fTeamWaitLimit + 1.0, iIdleSamples, false, false)
        && !TeamWaitExpired(fTeamWaitLimit + 1.0, iIdleSamples, true, false)
        && !TeamWaitExpired(fTeamWaitLimit + 1.0, iIdleSamples, false, true)
        && !TeamWaitExpired(1.0, iIdleSamples, false, false)
        && !TeamWaitExpired(fTeamWaitLimit + 1.0, iIdleSamples - 1, false, false);
    log("[ECTFix] selftest team-wait-watchdog:" @ Verdict(ok));
    ok = StuckTooLong(iStuckLimit) && !StuckTooLong(iStuckLimit - 1);
    log("[ECTFix] selftest path-retry-limit:" @ Verdict(ok));
    ok = HitRecently(100.0, 98.0) && !HitRecently(100.0, 100.0 - fHitMemory - 1.0) && !HitRecently(100.0, 0.0);
    log("[ECTFix] selftest return-fire-memory:" @ Verdict(ok));
    // The Fast table: walk and crouch-walk run, the rest stay; each exemption keeps the pace, in its order.
    ok = FastPaceOut(4, 0) == 5 && FastPaceOut(2, 0) == 3 && FastPaceOut(1, 0) == 1 && FastPaceOut(3, 0) == 3
        && FastPaceOut(5, 0) == 5 && FastPaceOut(0, 0) == 0
        && FastPaceOut(4, 1) == 4 && FastPaceOut(4, 2) == 4 && FastPaceOut(4, 3) == 4 && FastPaceOut(4, 4) == 4
        && FastExemption(true, true, true, true) == 1 && FastExemption(false, true, true, true) == 2
        && FastExemption(false, false, true, true) == 3 && FastExemption(false, false, false, true) == 4
        && FastExemption(false, false, false, false) == 0;
    log("[ECTFix] selftest fast-pace-table:" @ Verdict(ok));
}

event Tick(float Dt)
{
    Super.Tick(Dt);
    FastRefresh();
    if (!bEnabled || m_pawn == None || m_TeamManager == None || !m_pawn.IsAlive())
        return;
    m_fTick += Dt;
    if (m_fTick < 0.5)
        return;
    Dt = m_fTick;
    m_fTick = 0.0;
    m_iSample++;

    if (bSelfTest && !default.m_bSelfTestDone)
        SelfTest();

    if (GetStateName() != m_nLastState)
    {
        if (bTrace)
            log("[ECTFix] state" @ m_pawn @ m_nLastState @ "->" @ GetStateName() @ "at" @ Pawn.Location
                @ "t" @ Level.TimeSeconds);
        m_nLastState = GetStateName();
        m_fWaitTeam = 0.0;
        m_fIdle = 0.0;
        m_iIdleRun = 0;
        m_fStuck = 0.0;
        m_iStuck = 0;
    }
    if (m_nLastState == 'WaitForTeam' && m_TeamManager.m_TeamLadder != None)
        WaitForTeamWatch(Dt);
    else if (m_nLastState == 'FollowLeader' && bFixPathRetry)
        FollowerWatch(Dt);
    if (bEnabled && bFixClimbFlag)
        ClimbFlagWatch(Dt);
    if (bEnabled && bFixLadderTop)
        LadderTopWatch();
    if (bSquadLog)
        SquadWatch();
    // Off the ladder for iFreeSamples samples in a row: the deferred hit and sight go through ECT.
    if (OnLadderNow())
        m_iFreeRun = 0;
    else
        m_iFreeRun++;
    if ((m_DeferredAttacker != None || m_DeferredSeen != None) && m_iFreeRun >= iFreeSamples)
        ReplayDeferred();
}

defaultproperties
{
    bEnabled=True
    bTrace=False
    bSelfTest=False
    bFixHostageWait=True
    bFixTeamWaitWatchdog=True
    bFixPathRetry=True
    bFixClimbFlag=True
    bFixClimbCombat=True
    bFixReturnFire=True
    bFixDoorTrace=True
    bFixLadderTop=True
    bFixFast=True
    bFastLog=False
    bPathLog=True
    bHitLog=True
    bSquadLog=True
    fSquadWindow=10.0
    fHitLogGap=1.0
    iIdleSamples=4
    iFreeSamples=2
    fTeamWaitLimit=30.0
    fStuckWindow=5.0
    iStuckLimit=3
    fHitMemory=8.0
    fDoorLeafReach=250.0
}
