//=============================================================================
// SmartTargetCQB: SPIKE (2026-12-03). The door wheel's closed-door "Open, Grenade & Clear" as a
// modern entry instead of the stock one (the stock lead opens the door fully, stands in it, then
// throws):
//
//   1 stack   the team stacks at the door (Stack Up's move; stock stacking)
//   2 crack   the front man eases the door a crack, slowly (the door's own gradual-open step)
//   3 peek    the team looks through the crack. Terrorists seen through the gap are engaged (the
//             AI's own engage logic, nudged with SeePlayer when it has not picked them up); the
//             throw waits until no live threat is seen, or the peek times out. A hostage seen with
//             a frag ordered holds the team (flash, gas and smoke still go).
//   4 throw   the member carrying the grenade throws it through the crack from where he stands,
//             aimed through the gap's middle; the arc is traced first and the crack widened if the
//             arc is blocked
//   5 fuse    the team waits for the bang
//   6 flood   the door is swung fully open and the team gets the stock Clear order at once
//   7 entry   watched until the team is in (or 15 s): first in, all in, the longest doorway dwell
//
// Every step logs one `[CQB] <step> team=<n> door=<name> ...` line (t= seconds since the order).
// The door geometry, crack, threat scan and arc check are SmartTargetDoorKit's (shared with the breach orders).
// Shortcut (spike): the grenade is spawned at the thrower's hand with the stock weapon's class and
// speed (no throw animation); the thrower's ammo is spent as the stock throw spends it.
//=============================================================================
class SmartTargetCQB extends Object;

var SmartTargetCA CA;
var R6IORotatingDoor m_Door;
var R6CircumstantialActionQuery m_Q;
var int     m_iSub;            // the stock grenade sub-id: 9 frag, 10 gas, 11 flash, 12 smoke
var int     m_iStep;           // 0 idle, 1 stack .. 7 entry (see the header)
var float   m_fStartAt, m_fStepAt, m_fLastTick, m_fArrivedAt;
var float   m_fCrackDeg;       // the crack wanted now
var bool    m_bWidening;       // a crack widened for the throw goes straight back to the throw
var vector  m_vHinge, m_vN, m_vLatchDir;   // the door's hinge, its normal into the room, hinge to latch
var R6Door  m_NearDoor;
var int     m_iMaxThreats, m_iHostages, m_iEngaged, m_iNudged, m_iThreatKills;
var float   m_fThreatFreeAt;   // since when no live threat has been seen (-1: one is seen)
var int     m_iClip[4];
var int     m_iDegMaxBefore;   // the widest the door was before the throw
var bool    m_bWarnedMoved;
var R6Grenade m_Grenade;
var vector  m_vGrenadeLast;
var float   m_fThrowAt, m_fFuse, m_fBangAt;
var string  m_sGrenade;
var R6Rainbow m_Thrower;
var int     m_iWiden;
var float   m_fPawnWaitAt;
var int     m_iMaxIn;
var float   m_fNextScan;
var float   m_fFloodAt, m_fOpenAt, m_fFirstInAt;
var string  m_sFirstIn;
var float   m_fDwell[4];
var bool    m_bPlantArmed;     // test scaffolding (CqbPlantThreat_EX): put a terrorist in sight of the crack
var array<R6Terrorist> m_Seen; // threats seen during the peek (for the kills count)

var float   m_fPeekMin, m_fPeekMax, m_fClearHold, m_fCrackStart, m_fCrackMax, m_fRateDiv;

function R6RainbowTeam Team()
{
    if (CA == None || CA.m_Player == None)
        return None;
    return CA.m_Player.m_TeamManager;
}

function float Now()
{
    return CA.m_Player.Level.TimeSeconds;
}

function L(string sStep, string sRest)
{
    local string sTeam;

    if (Team() != None)
        sTeam = string(Team().m_iRainbowTeamName);
    log("[CQB]" @ sStep @ "team=" $ sTeam @ "door=" $ m_Door.Name @ sRest @ "t=" $ Secs(Now() - m_fStartAt));
}

static function string Secs(float f)
{
    return class'SmartTargetDoorKit'.static.Secs(f);
}

function bool Active()
{
    return m_iStep > 0;
}

static function string GrenadeName(int iSub)
{
    switch (iSub)
    {
        case 9: return "Frag";
        case 10: return "Gas";
        case 11: return "Flash";
        case 12: return "Smoke";
    }
    return "?";
}

static function name BulletName(int iSub)
{
    switch (iSub)
    {
        case 9: return 'R6FragGrenade';
        case 10: return 'R6TearGasGrenade';
        case 11: return 'R6FlashBang';
        case 12: return 'R6SmokeGrenade';
    }
    return '';
}

function Start(SmartTargetCA C, R6IORotatingDoor D, R6CircumstantialActionQuery Q, int iSub)
{
    local R6Door Far;
    local vector vAcross;

    CA = C;
    m_Door = D;
    m_Q = Q;
    m_iSub = iSub;
    m_sGrenade = GrenadeName(iSub);
    m_fStartAt = Now();
    m_fLastTick = m_fStartAt;
    m_fArrivedAt = -1.0;
    m_fCrackDeg = m_fCrackStart;
    m_bWidening = false;
    m_iMaxThreats = 0;
    m_iHostages = 0;
    m_iEngaged = 0;
    m_iNudged = 0;
    m_iThreatKills = 0;
    m_iDegMaxBefore = 0;
    m_bWarnedMoved = false;
    m_Grenade = None;
    m_Thrower = None;
    m_iWiden = 0;
    m_fPawnWaitAt = 0.0;
    m_iMaxIn = 0;
    m_fFloodAt = 0.0;
    m_fOpenAt = 0.0;
    m_fFirstInAt = 0.0;
    m_sFirstIn = "";
    m_fDwell[0] = 0.0;
    m_fDwell[1] = 0.0;
    m_fDwell[2] = 0.0;
    m_fDwell[3] = 0.0;
    m_Seen.Remove(0, m_Seen.Length);

    // The door's frame: hinge at its location, the shut leaf runs 128 uu from it (the stock centre is
    // 64 uu along -Rotation), the normal points from our approach node to the far one.
    m_vHinge = D.Location;
    m_vLatchDir = class'SmartTargetDoorKit'.static.LatchDir(D);
    m_NearDoor = D.m_DoorActorA;
    Far = D.m_DoorActorB;
    if (VSize(D.m_DoorActorB.Location - CA.m_Player.m_pawn.Location) < VSize(D.m_DoorActorA.Location - CA.m_Player.m_pawn.Location))
    {
        m_NearDoor = D.m_DoorActorB;
        Far = D.m_DoorActorA;
    }
    vAcross = Far.Location - m_NearDoor.Location;
    vAcross.Z = 0.0;
    m_vN = D.m_vNormal;
    m_vN.Z = 0.0;
    m_vN = Normal(m_vN);
    if ((m_vN dot vAcross) < 0.0)
        m_vN = -m_vN;

    CA.CmdStack(Q, D);
    if (CA.m_StackedDoor != D)
    {
        L("refused", "reason=no_stack_point grenade=" $ m_sGrenade);
        m_iStep = 0;
        return;
    }
    m_iStep = 1;
    m_fStepAt = Now();
    L("start", "grenade=" $ m_sGrenade @ "swing=" $ SwingWord(D.DoorOpenTowardsActor(m_NearDoor)) @ "roe=" $ Team().m_eMovementMode);
}

static function rotator MakeYaw(int iYaw)
{
    local rotator R;

    R.Yaw = iYaw;
    return R;
}

static function string SwingWord(bool bToward)
{
    if (bToward)
        return "toward_team";
    return "away_into_room";
}

function Cancel(string sWhy)
{
    if (m_iStep <= 0 || m_iStep >= 6)
        return;
    L("cancelled", "by=" $ sWhy @ "step=" $ m_iStep);
    m_iStep = 0;
}

function Finish()
{
    m_iStep = 0;
}

function GoStep(int i)
{
    m_iStep = i;
    m_fStepAt = Now();
}

// Signed distance from the door's plane, + into the room.
function float Depth(vector P)
{
    return class'SmartTargetDoorKit'.static.Depth(m_Door, m_vN, P);
}

// Along the frame: 0 at the hinge, 128 at the latch.
function float Lateral(vector P)
{
    return class'SmartTargetDoorKit'.static.Lateral(m_Door, P);
}

// The middle of the gap between the leaf's free edge and the latch jamb, at height Z.
function vector GapMid(float Z)
{
    return class'SmartTargetDoorKit'.static.GapMid(m_Door, Z);
}

// The gap's width at the latch: from the leaf's free edge to the latch jamb (2D).
function float GapWidth()
{
    return class'SmartTargetDoorKit'.static.GapWidth(m_Door);
}

function vector LeafEdge()
{
    return class'SmartTargetDoorKit'.static.LeafEdge(m_Door);
}

function vector Eye(Pawn P)
{
    return class'SmartTargetDoorKit'.static.Eye(P);
}

// A live threat: an armed terrorist on the room side, not surrendered or arrested.
function bool IsThreat(R6Terrorist T)
{
    return class'SmartTargetDoorKit'.static.IsThreat(m_Door, m_vN, T);
}

// The first team member (not the player) who sees P through the gap, None if none does.
function R6Rainbow SeenBy(Pawn P)
{
    return class'SmartTargetDoorKit'.static.SeenBy(Team(), P);
}

function int OpeningDeg()
{
    return class'SmartTargetDoorKit'.static.OpeningDeg(m_Door);
}

function Tick()
{
    local float fDt;

    if (m_iStep <= 0)
        return;
    if (CA == None || CA.m_Player == None || CA.m_Player.m_pawn == None || Team() == None || m_Door == None || m_Door.bDeleteMe)
    {
        m_iStep = 0;
        return;
    }
    fDt = Now() - m_fLastTick;
    m_fLastTick = Now();
    if (m_iStep < 4)
    {
        m_iDegMaxBefore = Max(m_iDegMaxBefore, OpeningDeg());
        if (m_iStep >= 3 && !m_bWarnedMoved && OpeningDeg() > int(m_fCrackDeg) + 8)
        {
            m_bWarnedMoved = true;
            L("warn", "door_moved deg=" $ OpeningDeg() @ "crack=" $ int(m_fCrackDeg));
        }
    }
    switch (m_iStep)
    {
        case 1: StackTick(); break;
        case 2: CrackTick(); break;
        case 3: PeekTick(); break;
        case 4: ThrowTick(); break;
        case 5: FuseTick(); break;
        case 6: FloodTick(); break;
        case 7: EntryTick(fDt); break;
    }
}

//-----------------------------------------------------------------------------
// 1 stack
//-----------------------------------------------------------------------------

function StackTick()
{
    if (CA.FrontAtStack())
    {
        if (m_fArrivedAt < 0.0)
            m_fArrivedAt = Now();
        if (Now() - m_fArrivedAt >= 1.0 && (Team().LastMemberIsStationary() || Now() - m_fArrivedAt >= 4.0))
        {
            L("stacked", "front=" $ Team().m_Team[1].Name @ "front_depth=" $ int(Depth(Team().m_Team[1].Location)) @ "front_lat=" $ int(Lateral(Team().m_Team[1].Location)) @ "secs=" $ Secs(Now() - m_fStepAt));
            BeginCrack();
        }
        return;
    }
    if (Now() - m_fStepAt > 20.0)
    {
        L("stacked", "timeout=1 secs=" $ Secs(Now() - m_fStepAt));
        BeginCrack();
    }
}

//-----------------------------------------------------------------------------
// 2 crack
//-----------------------------------------------------------------------------

function BeginCrack()
{
    local R6Rainbow Front;

    GoStep(2);
    Front = Team().m_Team[1];
    if (m_Door.m_iMaxOpening <= 0 || m_Door.m_fMaxMouseMove <= 0.0)
    {
        L("crack", "failed=no_gradual_open");
        GoStep(4);
        return;
    }
    m_fCrackDeg = FMin(m_fCrackDeg, float(m_Door.m_iMaxOpeningDeg));
    if (m_fCrackDeg * 65536.0 / 360.0 <= float(m_Door.m_iCurrentOpening))
        return;
    // The shared crack (SmartTargetDoorKit): the door's own gradual open, slowed; no door animation when widening.
    if (m_bWidening)
        Front = None;
    class'SmartTargetDoorKit'.static.Crack(m_Door, m_fCrackDeg, m_fRateDiv, Front);
}

function CrackTick()
{
    local vector vEdge;

    if (float(OpeningDeg()) >= m_fCrackDeg - 1.0 || Now() - m_fStepAt > 4.0)
    {
        vEdge = LeafEdge();
        L("crack", "deg=" $ OpeningDeg() @ "want=" $ int(m_fCrackDeg) @ "rate=" $ m_Door.RotationRate.Yaw @ "default_rate=" $ m_Door.default.RotationRate.Yaw
            @ "leaf=" $ SwingWord(Depth(vEdge) < 0.0) @ "gap_uu=" $ int(GapWidth())
            @ "secs=" $ Secs(Now() - m_fStepAt) @ "widen=" $ m_iWiden);
        if (m_bWidening)
        {
            m_bWidening = false;
            GoStep(4);
            return;
        }
        BeginPeek();
    }
}

//-----------------------------------------------------------------------------
// 3 peek
//-----------------------------------------------------------------------------

function BeginPeek()
{
    local int i;
    local R6Rainbow R;
    local R6RainbowAI AI;
    local vector M;

    GoStep(3);
    m_fThreatFreeAt = Now();
    m_fNextScan = 0.0;
    M = GapMid(m_vHinge.Z + 40.0);
    for (i = 1; i < Team().m_iMemberCount && i < 4; i++)
    {
        R = Team().m_Team[i];
        m_iClip[i] = 0;
        if (R == None || R.EngineWeapon == None)
            continue;
        m_iClip[i] = R.EngineWeapon.NumberOfBulletsLeftInClip();
        AI = R6RainbowAI(R.Controller);
        if (AI != None && AI.Enemy == None)
        {
            // Everyone looks at the gap.
            AI.Focus = None;
            AI.FocalPoint = M + 200.0 * m_vN;
        }
    }
    if (m_bPlantArmed)
        PlantThreat();
}

function PeekTick()
{
    local R6Terrorist T;
    local R6Hostage H;
    local R6Rainbow R;
    local R6RainbowAI AI;
    local int n, i;
    local bool bHeld;

    if (Now() < m_fNextScan)
        return;
    m_fNextScan = Now() + 0.2;
    foreach CA.m_Player.DynamicActors(class'R6Terrorist', T)
    {
        if (!IsThreat(T))
            continue;
        R = SeenBy(T);
        if (R == None)
            continue;
        n++;
        if (SeenIndex(T) < 0)
        {
            m_Seen[m_Seen.Length] = T;
            L("threat", "who=" $ T.Name @ "seen_by=" $ R.Name @ "dist=" $ int(VSize(T.Location - R.Location)) @ "depth=" $ int(Depth(T.Location)));
        }
        // Engage: is a member on him already? If not, hand him to the one who sees him (the AI's own
        // SeePlayer: its rules of engagement and clear-shot check decide).
        bHeld = false;
        for (i = 1; i < Team().m_iMemberCount; i++)
            if (Team().m_Team[i] != None && R6RainbowAI(Team().m_Team[i].Controller) != None && R6RainbowAI(Team().m_Team[i].Controller).Enemy == T)
                bHeld = true;
        if (!bHeld)
        {
            AI = R6RainbowAI(R.Controller);
            if (AI != None)
            {
                AI.SeePlayer(T);
                m_iNudged++;
                L("engage", "member=" $ R.Name @ "target=" $ T.Name @ "nudged=1 enemy_set=" $ (AI.Enemy == T) @ "state=" $ AI.GetStateName());
                if (AI.Enemy == T)
                    m_iEngaged++;
            }
        }
    }
    m_iMaxThreats = Max(m_iMaxThreats, n);
    if (n > 0)
        m_fThreatFreeAt = -1.0;
    else if (m_fThreatFreeAt < 0.0)
        m_fThreatFreeAt = Now();

    // A hostage in sight and a frag ordered: hold.
    foreach CA.m_Player.DynamicActors(class'R6Hostage', H)
    {
        if (!H.IsAlive() || H.m_bExtracted || Depth(H.Location) <= 0.0 || VSize(H.Location - m_vHinge) > 2500.0)
            continue;
        if (SeenBy(H) != None)
            m_iHostages++;
    }
    if (m_iHostages > 0 && m_iSub == 9)
    {
        PeekLog("hostage_hold");
        L("hold", "reason=hostage_frag hostages=" $ m_iHostages);
        CA.Caption(CA.TeamCaption("hostage in sight, frag held"));
        Finish();
        return;
    }
    if (Now() - m_fStepAt >= m_fPeekMin && m_fThreatFreeAt >= 0.0 && Now() - m_fThreatFreeAt >= m_fClearHold)
    {
        PeekLog("clear");
        GoStep(4);
        return;
    }
    if (Now() - m_fStepAt >= m_fPeekMax)
    {
        PeekLog("timeout");
        GoStep(4);
    }
}

function int SeenIndex(R6Terrorist T)
{
    local int i;

    for (i = 0; i < m_Seen.Length; i++)
        if (m_Seen[i] == T)
            return i;
    return -1;
}

function PeekLog(string sResult)
{
    local int i, nShots, nNow;
    local R6Rainbow R;
    local R6RainbowAI AI;
    local string sMembers;

    for (i = 1; i < Team().m_iMemberCount && i < 4; i++)
    {
        R = Team().m_Team[i];
        if (R == None || R.EngineWeapon == None)
            continue;
        nNow = R.EngineWeapon.NumberOfBulletsLeftInClip();
        if (nNow < m_iClip[i])
            nShots += m_iClip[i] - nNow;
        AI = R6RainbowAI(R.Controller);
        if (AI != None)
            sMembers = sMembers $ " " $ R.Name $ ":" $ AI.GetStateName() $ ":enemy=" $ AI.Enemy $ ":fire=" $ AI.bFire;
    }
    m_iThreatKills = 0;
    for (i = 0; i < m_Seen.Length; i++)
        if (m_Seen[i] != None && !m_Seen[i].IsAlive())
            m_iThreatKills++;
    L("peek", "result=" $ sResult @ "threats_seen=" $ m_Seen.Length @ "threats_max=" $ m_iMaxThreats @ "killed=" $ m_iThreatKills
        @ "shots=" $ nShots @ "nudged=" $ m_iNudged @ "engaged=" $ m_iEngaged @ "hostages=" $ m_iHostages
        @ "deg=" $ OpeningDeg() @ "secs=" $ Secs(Now() - m_fStepAt) @ "members=" $ sMembers);
}

//-----------------------------------------------------------------------------
// 4 throw
//-----------------------------------------------------------------------------

// The member with the ordered grenade, and the weapon group it is in.
function R6Rainbow FindThrower(out R6EngineWeapon W)
{
    local int i, g;
    local R6Rainbow R;
    local R6EngineWeapon X;

    for (i = 1; i < Team().m_iMemberCount; i++)
    {
        R = Team().m_Team[i];
        if (R == None || R.m_bIsPlayer || !R.IsAlive())
            continue;
        for (g = 3; g <= 4; g++)
        {
            X = R.GetWeaponInGroup(g);
            if (X != None && X.HasAmmo() && X.HasBulletType(BulletName(m_iSub)))
            {
                W = X;
                return R;
            }
        }
    }
    return None;
}

// Traces the grenade's flight from P0 with velocity V until it is 96 uu past the door plane. Returns
// "" when clear, else what blocks it.
function string ArcBlock(Pawn Thrower, vector P0, vector V, out float fAtDepth)
{
    return class'SmartTargetDoorKit'.static.ArcBlock(Thrower, m_Door, m_vN, P0, V, fAtDepth);
}

function ThrowTick()
{
    local R6EngineWeapon W;
    local R6Weapons RW;
    local R6RainbowAI AI;
    local vector P0, M, vDir, vTarget;
    local rotator rAim;
    local float fSpeed, fAt;
    local string sBlock;
    local Actor A;

    m_Thrower = FindThrower(W);
    if (m_Thrower == None || W == None)
    {
        L("throw", "failed=no_grenade grenade=" $ m_sGrenade);
        BeginFlood();
        return;
    }
    RW = R6Weapons(W);
    AI = R6RainbowAI(m_Thrower.Controller);
    if (RW == None || RW.m_pBulletClass == None || AI == None)
    {
        L("throw", "failed=no_bullet_class weapon=" $ W.Name);
        BeginFlood();
        return;
    }
    P0 = m_Thrower.GetHandLocation();
    M = GapMid(P0.Z);
    vDir = M - P0;
    vDir.Z = 0.0;
    vDir = Normal(vDir);
    // Through the gap's middle, on to the floor about 2.6 m past it (the native aims at 75% of that).
    vTarget = M + 260.0 * vDir;
    vTarget.Z = m_Thrower.Location.Z - m_Thrower.CollisionHeight;
    fSpeed = W.GetMuzzleVelocity();
    rAim = AI.FindGrenadeDirectionToHitActor(None, vTarget, fSpeed);
    sBlock = ArcBlock(m_Thrower, P0, fSpeed * vector(rAim), fAt);
    // A pawn in the line (the player, a teammate): widening the door does not help; give him 1.5 s to
    // move, then throw anyway. The door or the frame in the line: widen the crack 10 deg and look again.
    if (Left(sBlock, 5) == "pawn:")
    {
        if (m_fPawnWaitAt <= 0.0)
        {
            m_fPawnWaitAt = Now();
            L("throw_wait", "blocked_by=" $ sBlock @ "at_depth=" $ int(fAt) @ "thrower=" $ m_Thrower.Name);
        }
        if (Now() - m_fPawnWaitAt < 1.5)
            return;
    }
    else if (sBlock != "" && m_fCrackDeg < m_fCrackMax)
    {
        L("widen", "from=" $ int(m_fCrackDeg) @ "to=" $ int(FMin(m_fCrackDeg + 10.0, m_fCrackMax)) @ "blocked_by=" $ sBlock @ "at_depth=" $ int(fAt) @ "thrower=" $ m_Thrower.Name);
        m_fCrackDeg = FMin(m_fCrackDeg + 10.0, m_fCrackMax);
        m_iWiden++;
        m_bWidening = true;
        BeginCrack();
        return;
    }
    A = W.Spawn(RW.m_pBulletClass, W, , P0, rAim);
    m_Grenade = R6Grenade(A);
    if (m_Grenade == None)
    {
        L("throw", "failed=spawn thrower=" $ m_Thrower.Name);
        BeginFlood();
        return;
    }
    m_Grenade.Instigator = m_Thrower;
    m_Grenade.SetSpeed(fSpeed);
    W.m_iNbBulletsInWeapon--;
    if (W.m_iNbBulletsInWeapon == 0)
        Team().UpdateTeamGrenadeStatus();
    m_fThrowAt = Now();
    m_fFuse = m_Grenade.m_fExplosionDelay;
    if (m_fFuse <= 0.0)
        m_fFuse = 2.0;
    m_vGrenadeLast = m_Grenade.Location;
    L("throw", "grenade=" $ m_sGrenade @ "thrower=" $ m_Thrower.Name @ "from_depth=" $ int(Depth(m_Thrower.Location)) @ "from_lat=" $ int(Lateral(m_Thrower.Location))
        @ "crack_deg=" $ OpeningDeg() @ "deg_max_before=" $ m_iDegMaxBefore @ "arc=" $ ArcWord(sBlock) @ "arc_at_depth=" $ int(fAt) @ "widen=" $ m_iWiden
        @ "speed=" $ int(fSpeed) @ "pitch=" $ (rAim.Pitch & 65535) @ "fuse=" $ Secs(m_fFuse));
    CA.Caption(CA.TeamCaption(m_sGrenade $ " out"));
    GoStep(5);
}

static function string ArcWord(string sBlock)
{
    if (sBlock == "")
        return "clear";
    return "blocked:" $ sBlock;
}

//-----------------------------------------------------------------------------
// 5 fuse, 6 flood, 7 entry
//-----------------------------------------------------------------------------

function FuseTick()
{
    if (m_Grenade != None && !m_Grenade.bDeleteMe)
        m_vGrenadeLast = m_Grenade.Location;
    if (Now() - m_fThrowAt >= m_fFuse + 0.1 || m_Grenade == None || m_Grenade.bDeleteMe)
    {
        m_fBangAt = Now();
        L("bang", "grenade=" $ m_sGrenade @ "at_depth=" $ int(Depth(m_vGrenadeLast)) @ "at_lat=" $ int(Lateral(m_vGrenadeLast)) @ "in_room=" $ (Depth(m_vGrenadeLast) > 16.0)
            @ "deg=" $ OpeningDeg() @ "secs=" $ Secs(Now() - m_fThrowAt));
        BeginFlood();
    }
}

function BeginFlood()
{
    local R6Rainbow Front;

    Front = Team().m_Team[1];
    m_fFloodAt = Now();
    // Fully open, fast, then the stock Clear (no door step left in it: the door is opening).
    m_Door.OpenDoor(Front, m_Door.default.RotationRate.Yaw * 2);
    m_Q.aQueryTarget = m_Door;
    Team().TeamActionRequestFromRoseDesVents(m_Q, 6, -1);
    L("flood", "deg=" $ OpeningDeg() @ "after_bang=" $ Secs(Now() - m_fBangAt) @ "order=Clear");
    CA.Caption(CA.TeamCaption("Go, go, go"));
    GoStep(6);
}

function FloodTick()
{
    if (OpeningDeg() >= Min(80, m_Door.m_iMaxOpeningDeg - 5) || !m_Door.m_bIsDoorClosed)
    {
        m_fOpenAt = Now();
        L("door_open", "deg=" $ OpeningDeg() @ "secs=" $ Secs(Now() - m_fFloodAt));
        GoStep(7);
    }
    else if (Now() - m_fStepAt > 4.0)
    {
        L("door_open", "timeout=1 deg=" $ OpeningDeg());
        GoStep(7);
    }
}

function EntryTick(float fDt)
{
    local int i, nIn, nAlive;
    local R6Rainbow R;
    local float s, lat, fLongest;

    for (i = 1; i < Team().m_iMemberCount && i < 4; i++)
    {
        R = Team().m_Team[i];
        if (R == None || !R.IsAlive())
            continue;
        nAlive++;
        s = Depth(R.Location);
        lat = Lateral(R.Location);
        if (s > 48.0)
        {
            nIn++;
            if (m_fFirstInAt <= 0.0)
            {
                m_fFirstInAt = Now();
                m_sFirstIn = string(R.Name);
                L("entry", "first=" $ R.Name @ "after_flood=" $ Secs(Now() - m_fFloodAt));
            }
        }
        else if (s > -48.0 && lat > -16.0 && lat < 144.0)
            m_fDwell[i] += fDt;
    }
    m_iMaxIn = Max(m_iMaxIn, nIn);
    if ((nAlive > 0 && nIn == nAlive) || Now() - m_fStepAt > 15.0)
    {
        for (i = 1; i < 4; i++)
            fLongest = FMax(fLongest, m_fDwell[i]);
        L("outcome", "inside=" $ nIn $ "/" $ nAlive @ "max_inside=" $ m_iMaxIn @ "first_in=" $ m_sFirstIn @ "all_in_after_flood=" $ Secs(Now() - m_fFloodAt)
            @ "max_doorway_dwell=" $ Secs(fLongest) @ "threats_killed=" $ m_iThreatKills @ "total=" $ Secs(Now() - m_fStartAt));
        CA.Caption(CA.TeamCaption("room entered"));
        Finish();
    }
}

//-----------------------------------------------------------------------------
// Test scaffolding (CqbPlantThreat_EX): the nearest live terrorist is moved in sight of the crack,
// 2-3 m past the gap, facing it. Nothing in a normal game calls it.
//-----------------------------------------------------------------------------

function PlantThreat()
{
    local R6Terrorist T, Best;
    local R6Rainbow Front;
    local vector vEye, M, vDir, vSpot;
    local float f, fBest, fDist;
    local bool bOk;

    m_bPlantArmed = false;
    Front = Team().m_Team[1];
    if (Front == None)
        return;
    fBest = 1000000.0;
    foreach CA.m_Player.DynamicActors(class'R6Terrorist', T)
    {
        if (!T.IsAlive() || T.m_bIsKneeling)
            continue;
        f = VSize(T.Location - m_vHinge);
        if (f < fBest)
        {
            fBest = f;
            Best = T;
        }
    }
    if (Best == None)
    {
        L("test_plant", "none");
        return;
    }
    vEye = Eye(Front);
    M = GapMid(vEye.Z);
    vDir = M - vEye;
    vDir.Z = 0.0;
    vDir = Normal(vDir);
    for (fDist = 260.0; fDist >= 120.0 && !bOk; fDist -= 70.0)
    {
        vSpot = M + fDist * vDir;
        vSpot.Z = m_vHinge.Z + Best.CollisionHeight;
        if (CA.m_Player.FastTrace(vSpot, vEye))
            bOk = Best.SetLocation(vSpot);
    }
    if (bOk)
        Best.SetRotation(rotator(-vDir));
    L("test_plant", "who=" $ Best.Name @ "ok=" $ bOk @ "depth=" $ int(Depth(Best.Location)) @ "visible=" $ CA.m_Player.FastTrace(Best.Location + vect(0,0,20), vEye));
}

defaultproperties
{
    m_fPeekMin=1.2
    m_fPeekMax=6.0
    m_fClearHold=0.75
    m_fCrackStart=25.0
    m_fCrackMax=75.0
    m_fRateDiv=3.0
}
