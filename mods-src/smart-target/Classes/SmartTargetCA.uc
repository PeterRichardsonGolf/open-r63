//=============================================================================
// SmartTargetCA: the command-rose interaction, plus "order anywhere".
//
// The game fills the player's circumstantial-action query every tick. When the crosshair is
// on something with no orders (a wall, a corner, the far end of a corridor), the query has
// no action and the rose never opens. This class runs after that update, every frame in
// PostRender, and when the query is empty it finds a walkable point near the crosshair and
// fills the query the way the game does for a floor target. The rose, its entries and the
// order code are the game's own.
//
// Where the point comes from, in order:
//   1. The crosshair trace hits a floor-like surface: that point.
//   2. It hits a wall or ceiling: step off the surface along its normal, then along the
//      way back to the player, and drop to the floor from each spot.
//   3. It hits nothing: drop to the floor from the end of the trace.
//   4. Nothing found: the nearest navigation point close to where the trace ended.
// Anything the game already has orders for (pawns, doors, ladders, devices) is left alone.
//=============================================================================
class SmartTargetCA extends R6InteractionCircumstantialAction config;

var bool    m_bSmartActive;     // the query was filled by us on the last frame
var float   m_fSmartFilledAt;   // Level.TimeSeconds of that fill
var vector  m_vSmartPoint;      // the point we resolved
var bool    m_bHavePoint;
var float   m_fNextResolve;     // resolving is throttled, filling the query is not
var int     m_iLogBudget;
var int     m_iContactStamp;
var float   m_fNextContactScan;
var float   m_fContactClosedAt;
var bool    m_bOnlyHit;
var bool    m_bCmdKeyDown;
var bool    m_bTeamKeyDown;     // the SmartTeamRose key is held
var bool    m_bWheelKeyDown;    // the SmartCmdWheel key is held
var string  m_sRoseAlias;       // the alias whose key opened the team rose (its release fires)
var vector  m_vMoveWant;        // the last team move the mod sent, for RetryMove
var float   m_fMoveSentAt;
var float   m_fRetryAt;
var int     m_iMoveTry;
var string  m_sVoiceKind;       // the last order voiced, for the rate limit (SmartTargetVoice)
var float   m_fVoiceAt;
var bool    m_bPadHint;         // the SmartPadHint key is held: the pad is in use, hints name pad inputs
var int     m_iScopeTeam;       // the order wheel's scope: 0 the own team, 1 to 3 Green, Red, Gold
var string  m_sTeamSig;         // the teams' state as last logged (LogTeams)
var float   m_fNextTeamLog;
var bool    m_bTeamRoseOpen;    // the vanilla team rose was opened by that key
var bool    m_bDoorRoseHandled; // a held Action opened the player's door rose: skip the vanilla release
var float   m_fActionDownAt;
var SmartTargetDoorRose m_DoorRoseRef;
var string  m_sHud;             // short feedback text in the team colour
var float   m_fHudUntil;
var R6IORotatingDoor m_StackedDoor;   // the door the team was last told to stack at
var vector  m_vStackPoint;
var R6IORotatingDoor m_CheckDoor;    // the door whose check runs now (its steps are SmartTargetBreach's)
var R6RainbowTeam m_CheckTeam;       // and the team that does it
var R6IORotatingDoor m_ReadyDoor;    // the shut door the team stands stacked at, its trap scan done
var R6RainbowTeam m_ReadyTeam;
var int     m_iReadyDeg;             // the leaf's angle then: 0, or ajar as the team found it
var int     m_iReadyAction;          // that team's stock action bits then (a later one is another order)
var bool    m_bTapNext;              // a second door tap came during the check: it goes in once the check is over
var bool    m_bTapNextFast;
var float   m_fCheckAt;              // when the check was ordered
var bool    m_bCheckForceCrack;
var R6IORotatingDoor m_TrapWaitDoor; // Defuse Trap waits here for the player to leave the doorway
var R6RainbowTeam m_TrapWaitTeam;
var vector  m_vTrapWaitInto;         // into the room, seen from the team
var float   m_fTrapWaitAt;
var float   m_fTrapWaitAsk;          // when the caption goes up again
var R6Rainbow m_TrapWaitPawn;        // the man the player was at the order
var int     m_iTrapWaitAction;       // the team's stock action bits then, and whether it was held apart from him or
var bool    m_bTrapWaitApart;        // waited for Zulu: a change is another order (TrapWaitReplaced)
var bool    m_bTrapWaitZulu;
var float   m_fTapDroppedAt;         // when a remembered tap was dropped: a caption of that instant says so too
var R6IORotatingDoor m_CloseJobDoor;   // our Close at a door that swings toward the team: the closer first steps out of the arc
var R6Rainbow m_Closer;
var R6RainbowTeam m_CloseTeam;     // the team whose closer it is (a team switch drops the job)
var bool    m_bLegendShown;        // the pad's Wire Defusal legend is drawn (logged on each change)
var bool    m_bDefuseWasUp;        // the panel's bit at the last frame
var bool    m_bTestLegend;         // test aid (CmdDefuseLegend_EX): the legend is drawn without a panel
var bool    m_bDefusePad;          // the pad was in use when the panel came up (latched while it is up)
var float   m_fPadHintAt;          // the last time the pad hint was held
var float   m_fCloseAt;
var int     m_iCloseStep;
var vector  m_vCloseSpot;
var SmartTargetBreach m_Breach[3];  // breach slice A: the running door order of each team (SmartTargetBreach)
var bool    m_bBreachZuluNext;     // test scaffolding (CmdBreachZulu_EX): the next console breach order goes on Zulu
var R6IORotatingDoor m_BreachTestDoor; // test scaffolding (CmdBreachSetup_EX): the door the console orders use
var string  m_sStatus;             // unused (kept for saved state)
var Font    m_TextFont[6];     // the HUD text ladder (SmartTargetText), loaded on first use
var bool    m_bTextFontsTried;
var string  m_sStatusOf[3];        // each team's breach status line (caps), drawn while that team is the player's and its order runs
var int     m_iBreachTestKill;     // test scaffolding (CmdBreachKillWorker_EX)
var int     m_iBreachTestZulu;     // test scaffolding (CmdBreachZuluOnPlace_EX)
var int     m_iBreachTestGo;       // test scaffolding (CmdBreachGoWatch_EX)
var int     m_iBreachTestStay;     // test scaffolding (CmdBreachSetterStay_EX)
var int     m_iBreachTestPossess;  // test scaffolding (CmdPossessOnDraw_EX / OnShot / OnBack)
var int     m_iBreachTestFreeze;   // test scaffolding (CmdBreachFreeze_EX): the next order's approach never runs
var SmartTargetFast m_Fast;        // the Fast tokens (one per team)
var R6RainbowTeam m_ApprTeam;      // the approach watch: the team of a door or breach order
var string  m_sApprOrder;          // its order, for the `[Cmd] approach` line
var bool    m_bApprFast;           // it went out with Fast
var float   m_fApprAt;             // when it went out
var float   m_fApprMovedAt;        // the last time an AI member of the team moved
var float   m_fApprSpeedMax;       // the top ground speed of an AI member (uu/s)
var int     m_iApprMove[4];        // frames each member (team index) moved
var int     m_iApprRun[4];         // of those, frames he ran (not walking)
var SmartTargetDeviceRetry m_DeviceRetry;  // a second try for a refused order on a device
var SmartTargetCQB m_Cqb;           // SPIKE: the closed-door Open, Grenade & Clear as a crack-peek-throw-flood entry
var float   m_fTestOpenWheelDoorAt;  // test scaffolding (CmdOpenWheelDoor_EX): swing the wheel's door at this time  // test scaffolding (CmdCheckCrack_EX): ignore a carried heartbeat sensor
var float   m_fTagMargin;        // uu above the head point for the group tag
var float   m_fBodyRadius;       // a pick must be this near the head, chest or pelvis (uu)
var float   m_fWeaponZoneX;      // half width, in screen widths, of the weapon zone round x = 0.61
var float   m_fWeaponZoneY;      // the weapon zone is below this fraction of the screen height
var float   m_fDoorFloorTol;     // vertical reach of "door ahead": under half a storey (144 uu)
var float   m_fDoorAheadRange;  // "nearest door ahead" for the smart command
var float   m_fHoldToOpen;      // how long Action is held at a door before the player rose opens
var vector  m_vDbgHit, m_vDbgNorm, m_vDbgEye, m_vDbgDir;
var vector  m_vOrderPoint;     // diagnostics: the last team order we gave
var float   m_fOrderAt;
var float   m_fOrderNextLog;
var int     m_iOrderLogs;
var array<R6Terrorist> m_Tags;      // tagged terrorists, in tag order
var array<int> m_TagTeam;           // the team each tag belongs to (0: the player's own)
var SmartTargetSearch m_Search;   // the Search order's manager, made by the first order
var SmartTargetDoorZones m_Zones; // the door zone rule (single player), made once the player is in the mission
var bool m_bZoneHudOff;           // the zone indicator disabled (test aid CmdZoneHudHide_EX)
var string m_sZoneAimSig;         // the indicator's last logged state (SmartTargetZoneHud)
var string m_sZoneHudCanvas;      // the canvas size last logged by the indicator
var array<R6RainbowAI> m_Group;   // operators picked for a group order (any team), in pick order
var float   m_fNextGroupSync;
var float   m_fNextWeaponGuard;
var array<R6Rainbow> m_GuardPawn;  // WeaponGuard: a member seen without a usable weapon, and since when
var array<float> m_fGuardSince;
var Actor m_KillBloodActor;      // CmdTestNoTerro_EX: R6ModernHandling's actor whose kill blood is off for a moment
var float m_fKillBloodBackAt;     // when WeaponGuard turns it back on (fix round 1)
var bool m_bTestKit;             // CmdKitBreachGunSelf_EX: TestAmmo re-kits whoever the player has become (NextMember)
var bool m_bTestAmmo;            // CmdTestGodAmmo_EX: TestAmmo keeps the team's weapons full (WeaponGuard calls it)
var float m_fTestAmmoAt;
var array<R6Rainbow> m_SwitchDue;  // SwitchWhenFree: members waiting for their change to end, and the group wanted
var array<int> m_iSwitchTo;
var array<float> m_fSwitchAt;
var R6IORotatingDoor m_GroupDoor; // the door the group was last stacked at
var vector  m_vGroupStack;        // its stack point
var bool    m_bBreachPending;     // the front member has opened the door; the group goes in at m_fBreachAt
var float   m_fBreachAt;
var R6IORotatingDoor m_GroupCheckDoor; // the group checks this door once its front member stands there (GroupCheckTick)
var R6IORotatingDoor m_GroupScanDoor; // the door this group has scanned for traps since it was sent there (GroupLook)
var bool    m_bGroupCheckTraps;   // the trap scan alone
var float   m_fGroupCheckAt;      // when that check was ordered
var bool    m_bGroupSent;         // the group has had an order: the next new pick starts a fresh group
var bool    m_bNewPickRestarts;   // default true: see GroupToggle
var array<R6RainbowTeam> m_HeldTeams; // the teams put on hold for the group order of m_fHeldAt
var float   m_fHeldAt;
var Actor   m_SnapActor;          // what the crosshair was on when the pad's LB was tapped (SmartAim)
var float   m_fSnapAt;
var bool    m_bSnapActive;        // a command is running on the snapshot below
var vector  m_vSnapEye;
var rotator m_rSnapView;
var vector  m_vAimEye, m_vAimDir, m_vAimHit;   // the last actor pick, for the log
var Actor   m_AimHitActor;
var float   m_fSnapMax;           // a snapshot older than this is ignored
var config bool bVoiceSpy;         // test aid: log every member voice (SmartTargetVoiceSpy)
var config bool bCaptions;        // team order and check captions on the HUD line (on by default)
var config bool m_bNoTags;        // NoHUD_EX: the selection tags are hidden
var bool    m_bGoKeyDown;         // the go-rose key (the TEAM page's) is down: one toggle per press
var config string TeamOrderPlan;  // test aid (CmdTeamOrder_EX): "code:mask[:z],..." one TEAM line per press
var int     m_iTeamPlanAt;        // the next TeamOrderPlan item
var int     m_iTeamProbeN;        // CmdTeamProbe_EX lines so far
var SmartTargetCmdCtx m_TeamX;    // the test aids' TEAM page context
var array<int>    m_ZqCode;       // TEAM lines queued on Zulu (RMB / LT on a line): the line's code,
var array<int>    m_ZqMask;       // the team slots still waiting for it,
var array<string> m_ZqLabel;      // and its label. Per controller: a new mission starts empty.
var config array<string> TrapClasses;   // door trap class names (exact), SmartTargetDoorKit.ScanTraps
var config float StallSecs;       // an order whose target still offers the same action this long after: a stall line
var array<R6IORotatingDoor> m_TrapDoors;   // doors a scan found trapped (dies with the controller)
var Actor   m_StallTarget;        // the stall watch: the target of the last object order,
var int     m_iStallAction;       // the team action it was given,
var string  m_sStallLabel;        // its label,
var float   m_fStallAt;           // and when it went out (0: no watch)
var R6IORotatingDoor m_TestTrapDoor;    // test aid: the door CmdTrapPlace_EX trapped
var config string ComplyHudClass; // Dynamic Ops' HUD interaction, whose Compliance key the Comply order presses
var config string ComplySettingsClass; // the class whose config ComplianceKey is that key (Dynamic Ops' DynamicSettings)
var EInputKey m_ComplyKey;        // the Compliance key read from ComplySettingsClass (IK_None: none)
var bool    m_bComplyKeyRead;
var bool    m_bComplyPending;     // Comply ordered: sent once the menus are down (DeferredTick)
var config bool bMenuSpy;          // test aid: log each change of the menu flags while the game runs (fix pass 2, I3)
var config bool bFitCheck;         // test aid: the command list's fit check at each open (SmartTargetCmdList.FitCheck)
var string  m_sMenuSpy;           // the last logged menu flags
var int     m_iTestKillSlot;      // test aid (CmdTeamKillSoon_EX): the team slot DeferredTick kills, -1 none
var float   m_fTestKillAt;
var float   m_fComplyAt;
var R6Terrorist m_selTer;         // SnipersTag_EX: the tagged terrorist
var R6Terrorist m_tempTer;        // flashes for a second after the tag
var float   m_fLastTagTime;
var array<R6RainbowAI> m_Snipers; // snipers sent at m_selTer
var float   m_fNextTwiHide;
var float   m_TagX[16], m_TagY[16], m_TagW[16], m_TagH[16];   // the boxes drawn last frame, tag 0..15
var int     m_iTagShown[16];

var float   m_fResolveInterval;
var float   m_fFloorNormalZ;    // surfaces at least this level count as floor (0.7 is 45 degrees)
var float   m_fDropDistance;    // how far below a candidate we look for floor
var float   m_fNavSnapRadius;   // last resort: nearest navigation point within this
var float   m_fNavOkRadius;     // a point this close to a navigation point is left alone
var float   m_fNavMaxSnap;      // otherwise snapped to a node at most this far away
var float   m_fDbgNav;
var Texture m_TexBox;           // a plain white square for the tag boxes and the foot ring
var bool    m_bTexBoxTried;
var float   m_fMaxAbove;        // a point this far above the player's centre is another level
var float   m_fMaxBelow;
var float   m_fFirstStep;       // how far off the surface the first candidate is
var float   m_fSecondStep;
var float   m_fThirdStep;

//-----------------------------------------------------------------------------
// Smart point search
//-----------------------------------------------------------------------------

// Floor straight below a spot. True and the floor point when there is walkable floor.
function bool FloorBelow(vector vFrom, out vector vPoint)
{
    local vector vHit, vNorm;
    local Actor A;

    A = m_Player.m_pawn.Trace(vHit, vNorm, vFrom - vect(0,0,1) * m_fDropDistance, vFrom, false);
    if (A == None || vNorm.Z < m_fFloorNormalZ)
        return false;

    vPoint = vHit;
    return true;
}

// One candidate: step fStep along vDirFlat from just off the surface, if the way is clear,
// then drop to the floor.
function bool TryStep(vector vHit, vector vNorm, vector vDirFlat, float fStep, out vector vPoint)
{
    local vector vStart, vCand, vH, vN;
    local Actor A;

    vStart = vHit + vNorm * 4.0;
    vCand = vStart + vDirFlat * fStep;

    A = m_Player.m_pawn.Trace(vH, vN, vCand, vStart, false);
    if (A != None)
        return false;

    return FloorBelow(vCand, vPoint);
}

// Distance to the nearest navigation point that has floor below it (-1 if none within
// m_fNavMaxSnap), and that floor point.
function float NearestNavDist(vector vNear, out vector vFloor)
{
    local NavigationPoint N, Best;
    local float fD, fBest;

    fBest = m_fNavMaxSnap + 1.0;
    for (N = m_Player.Level.NavigationPointList; N != None; N = N.nextNavigationPoint)
    {
        fD = VSize(N.Location - vNear);
        if (fD < fBest)
        {
            fBest = fD;
            Best = N;
        }
    }
    if (Best == None || !FloorBelow(Best.Location + vect(0,0,16), vFloor))
        return -1.0;
    return fBest;
}

function bool NearestNavFloor(vector vNear, out vector vPoint)
{
    local NavigationPoint N, Best;
    local float fD, fBest;

    fBest = m_fNavSnapRadius;
    for (N = m_Player.Level.NavigationPointList; N != None; N = N.nextNavigationPoint)
    {
        fD = VSize(N.Location - vNear);
        if (fD < fBest)
        {
            fBest = fD;
            Best = N;
        }
    }

    if (Best == None)
        return false;

    return FloorBelow(Best.Location + vect(0,0,16), vPoint);
}

// Finds the walkable point for the crosshair. False means leave the game's answer alone
// (nothing found, or the crosshair is on something the game handles itself).
function bool ResolveRaw(out vector vPoint)
{
    local R6Pawn P;
    local vector vEye, vDir, vEnd, vHit, vNorm, vFlat, vBack;
    local Actor A;
    local float fRange;

    P = m_Player.m_pawn;
    vEye = AimEye();
    vDir = vector(AimRot());

    fRange = m_Player.m_fTeamMoveToDistance;
    if (fRange <= 0.0)
        fRange = 6000.0;
    vEnd = vEye + vDir * fRange;

    A = P.Trace(vHit, vNorm, vEnd, vEye, true);
    m_vDbgHit = vHit;
    m_vDbgNorm = vNorm;
    m_vDbgEye = vEye;
    m_vDbgDir = vDir;

    if (A == None)
    {
        // Open air: floor below the end of the trace.
        if (FloorBelow(vEnd, vPoint))
            return true;
        return NearestNavFloor(vEnd, vPoint);
    }

    // The game has orders for these. Never second-guess them.
    if (Pawn(A) != None || R6IActionObject(A) != None || R6ClimbableObject(A) != None || A.IsA('R6ColBox'))
        return false;

    // A floor-like surface the game declined: use the point as is.
    if (vNorm.Z >= m_fFloorNormalZ)
    {
        vPoint = vHit;
        return true;
    }

    // Wall, ceiling or steep slope. Off the surface along its flat normal...
    vFlat = vNorm;
    vFlat.Z = 0.0;
    // ...and back toward the player along the view direction.
    vBack = -vDir;
    vBack.Z = 0.0;

    if (VSize(vFlat) < 0.3)
        vFlat = vBack;     // ceiling or odd normal
    if (VSize(vFlat) < 0.01)
        vFlat = -vector(P.Rotation);   // looking straight up or down
    vFlat = Normal(vFlat);

    if (VSize(vBack) < 0.01)
        vBack = vFlat;
    vBack = Normal(vBack);

    if (TryStep(vHit, vNorm, vFlat, m_fFirstStep, vPoint))  return true;
    if (TryStep(vHit, vNorm, vFlat, m_fSecondStep, vPoint)) return true;
    if (TryStep(vHit, vNorm, vBack, m_fFirstStep * 1.5, vPoint)) return true;
    if (TryStep(vHit, vNorm, vBack, m_fThirdStep, vPoint))  return true;

    return NearestNavFloor(vHit, vPoint);
}

// A move the team rejects (see SmartTargetVoiceGuard): the next fallback point, tried at most four times within two
// seconds of the order. True when a retry was sent (the guard then does not play "can't do that").
function bool RetryMove()
{
    local vector vNav, vP, vFrom;
    local float fNow;
    local int i, k;

    if (m_Player == None || m_Player.m_TeamManager == None || m_Player.m_pawn == None)
        return false;
    fNow = m_Player.Level.TimeSeconds;
    if (m_fMoveSentAt <= 0.0 || fNow - m_fMoveSentAt > 2.0 || m_iMoveTry >= 4)
        return false;
    k = m_iMoveTry;
    m_iMoveTry++;
    vFrom = m_Player.m_pawn.Location;
    if (k == 0)
    {
        if (!NearestNavFloor(m_vMoveWant, vNav))
            vNav = m_vMoveWant;
    }
    else
    {
        vP = vFrom + (m_vMoveWant - vFrom) * (1.0 - 0.25 * k);
        if (!NearestNavFloor(vP, vNav))
            vNav = vP;
    }
    m_fMoveSentAt = fNow;
    m_fRetryAt = fNow;
    m_vOrderPoint = vNav;
    log("[SmartTarget] move retry" @ m_iMoveTry @ "to" @ vNav @ "(wanted" @ m_vMoveWant $ ")");
    m_Player.m_TeamManager.m_iTeamAction = 256;
    m_Player.m_TeamManager.MoveTeamTo(vNav);
    return true;
}

// The team refused an order: an order on a device gets one more try from a spot the man can reach.
function bool RetryDevice(R6Pawn P)
{
    if (m_DeviceRetry == None)
        m_DeviceRetry = new(None) class'SmartTargetDeviceRetry';
    return m_DeviceRetry.Refused(self, P);
}

// Inside the 0.4 s after a retry, the game's repeated acknowledgements are dropped.
function bool RetryingNow()
{
    return m_Player != None && m_fRetryAt > 0.0 && m_Player.Level.TimeSeconds - m_fRetryAt < 0.4;
}

// The mod sent a team move to this point: remember it for RetryMove.
function NoteMove(vector vWant)
{
    m_vMoveWant = vWant;
    m_fMoveSentAt = m_Player.Level.TimeSeconds;
    m_iMoveTry = 0;
}

// ResolveRaw, then drop points that are not on the player's level: a roof or ledge far above,
// or a drop far below, is not somewhere the team should be sent from a crosshair.
function bool ResolvePoint(out vector vPoint)
{
    local vector vFeet, vNavFloor;

    if (!ResolveRaw(vPoint))
        return false;

    vFeet = m_Player.m_pawn.Location;
    if (vPoint.Z > vFeet.Z + m_fMaxAbove || vPoint.Z < vFeet.Z - m_fMaxBelow)
        return false;

    // The team walks there with the game's path finding, which works on navigation points. A
    // point far from every one of them may have no path, so move it to the nearest node's floor.
    m_fDbgNav = NearestNavDist(vPoint, vNavFloor);
    if (m_fDbgNav > m_fNavOkRadius && m_fDbgNav <= m_fNavMaxSnap)
        vPoint = vNavFloor;
    return true;
}

//-----------------------------------------------------------------------------
// Keeping the query filled
//-----------------------------------------------------------------------------

function bool CanOfferOrder()
{
    if (m_Player == None || m_Player.m_pawn == None || m_Player.Pawn == None)
        return false;
    if (m_Player.Level.NetMode != NM_Standalone)
        return false;
    if (!m_Player.Pawn.IsAlive() || m_Player.bOnlySpectator || m_Player.bBehindView)
        return false;
    // Another menu (inventory) is open. Our own rose is allowed.
    if (m_Player.m_bAMenuIsDisplayed && !bVisible)
        return false;
    if (m_Player.m_iPlayerCAProgress > 0 || m_Player.m_bDisplayActionProgress || m_Player.m_bDisplayMessage)
        return false;
    return m_Player.CanIssueTeamOrder();
}

// Fills the query as the game does for a floor target. Always as a team order (not in
// range), so the rose opens even for a point close to the player.
function bool FillQuery(R6CircumstantialActionQuery Q)
{
    local R6AbstractCircumstantialActionQuery QA;
    local float fD;

    Q.aQueryOwner = m_Player;
    Q.aQueryTarget = m_Player;
    Q.bCanBeInterrupted = false;
    Q.fPlayerActionTimeRequired = 0.0;

    fD = VSize(m_vSmartPoint - m_Player.m_pawn.Location);
    if (fD <= m_Player.m_fCircumstantialActionRange)
        fD = m_Player.m_fCircumstantialActionRange + 1.0;

    QA = Q;
    m_Player.R6QueryCircumstantialAction(fD, QA, m_Player);

    return (Q.iHasAction == 1 && Q.iInRange == 0);
}

// Runs once a frame after the game's update. The game's tick has already refreshed the
// query, so iHasAction == 1 on entry means the game found orders itself, unless this is
// the same game tick as our last fill (paused), when it is still our own fill.
function RefreshSmart()
{
    local R6CircumstantialActionQuery Q;

    Q = m_Player.m_CurrentCircumstantialAction;
    if (Q == None)
    {
        m_bSmartActive = false;
        return;
    }

    if (Q.iHasAction == 1)
    {
        if (!(m_bSmartActive && m_fSmartFilledAt == m_Player.Level.TimeSeconds))
            m_bSmartActive = false;
        return;
    }

    m_bSmartActive = false;
    if (!CanOfferOrder())
    {
        m_bHavePoint = false;
        return;
    }

    if (m_Player.Level.TimeSeconds >= m_fNextResolve)
    {
        m_bHavePoint = ResolvePoint(m_vSmartPoint);
        m_fNextResolve = m_Player.Level.TimeSeconds + m_fResolveInterval;

        if (m_bHavePoint && m_iLogBudget > 0)
        {
            m_iLogBudget--;
            log("[SmartTarget] point" @ m_vSmartPoint @ "pawn" @ m_Player.m_pawn.Location @ "eye" @ m_vDbgEye @ "dir" @ m_vDbgDir @ "hit" @ m_vDbgHit @ "normal" @ m_vDbgNorm @ "dist" @ VSize(m_vSmartPoint - m_Player.m_pawn.Location) @ "navdist" @ m_fDbgNav);
        }
    }

    if (!m_bHavePoint)
        return;

    if (FillQuery(Q))
    {
        m_bSmartActive = true;
        m_fSmartFilledAt = m_Player.Level.TimeSeconds;
    }
    else
    {
        Q.iHasAction = 0;
    }
}

function LogTeam()
{
    local int i;
    local string t;

    if (m_Player.m_TeamManager == None)
        return;
    for (i = 0; i < m_Player.m_TeamManager.m_iMemberCount; i++)
        if (m_Player.m_TeamManager.m_Team[i] != None)
            t = t @ i $ ":" $ m_Player.m_TeamManager.m_Team[i].Location @ "d=" $ VSize(m_Player.m_TeamManager.m_Team[i].Location - m_vOrderPoint);
    log("[SmartTarget] team after order" @ t);
}

function PostRender(Canvas C)
{
    if (m_Player != None)
    {
        CheckContact();
        RefreshSmart();
        AddAdvEntries(m_Player.m_CurrentCircumstantialAction);
        if (m_bTeamRoseOpen && m_Player.m_CurrentCircumstantialAction != None)
            m_Player.m_CurrentCircumstantialAction.iInRange = 0;
        CheckDoorRose();
        // Diagnostics: where the team is for a few seconds after a smart order.
        if (m_fOrderAt > 0.0 && m_iOrderLogs < 8 && m_Player.Level.TimeSeconds >= m_fOrderNextLog)
        {
            m_iOrderLogs++;
            m_fOrderNextLog = m_Player.Level.TimeSeconds + 1.5;
            LogTeam();
        }
    }
    Super.PostRender(C);
    if (m_Player != None && m_Player.Level.TimeSeconds >= m_fNextTwiHide)
    {
        m_fNextTwiHide = m_Player.Level.TimeSeconds + 1.0;
        class'SmartTargetAdv'.static.HideTwiIcon(m_Player);
    }
    if (m_Player != None && m_Player.Level.TimeSeconds >= m_fNextGroupSync)
    {
        m_fNextGroupSync = m_Player.Level.TimeSeconds + 0.25;
        GroupSync();
    }
    DrawDefuseLegend(C);
    if (m_Player != None && m_Player.Level.TimeSeconds >= m_fNextWeaponGuard)
    {
        m_fNextWeaponGuard = m_Player.Level.TimeSeconds + 0.25;
        WeaponGuard();
    }
    ZonesTick();
    ZoneHudTick(C);
    GroupBreachTick();
    GroupCheckTick();
    StackCheckTick();
    StallTick();
    BreachTick();
    FastTick();
    ApproachTick();
    CloseJobTick();
    if (m_Cqb != None)
        m_Cqb.Tick();
    if (m_DeviceRetry != None)
        m_DeviceRetry.Tick();
    // (Waits for the wheel to be up: on a loaded machine the arm's 0.6 s can pass before the next key opens it.)
    if (m_fTestOpenWheelDoorAt > 0.0 && m_Player != None && m_Player.Level.TimeSeconds >= m_fTestOpenWheelDoorAt
        && CmdWheel() != None && CmdWheel().bVisible)
    {
        m_fTestOpenWheelDoorAt = 0.0;
        class'SmartTargetCmdTest'.static.OpenWheelDoor(self);
    }
    DrawGroupMarks(C);
    if (m_Player != None && m_Player.m_TeamManager != None && m_sHud != "" && m_Player.Level.TimeSeconds < m_fHudUntil)
        DrawHud(C);
    if (m_Player != None && m_Player.m_TeamManager != None && StatusText() != "")
        DrawStatus(C);
    if (m_Player != None && m_Player.m_TeamManager != None && !bVisible && !m_Player.m_bAMenuIsDisplayed)
        DrawFastArm(C);
    LogTeams();
}

//-----------------------------------------------------------------------------
// The teams' state for the log: each team's condition, the rules of engagement, the tags out and the
// wheel's scope, one line whenever any of it changes. Nothing is drawn.
//-----------------------------------------------------------------------------

function string TeamLetter(int i)
{
    switch (i)
    {
        case 0: return "R";   // the game's team colours: 0 red, 1 green, 2 gold
        case 1: return "G";
    }
    return "Y";
}

function R6RainbowTeam TeamOfSlot(int i)
{
    return R6RainbowTeam(R6AbstractGameInfo(m_Player.Level.Game).GetRainbowTeam(i));
}

// Condition of a team from its members' health (see SmartTargetDecide).
function int TeamCondition(R6RainbowTeam T, out int nMembers)
{
    local int i, nW, nI, nD;

    nMembers = 0;
    if (T == None)
        return 0;
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None)
            continue;
        nMembers++;
        switch (int(T.m_Team[i].m_eHealth))
        {
            case 1: nW++; break;
            case 2: nI++; break;
            case 3: nD++; break;
        }
    }
    return class'SmartTargetDecide'.static.Condition(nMembers, nW, nI, nD);
}

function string RoeLetter(R6RainbowTeam T)
{
    if (T == None)
        return "-";
    switch (int(T.m_eMovementMode))
    {
        case 1: return "I";
        case 2: return "R";
    }
    return "A";
}

function LogTeams()
{
    local int i, n, iCond;
    local R6RainbowTeam T;
    local string sSig, sRoe;
    local float fNow;

    if (m_Player == None || m_Player.m_TeamManager == None || m_Player.Level == None || m_Player.m_pawn == None)
        return;
    fNow = m_Player.Level.TimeSeconds;
    if (fNow >= m_fNextTeamLog)
    {
        m_fNextTeamLog = fNow + 0.25;
        for (i = 0; i < 3; i++)
        {
            T = TeamOfSlot(i);
            iCond = TeamCondition(T, n);
            sSig = sSig $ TeamLetter(i) $ "=" $ class'SmartTargetDecide'.static.ConditionName(iCond) $ " ";
            sRoe = sRoe $ RoeLetter(T);
        }
        sSig = sSig $ "ROE=" $ sRoe $ " tags=" $ m_Tags.Length $ " scope=" $ m_iScopeTeam;
        if (sSig != m_sTeamSig)
        {
            m_sTeamSig = sSig;
            log("[SmartTarget] chips:" @ sSig);
        }
    }
}

// Short feedback text for the smart command, in the team colour, above the action icon.
function DrawHud(Canvas C)
{
    local float fS;
    local Color Col;

    fS = C.SizeX / 800.0;
    Col = m_Player.m_TeamManager.GetTeamColor();
    C.UseVirtualSize(false);
    C.Style = 5;
    C.SetDrawColor(Col.R, Col.G, Col.B, 255);
    FitFont(C, m_sHud, 300.0 * fS, 32.0 * fS);
    DrawTextCenteredInBox(C, m_sHud, C.SizeX / 2.0 - 150.0 * fS, C.SizeY - 118.0 * fS, 300.0 * fS, 32.0 * fS);
}

// No fast-move badge of our own on the team rose: ECT's centre icon for a
// plain fast move is ECT's and still shows. Any other order gets a small "FAST" text instead.
// The pad arms fast by holding Run, and ECT reads Run (bRun) when it queries the action, so Run
// is the one truth: no separate signal from the pad is needed.
function bool FastShown()
{
    return m_Player != None && m_Player.bRun != 0;
}

// Small text in the rose centre while Run is held and the highlighted order is not a plain move
// (a plain move has ECT's own icon).
function DrawFastText(Canvas C, R6CircumstantialActionQuery Query)
{
    local float k;
    local int Id;

    if (!FastShown() || m_iCurrentSubMnuChoice != -1 || m_iCurrentMnuChoice < 0 || m_iCurrentMnuChoice > 3)
        return;
    Id = Query.iTeamActionIDList[m_iCurrentMnuChoice];
    if (Id == 2)
        return;
    k = class'SmartTargetLayout'.static.Scale(C);
    C.Style = 5;
    C.SetDrawColor(255, 255, 255, 255);
    FitFont(C, "FAST", 60.0 * k, 20.0 * k);
    DrawTextCenteredInBox(C, "FAST", C.SizeX / 2.0 - 30.0 * k, C.SizeY / 2.0 - 10.0 * k, 60.0 * k, 20.0 * k);
}

// While the pad has armed a fast smart command (Run held, standing still, no rose): "FAST" above
// the action icon until the command goes out.
function DrawFastArm(Canvas C)
{
    local float fS;

    if (!FastShown() || m_Player.m_pawn == None || VSize(m_Player.m_pawn.Velocity) > 20.0)
        return;
    fS = C.SizeX / 800.0;
    C.UseVirtualSize(false);
    C.Style = 5;
    C.SetDrawColor(255, 255, 255, 255);
    FitFont(C, "FAST", 120.0 * fS, 28.0 * fS);
    DrawTextCenteredInBox(C, "FAST", C.SizeX / 2.0 - 60.0 * fS, C.SizeY - 150.0 * fS, 120.0 * fS, 28.0 * fS);
}

// Remember the smart orders we give, for the diagnostics above.
function PerformCircumstantialAction(eCircumstantialActionPerformer ePerformer)
{
    local R6CircumstantialActionQuery R;
    local int Id;
    local string sRoe;

    R = m_Player.m_RequestedCircumstantialAction;
    if (R != None && m_iCurrentSubMnuChoice == -1 && m_iCurrentMnuChoice >= 0 && m_iCurrentMnuChoice < 4
        && (ePerformer == CACTION_TeamFromList || ePerformer == CACTION_TeamFromListZulu))
    {
        Id = R.iTeamActionIDList[m_iCurrentMnuChoice];
        GroupSync();
        if (Id == class'SmartTargetAdv'.static.CoverId())
        {
            class'SmartTargetCmds'.static.Cover(self);
            return;
        }
        if (Id == class'SmartTargetAdv'.static.RoeId())
        {
            // The game's own exec (the keyboard ROE key): cycles Assault, Infiltrate, Recon.
            sRoe = class'SmartTargetAdv'.static.RoeText(m_Player);
            m_Player.RulesOfEngagement();
            log("[SmartTarget] ROE pick:" @ sRoe @ "->" @ class'SmartTargetAdv'.static.RoeText(m_Player));
            return;
        }
        if (Id == m_Player.eDefaultCircumstantialAction.PCA_TeamMoveTo && R.aQueryTarget == m_Player
            && GroupActive())
        {
            GroupMoveTo();
            return;
        }
    }
    if (m_bSmartActive && m_Player != None && (ePerformer == CACTION_Team || ePerformer == CACTION_TeamFromList))
    {
        m_vOrderPoint = m_vSmartPoint;
        m_fOrderAt = m_Player.Level.TimeSeconds;
        m_fOrderNextLog = m_fOrderAt;
        m_iOrderLogs = 0;
        log("[SmartTarget] order to" @ m_vOrderPoint @ "performer" @ ePerformer @ "choice" @ m_iCurrentMnuChoice);
    }
    // A tap of the game's Action key at something out of reach: the team's default order there.
    if (ePerformer == CACTION_Team)
        BreachCancel(m_Player.m_TeamManager, "order");
    Super.PerformCircumstantialAction(ePerformer);
}

//-----------------------------------------------------------------------------
// The game reads the default location when the action key goes down or up, and keeps it
// as the requested location for the order. It is zero when the game found nothing, and
// other code treats zero as "not placeable" (demolition charges), so give it our point
// only for the duration of the call.
//-----------------------------------------------------------------------------

function ActionKeyPressed()
{
    local vector vSaved;

    m_bIgnoreNextActionKeyRelease = false;   // a click on a rose opened by another key leaves this set
    m_bDoorRoseHandled = false;
    m_fActionDownAt = m_Player.Level.TimeSeconds;
    if (m_Player.m_CurrentCircumstantialAction != None)
        log("[SmartTarget] action down: pawn" @ m_Player.m_pawn.Location @ "target" @ m_Player.m_CurrentCircumstantialAction.aQueryTarget @ "has" @ m_Player.m_CurrentCircumstantialAction.iHasAction @ "inrange" @ m_Player.m_CurrentCircumstantialAction.iInRange);

    if (m_bSmartActive && m_Player != None)
    {
        vSaved = m_Player.m_vDefaultLocation;
        m_Player.m_vDefaultLocation = m_vSmartPoint;
        Super.ActionKeyPressed();
        m_Player.m_vDefaultLocation = vSaved;
    }
    else
        Super.ActionKeyPressed();
}

// An ordinary civilian: the game offers him the hostage's orders (R6Hostage.R6QueryCircumstantialAction) and
// then drops them without a word (R6HostageAI.Order_Process returns for m_bCivilian). Dynamic Ops' own civilian
// answers the Action key (Restrain), so he is not one.
static function bool WontFollow(Actor T)
{
    local R6Hostage H;

    H = R6Hostage(T);
    return H != None && H.m_bCivilian && H.IsAlive() && !H.m_bExtracted && !H.IsA('DynamicCivilian');
}

// The civilian an Action press would order now; None when it does something else (a rose is up, no action on offer).
function Actor CivilianAhead()
{
    local R6CircumstantialActionQuery Q;

    if (bVisible || m_Player == None || m_Player.m_pawn == None || !m_Player.m_pawn.IsAlive())
        return None;
    Q = m_Player.m_CurrentCircumstantialAction;
    if (Q == None || Q.iHasAction != 1 || !WontFollow(Q.aQueryTarget))
        return None;
    return Q.aQueryTarget;
}

function ActionKeyReleased()
{
    local vector vSaved;
    local Actor Civ;

    // The player's door rose took this press; its own handler acts on the release.
    // This interaction gets the Action key first and consumes it, so the release is passed on.
    if (m_bDoorRoseHandled)
    {
        m_bDoorRoseHandled = false;
        if (m_DoorRoseRef != None && m_DoorRoseRef.bVisible)
            m_DoorRoseRef.ReleaseFire();
        return;
    }

    Civ = CivilianAhead();
    if (m_bSmartActive && m_Player != None)
    {
        vSaved = m_Player.m_vDefaultLocation;
        m_Player.m_vDefaultLocation = m_vSmartPoint;
        Super.ActionKeyReleased();
        m_Player.m_vDefaultLocation = vSaved;
    }
    else
        Super.ActionKeyReleased();
    if (Civ != None)
    {
        log("[SmartTarget] action on a civilian:" @ Civ);
        ShowHud(class'SmartTargetCascadeRows'.static.WontFollow());
    }
}

//-----------------------------------------------------------------------------
// The player's own door rose: holding Action at an unlocked door in reach (the game does
// nothing there) opens SmartTargetDoorRose. A tap is still the game's open or close.
// A locked door keeps the game's hold, the lock-pick progress bar.
//-----------------------------------------------------------------------------

function CheckDoorRose()
{
    local R6CircumstantialActionQuery Q;
    local R6IORotatingDoor D;
    local int i;
    local SmartTargetDoorRose Rose;

    if (!m_bActionKeyDown || bVisible || m_bDoorRoseHandled || m_Player == None)
        return;
    if (m_Player.Level.TimeSeconds - m_fActionDownAt < m_fHoldToOpen)
        return;

    Q = m_Player.m_CurrentCircumstantialAction;
    if (Q == None || Q.iHasAction != 1 || Q.iInRange != 1 || Q.bCanBeInterrupted)
        return;

    D = R6IORotatingDoor(Q.aQueryTarget);
    if (D == None || D.m_bIsDoorLocked || m_Player.m_pawn == None || !m_Player.m_pawn.CanInteractWithObjects())
        return;

    for (i = 0; i < m_Player.Player.LocalInteractions.Length; i++)
    {
        Rose = SmartTargetDoorRose(m_Player.Player.LocalInteractions[i]);
        if (Rose != None)
        {
            m_bDoorRoseHandled = true;
            log("[SmartTarget] player door rose opened at" @ D);
            m_DoorRoseRef = Rose;
            Rose.OpenAt(D);
            return;
        }
    }
}

// What the player rose's Open / Close entry does: the game's own player action on the
// current target.
function PlayerDoorAction()
{
    m_Player.SetRequestedCircumstantialAction();
    PerformCircumstantialAction(CACTION_Player);
}

//-----------------------------------------------------------------------------
// The smart command (alias SmartCommand): one tap, no menu, the right team order for what
// the player is looking at. All orders go through the game's own team code, so ECT's fast
// move (Run held) applies to the move and the stack-up.
//   a closed door under the crosshair                 stack up at the door
//   another object with team orders (hostage, ...)   the game's default order for it
//   a closed door within 300 uu ahead                 stack up at that door
//   a floor, wall or corner                           Team Move To (the orders-anywhere point)
//   nothing valid                                     Fall in (RegroupOnMe)
// A second tap at a door the team is stacked at gives the default entry, Open & Clear.
// Stacking is the game's Team Move To to the door's approach point on the player's side: the
// team goes there and holds, ready, without opening. Neither the game nor ECT has a door
// check (pie, peek, snake cam) at that point, so stacking and holding is the whole of it.
//-----------------------------------------------------------------------------

function ShowHud(string S)
{
    SetHud(S);
    RingPad(S);
}

// The caption line. The order that drops a remembered tap captions itself in the same instant, over the tap's own
// caption: its line says both.
function SetHud(string S)
{
    if (m_fTapDroppedAt > 0.0 && m_fTapDroppedAt == m_Player.Level.TimeSeconds)
        S = S $ ", entry dropped";
    m_sHud = S;
    m_fHudUntil = m_Player.Level.TimeSeconds + 1.6;
}

// A team mate (the first live Rainbow after the player, in the player's team) plays the hand signal
// for an order that went out. In first person the player sees the others' signals only.
function HandSignal(string S)
{
    local int i, iSignal;
    local R6Rainbow R;

    iSignal = class'SmartTargetAck'.static.SignalOf(S);
    if (iSignal == 0 || m_Player == None || m_Player.m_TeamManager == None)
        return;
    for (i = 0; i < m_Player.m_TeamManager.m_iMemberCount; i++)
    {
        R = m_Player.m_TeamManager.m_Team[i];
        if (R == None || R == m_Player.m_pawn || !R.IsAlive())
            continue;
        log("[SmartTarget] signal" @ class'SmartTargetAck'.static.SignalName(iSignal) $ ":" @ S @ "by" @ R);
        switch (iSignal)
        {
            case 1: R.PlayCommunicationAnimation(COM_FollowMe); break;
            case 2: R.PlayCommunicationAnimation(COM_Cover); break;
            case 3: R.PlayCommunicationAnimation(COM_Go); break;
            case 4: R.PlayCommunicationAnimation(COM_Regroup); break;
            case 5: R.PlayCommunicationAnimation(COM_Hold); break;
        }
        return;
    }
}

// The pad's pulse for this acknowledgement (see SmartTargetAck). Also logged, for the mission tests.
function RingPad(string S)
{
    local string sKind;
    local int i, iBit;
    local Interaction It;

    sKind = class'SmartTargetAck'.static.KindOf(S);
    iBit = class'SmartTargetAck'.static.BitOf(sKind);
    log("[SmartTarget] ack" @ sKind $ ":" @ S @ "(bit" @ iBit $ ")");
    HandSignal(S);
    if (iBit == 0 || ViewportOwner == None)
        return;
    for (i = 0; i < ViewportOwner.LocalInteractions.Length; i++)
    {
        It = ViewportOwner.LocalInteractions[i];
        if (SmartTargetInstaller(It) != None)
        {
            SmartTargetInstaller(It).Ack(iBit);
            return;
        }
    }
}

function R6IORotatingDoor DoorAhead()
{
    local R6IORotatingDoor D, Best;
    local vector vView, vTo;
    local rotator rView;
    local float fD, fBest;

    // Yaw only, so looking up or down does not change which doors are ahead.
    rView = m_Player.m_pawn.GetViewRotation();
    rView.Pitch = 0;
    rView.Roll = 0;
    vView = vector(rView);
    fBest = m_fDoorAheadRange + 1.0;
    foreach m_Player.AllActors(class'R6IORotatingDoor', D)
    {
        if (!D.m_bIsDoorClosed || D.m_bTreatDoorAsWindow)
            continue;
        // Own floor only: a door straight below or above is not "ahead".
        if (Abs(D.m_vVisibleCenter.Z - m_Player.m_pawn.Location.Z) > m_fDoorFloorTol)
            continue;
        vTo = D.m_vVisibleCenter - m_Player.m_pawn.Location;
        vTo.Z = 0.0;
        fD = VSize(vTo);
        if (fD < fBest && (Normal(vTo) dot vView) > 0.4)
        {
            fBest = fD;
            Best = D;
        }
    }
    return Best;
}

// The approach point on the player's side of the door: the nearer of the door's two R6Door
// nodes (the same ones the game sends a team member to when it opens the door).
function bool StackPointFor(R6IORotatingDoor D, out vector vPoint)
{
    local R6Door Near;
    local float fA, fB;

    if (D.m_DoorActorA != None)
        fA = VSize(D.m_DoorActorA.Location - m_Player.m_pawn.Location);
    else
        fA = 999999.0;
    if (D.m_DoorActorB != None)
        fB = VSize(D.m_DoorActorB.Location - m_Player.m_pawn.Location);
    else
        fB = 999999.0;
    if (fA >= 999999.0 && fB >= 999999.0)
        return false;
    if (fA <= fB)
        Near = D.m_DoorActorA;
    else
        Near = D.m_DoorActorB;
    // A door that swings toward the team sweeps the approach node: the team stacks back from the doorway,
    // beyond the leaf's reach from the hinge, so the crack or the close never meets a pawn.
    if (class'SmartTargetDoorKit'.static.SwingsToward(D, class'SmartTargetDoorKit'.static.IntoRoom(D, m_Player.m_pawn.Location)))
    {
        if (FloorBelow(class'SmartTargetDoorKit'.static.ArcFreeStack(D, m_Player.m_pawn.Location) + vect(0,0,16), vPoint))
            return true;
    }
    return FloorBelow(Near.Location + vect(0,0,16), vPoint);
}

//-----------------------------------------------------------------------------
// Twi's AdvancedCommands (team level, on LB). With that console loaded, the team rose gets extra
// entries in its free sectors. On a floor or wall target: Cover Here (Cover_EX: the selected
// Rainbow watches where you look) in the bottom sector. On every target but a door: ROE (the
// game's RulesOfEngagement, labelled with the live mode) in the left sector. Doors keep their four
// game orders (also a door treated as a window, whose left sector is empty). With Rainbows
// selected, a move goes to them (MoveOut_EX) instead of to your team.
//-----------------------------------------------------------------------------

function AddAdvEntries(R6CircumstantialActionQuery Q)
{
    local bool bFloor;

    if (Q == None || Q.iHasAction != 1 || Q.aQueryTarget == None)
        return;
    if (m_Player.Level.NetMode != NM_Standalone)
        return;
    bFloor = Q.aQueryTarget == m_Player;
    if (bFloor && Q.iTeamActionIDList[2] == 0)
        Q.iTeamActionIDList[2] = class'SmartTargetAdv'.static.CoverId();
    if (Q.aQueryTarget.IsA('R6IORotatingDoor'))
        return;
    // Hold / Follow stays a key command (Hold_EX) and the pad's D-pad down tap.
    if (Q.iTeamActionIDList[3] == 0 && m_Player.m_TeamManager != None)
        Q.iTeamActionIDList[3] = class'SmartTargetAdv'.static.RoeId();
}

// The game's flick picks an entry only when IsValidMenuChoice accepts it, and it reads the query's
// slots at that moment. Our entries are added in PostRender, so add them here too (they only fill
// empty slots): a flick towards ROE or Cover Here must land on it.
function bool IsValidMenuChoice(int iChoice)
{
    if (m_iCurrentSubMnuChoice == -1)
        AddAdvEntries(m_Player.m_CurrentCircumstantialAction);
    return Super.IsValidMenuChoice(iChoice);
}

function bool MenuItemEnabled(int iItem)
{
    local R6CircumstantialActionQuery Q;

    Q = m_Player.m_CurrentCircumstantialAction;
    if (m_iCurrentSubMnuChoice == -1 && Q != None && iItem >= 0 && iItem < 4
        && class'SmartTargetAdv'.static.IsOurId(Q.iTeamActionIDList[iItem]))
        return true;
    return Super.MenuItemEnabled(iItem);
}

// The team rose, round (see SmartTargetLayout), with its labels on the same layout: the game's
// own entries named by their target, ours by SmartTargetAdv.
function DrawRoseDesVents(Canvas C, int iMnuChoice)
{
    class'SmartTargetLayout'.static.DrawRose(C, self, iMnuChoice);
}

function DrawTeamActionMnu(Canvas C, R6CircumstantialActionQuery Query)
{
    local int i, Id;
    local float X, Y, W, H;
    local string S;

    DrawRoseDesVents(C, m_iCurrentMnuChoice);
    C.OrgX = 0;
    C.OrgY = 0;
    C.UseVirtualSize(false);
    if (Query == None || Query.aQueryTarget == None || m_Player.m_TeamManager == None)
        return;
    for (i = 0; i < 4; i++)
    {
        if (m_iCurrentSubMnuChoice == -1)
        {
            Id = Query.iTeamActionIDList[i];
            if (class'SmartTargetAdv'.static.IsOurId(Id))
                S = class'SmartTargetAdv'.static.Label(Id, m_Player);
            else
                S = Query.aQueryTarget.R6GetCircumstantialActionString(Id);
        }
        else
            S = Query.aQueryTarget.R6GetCircumstantialActionString(Query.iTeamSubActionsIDList[m_iCurrentSubMnuChoice * 4 + i]);
        if (MenuItemEnabled(i) && m_iCurrentMnuChoice == i)
            C.DrawColor = m_Player.m_TeamManager.Colors.HUDWhite;
        else
            C.DrawColor = m_Player.m_TeamManager.Colors.HUDGrey;
        C.Style = 3;
        class'SmartTargetLayout'.static.LabelBox(C, i, X, Y, W, H);
        FitFont(C, S, W, class'SmartTargetLayout'.static.LabelRoom(C));
        DrawTextCenteredInBox(C, S, X, Y, W, H);
    }
    DrawFastText(C, Query);
    C.OrgX = 0;
    C.OrgY = 0;
}

// Where the aim is: the player's own view (what the crosshair is on). While a command runs on a
// snapshot (the pad's LB tap sampled it before the double-tap window), that.
function vector AimEye()
{
    if (m_bSnapActive)
        return m_vSnapEye;
    return m_Player.m_pawn.Location + m_Player.m_pawn.EyePosition();
}

function rotator AimRot()
{
    if (m_bSnapActive)
        return m_rSnapView;
    return m_Player.m_pawn.GetViewRotation();
}

// The pad's LB tap (SmartAim key): sample what the crosshair is on now. The tap's command goes out
// a double-tap window later and uses this.
function TakeAimSnapshot()
{
    if (m_Player == None || m_Player.m_pawn == None)
        return;
    m_vSnapEye = m_Player.m_pawn.Location + m_Player.m_pawn.EyePosition();
    m_rSnapView = m_Player.m_pawn.GetViewRotation();
    m_fSnapAt = m_Player.Level.TimeSeconds;
    m_SnapActor = ActorAhead();
    log("[SmartTarget] aim snapshot: ray from" @ m_vAimEye @ "dir" @ m_vAimDir @ "hit" @ m_AimHitActor @ "at" @ m_vAimHit);
}

// Point-to-ray distance, for judging whether the crosshair is on a body.
function float RayDist(vector vPoint, vector vStart, vector vDir)
{
    local vector vTo;

    vTo = vPoint - vStart;
    return VSize(vTo - vDir * (vTo dot vDir));
}

// The sample points of a body: head, chest, pelvis (the bones the model really has, standing,
// crouched or prone), falling back to the collision cylinder when a bone is not fetched.
function vector BodyPoint(Pawn P, int i)
{
    local vector v;

    switch (i)
    {
        case 0:
            v = P.GetBoneCoords('R6 Head', true).Origin;
            if (VSize(v) < 1.0 || VSize(v - P.Location) > P.CollisionHeight * 2.0)
                v = P.Location + vect(0,0,1) * P.CollisionHeight * 0.85;
            return v;
        case 1:
            v = P.GetBoneCoords('R6 Spine1', true).Origin;
            if (VSize(v) < 1.0 || VSize(v - P.Location) > P.CollisionHeight * 2.0)
                v = P.Location + vect(0,0,1) * P.CollisionHeight * 0.45;
            return v;
    }
    v = P.GetBoneCoords('R6 Pelvis', true).Origin;
    if (VSize(v) < 1.0 || VSize(v - P.Location) > P.CollisionHeight * 2.0)
        v = P.Location;
    return v;
}

// Is the ray near the visible body? The pawn's collision cylinder is wider than the model, so a ray
// that passes beside the feet still "hits" it; only a ray within a body radius of the head, chest
// or pelvis counts as aimed at the operative.
function bool NearBody(Pawn P, vector vStart, vector vDir)
{
    local int i;

    for (i = 0; i < 3; i++)
        if (RayDist(BodyPoint(P, i), vStart, vDir) <= m_fBodyRadius)
            return true;
    return false;
}

// The actor under the crosshair (pawns included), up to the team-order range, on the same ray as the
// smart point (the pawn's view rotation). A Rainbow hit by the cylinder only, not near the body, is
// not a pick.
function Actor ActorAhead()
{
    local vector vStart, vEnd, vHit, vNorm, vDir;
    local Actor A;

    if (m_Player.m_pawn == None)
        return None;
    vStart = AimEye();
    vDir = vector(AimRot());
    vEnd = vStart + vDir * 6000.0;
    A = m_Player.m_pawn.Trace(vHit, vNorm, vEnd, vStart, true);
    m_vAimEye = vStart;
    m_vAimDir = vDir;
    m_vAimHit = vHit;
    m_AimHitActor = A;
    if (R6Rainbow(A) != None && !NearBody(Pawn(A), vStart, vDir))
    {
        log("[SmartTarget] pick: the ray hit" @ A @ "only by its collision cylinder, not near the body: ignored");
        m_AimHitActor = None;
        return None;
    }
    return A;
}

// The point Cover looks at: the world under the crosshair, the end of the ray when it hits nothing.
function vector CoverPoint()
{
    local vector vStart, vEnd, vHit, vNorm;
    local Actor A;

    vStart = AimEye();
    vEnd = vStart + vector(AimRot()) * 6000.0;
    A = m_Player.m_pawn.Trace(vHit, vNorm, vEnd, vStart, false);
    if (A == None)
        return vEnd;
    return vHit;
}

function SendMoveTo(R6CircumstantialActionQuery Q, vector vPoint)
{
    Q.aQueryTarget = m_Player;
    m_Player.m_vRequestedLocation = vPoint;
    m_vOrderPoint = vPoint;
    m_fOrderAt = m_Player.Level.TimeSeconds;
    m_fOrderNextLog = m_fOrderAt;
    m_iOrderLogs = 0;
    m_Player.m_TeamManager.TeamActionRequest(Q);
}

// The order wheel's grenade breach at the door the team is stacked at: the same request the second
// LB tap makes (Open and clear), with the grenade sub-action the game's door query lists (9 frag,
// 10 gas, 11 flash, 12 smoke). Not stacked, or the lead too far from the stack point: the plain command.
function BreachWithGrenade(int iSub)
{
    local R6CircumstantialActionQuery Q;

    Q = m_Player.m_CurrentCircumstantialAction;
    if (m_StackedDoor == None || Q == None || Q.iHasAction != 1 || m_Player.m_TeamManager.m_Team[1] == None
        || VSize(m_Player.m_TeamManager.m_Team[1].Location - m_vStackPoint) >= 200.0)
    {
        SmartCommand();
        return;
    }
    Q.aQueryTarget = m_StackedDoor;
    ShowHud("Open and clear, grenade");
    log("[SmartTarget] smart command: grenade breach" @ iSub @ "at" @ m_StackedDoor);
    m_Player.m_TeamManager.TeamActionRequestFromRoseDesVents(Q, m_StackedDoor.eDoorCircumstantialAction.CA_OpenGrenadeAndClear, iSub);
    m_StackedDoor = None;
}

// Stacks the team at door D (skipped when it stands there already), then its front man steps to the side of the door
// as in the breach Peek and checks it (SmartTargetBreach's steps). bTrapsOnly: the trap scan alone, the door stays
// shut (the first door tap, the list's Check for Traps); else the scan and then a look (the list's Stack & Check).
function StackAt(R6CircumstantialActionQuery Q, R6IORotatingDoor D, bool bTrapsOnly)
{
    local R6RainbowTeam T;
    local SmartTargetBreach B;
    local string sKey, sWhy;
    local bool bThere;
    local vector vPoint;

    T = m_Player.m_TeamManager;
    bThere = StackedAt(D);
    // No place to stand and check from: refused before anything of the team's ends.
    if (!bThere && !StackPointFor(D, vPoint))
    {
        sKey = class'SmartTargetBreach'.static.MethodLabel(class'SmartTargetBreach'.static.CheckByKey(CheckKey(bTrapsOnly)));
        log("[Cmd] refused: no way to the door");
        CaptionOrder(sKey $ ": no way to the door", "Not" @ sKey);
        return;
    }
    DropTapNext(m_CheckTeam, m_CheckDoor, "order");
    BreachCancel(T, "order");
    if (!bThere)
    {
        m_StackedDoor = None;
        CmdStack(Q, D);
    }
    sKey = CheckKey(bTrapsOnly);
    if (bTrapsOnly)
        ShowHud("Stack & Check for Traps");
    else
        ShowHud("Stack & Check");
    B = BreachRunner(T);
    sWhy = B.Start(self, T, D, class'SmartTargetBreach'.static.CheckByKey(sKey), false);
    if (sWhy != "")
    {
        sKey = class'SmartTargetBreach'.static.MethodLabel(class'SmartTargetBreach'.static.CheckByKey(sKey));
        log("[Cmd] refused:" @ sWhy);
        CaptionOrder(sKey $ ":" @ sWhy, "Not" @ sKey);
        return;
    }
    m_CheckDoor = D;
    m_CheckTeam = T;
    m_fCheckAt = m_Player.Level.TimeSeconds;
}

// A check's name among SmartTargetBreach's.
static function string CheckKey(bool bTrapsOnly)
{
    if (bTrapsOnly)
        return "TrapCheck";
    return "StackCheck";
}

// The front man has come up to the stack point (the grenade entry, SmartTargetCQB).
function bool FrontAtStack()
{
    return m_Player.m_TeamManager != None && m_Player.m_TeamManager.m_Team[1] != None
        && VSize(m_Player.m_TeamManager.m_Team[1].Location - m_vStackPoint) < 200.0;
}

// Is the player's team stacked at door D (shut, or ajar as it was at the check) with its trap scan done, and the
// player on its side of the door? The front man stands beside the frame then, not on the stack point.
function bool StackedAt(R6IORotatingDoor D)
{
    return D != None && D == m_ReadyDoor && StackOver() == ""
        && class'SmartTargetDoorKit'.static.Depth(D, class'SmartTargetDoorKit'.static.IntoRoom(D, m_vStackPoint), m_Player.m_pawn.Location) < 0.0;
}

// What ended the stack at m_ReadyDoor ("" while it stands): the door has moved since or stands open, the player
// took another team, or the team follows him, has another stock order or is gone from the door. The mod's own
// orders forget it as they go out (BreachCancel, CancelCheck); this finds the orders the game's own keys give.
function string StackOver()
{
    local R6IORotatingDoor D;
    local R6RainbowTeam T;
    local R6Rainbow R;
    local vector n, M;
    local int i;

    D = m_ReadyDoor;
    T = m_ReadyTeam;
    if (D == None || D.bDeleteMe || D.m_bBroken || !D.m_bIsDoorClosed || Abs(OpeningDeg(D) - m_iReadyDeg) > 10)
        return "door_open";
    if (T == None || T != m_Player.m_TeamManager)
        return "team_switch";
    if (T.m_iTeamAction == 0)
        m_iReadyAction = 0;
    else if (T.m_iTeamAction != m_iReadyAction)
        return "team_action";
    if (Following(T))
        return "follow";
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, m_vStackPoint);
    M = class'SmartTargetDoorKit'.static.SpotAt(D, n, 64.0, -40.0);
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        R = T.m_Team[i];
        if (R == None || R.m_bIsPlayer || !R.IsAlive() || class'SmartTargetDoorKit'.static.Depth(D, n, R.Location) > 0.0)
            continue;
        if (VSize(class'SmartTargetDoorKit'.static.Flat(R.Location - M)) < 300.0 && Abs(R.Location.Z - D.m_vVisibleCenter.Z) < m_fDoorFloorTol)
            return "";
    }
    return "team_left";
}

// The player's team walks with him: its first man follows the leader (the stock hold key's own test).
function bool Following(R6RainbowTeam T)
{
    return T.m_bLeaderIsAPlayer && T.m_Team[1] != None && T.m_Team[1].Controller != None
        && T.m_Team[1].Controller.IsInState('FollowLeader');
}

// The team is no longer stacked and checked at its door: the next tap there is a first tap.
function ForgetStack(string sWhy)
{
    if (m_ReadyDoor == None)
        return;
    log("[Cmd] stack forgotten door=" $ m_ReadyDoor.Name @ "by=" $ class'SmartTargetBreach'.static.Underscore(sWhy));
    m_ReadyDoor = None;
    m_ReadyTeam = None;
}

// Every frame: ends a check whose team was taken by a key of the game's own, forgets a stack that is over, and sends
// the team in for a tap that came during the check.
function StackCheckTick()
{
    local R6IORotatingDoor D;
    local string sWhy;

    if (m_Player == None || m_Player.m_TeamManager == None)
        return;
    if (m_CheckDoor != None)
    {
        if (m_CheckTeam != m_Player.m_TeamManager)
            BreachCancel(m_CheckTeam, "team_switch");
        else if (m_Player.Level.TimeSeconds - m_fCheckAt > 1.0 && Following(m_CheckTeam))
            BreachCancel(m_CheckTeam, "follow");
        return;
    }
    if (m_ReadyDoor == None)
        return;
    sWhy = StackOver();
    if (sWhy != "")
        ForgetStack(sWhy);
    D = m_ReadyDoor;
    if (m_bTapNext && D != None)
    {
        m_bTapNext = false;
        EaseClearOrder(D, m_bTapNextFast);
    }
    DropTapNext(m_Player.m_TeamManager, None, sWhy);
}

// A tap remembered during a check that does not go out after all: the team says so. At a trap it has just said why.
function DropTapNext(R6RainbowTeam T, R6IORotatingDoor D, string sWhy)
{
    local string sOrder;

    if (!m_bTapNext)
        return;
    m_bTapNext = false;
    log("[Cmd] tap dropped door=" $ class'SmartTargetBreach'.static.WhoName(D) @ "why=" $ class'SmartTargetBreach'.static.Underscore(sWhy));
    sOrder = class'SmartTargetBreach'.static.MethodLabel(class'SmartTargetBreach'.static.MethodByKey("EaseClear"));
    if (sWhy == "trap" || !bCaptions)
        return;
    Caption(TeamCaptionFor(T, sOrder @ "dropped"));
    m_fTapDroppedAt = m_Player.Level.TimeSeconds;
}

// Is the player's team on its way through door D (Ease Open & Clear, from the tap to the end of the entry)?
function bool GoingIn(R6IORotatingDoor D)
{
    local SmartTargetBreach B;

    B = m_Breach[TeamSlot(m_Player.m_TeamManager)];
    return B != None && B.Active() && B.D == D && B.m_iMethod == class'SmartTargetBreach'.static.MethodByKey("EaseClear");
}

// One tap too many there: the order goes on, whatever the door looks like by now, and the team says so once.
function TapGoingIn(R6IORotatingDoor D)
{
    local SmartTargetBreach B;

    B = m_Breach[TeamSlot(m_Player.m_TeamManager)];
    log("[Cmd] tap ignored door=" $ D.Name @ "running=EaseClear step=" $ class'SmartTargetBreach'.static.StepName(B.m_iStep) @ "deg=" $ OpeningDeg(D));
    // (Not over "Step out of the doorway", while they wait for him.)
    if (B.m_bTapSaid || B.m_fAskedAt > 0.0)
        return;
    B.m_bTapSaid = true;
    Caption(TeamCaption("Already going in"));
}

// The second door tap: the front man eases the door open from its side, then the team clears.
function EaseClearOrder(R6IORotatingDoor D, bool bFast)
{
    if (BreachOrder(m_Player.m_TeamManager, D, class'SmartTargetBreach'.static.MethodByKey("EaseClear"), false))
        FastBegin(m_Player.m_TeamManager, "breach", bFast);
}

// A check of team T is over (SmartTargetBreach.Finish): checked, trap, cancelled:<why> or failed:<why>.
function CheckOver(R6RainbowTeam T, R6IORotatingDoor D, string sOutcome)
{
    local string sDoor;

    sDoor = class'SmartTargetBreach'.static.WhoName(D);
    m_CheckDoor = None;
    m_CheckTeam = None;
    if (sOutcome != "checked")
        DropTapNext(T, D, sOutcome);
    if (Left(sOutcome, 10) == "cancelled:")
        log("[Cmd] check cancelled door=" $ sDoor @ "by" @ Mid(sOutcome, 10));
    else if (sOutcome == "checked" || sOutcome == "trap")
        NoteStacked(T, D);
    else
        log("[Cmd] stack_check door=" $ sDoor @ "method=none why=" $ sOutcome);
}

// Team T stands stacked at door D, its trap scan done: the next tap there is a second tap (StackOver ends it).
function NoteStacked(R6RainbowTeam T, R6IORotatingDoor D)
{
    m_ReadyDoor = D;
    m_ReadyTeam = T;
    m_iReadyAction = T.m_iTeamAction;
    m_iReadyDeg = OpeningDeg(D);
}

function bool TeamHasHbs()
{
    local int i;

    for (i = 0; i < m_Player.m_TeamManager.m_iMemberCount; i++)
        if (HasHbs(m_Player.m_TeamManager.m_Team[i]))
            return true;
    return false;
}

// Does this operator carry a heartbeat sensor?
function bool HasHbs(R6Rainbow R)
{
    local int w;

    if (R == None)
        return false;
    for (w = 0; w < 4; w++)
        if (R.m_WeaponsCarried[w] != None && R.m_WeaponsCarried[w].IsA('R6HBSGadget'))
            return true;
    return false;
}

// The front man stands beside door D: the trap scan's result (nTraps), then how he looks, "" when the check ends here:
// a trap (the team is told and holds), the scan alone was ordered, a locked door, or the heartbeat sensor's count
// (done here). "crack": he eases the door and looks (SmartTargetBreach, as its Peek).
function string CheckAtDoor(R6RainbowTeam T, R6IORotatingDoor D, bool bTrapsOnly, int nTraps)
{
    local string sMethod;

    if (bTrapsOnly)
        log("[Cmd] trap_check team=" $ T.m_iRainbowTeamName @ "door=" $ D.Name @ "traps=" $ nTraps);
    else
        sMethod = class'SmartTargetCmdEntries'.static.CheckMethod(false, TeamHasHbs() && !m_bCheckForceCrack, D.m_bIsDoorLocked);
    if (nTraps > 0)
    {
        if (!bTrapsOnly)
            CheckLine(T, D, sMethod, 0, nTraps);
        NoteTrap(D);
        TrapHold(T, nTraps);
        return "";
    }
    if (bTrapsOnly)
        Caption(TeamCaptionFor(T, "no trap found"));
    else if (sMethod == "none")
    {
        CheckLine(T, D, sMethod, 0, 0);
        Caption(TeamCaptionFor(T, "locked, use the wheel"));
    }
    else if (sMethod == "crack")
        return sMethod;
    else
        Look(T, D, sMethod);
    return "";
}

// Stack & Check's log line.
function CheckLine(R6RainbowTeam T, R6IORotatingDoor D, string sMethod, int nContacts, int nTraps)
{
    log("[Cmd] stack_check team=" $ T.m_iRainbowTeamName @ "door=" $ D.Name @ "method=" $ sMethod @ "contacts=" $ nContacts
        @ "crack_deg=" $ OpeningDeg(D) @ "traps=" $ nTraps);
}

// The door's opening now, in degrees.
function int OpeningDeg(R6IORotatingDoor D)
{
    local float fDeg;

    fDeg = Abs(float((D.Rotation.Yaw - D.m_iYawInit) & 65535));
    if (fDeg > 32768.0)
        fDeg = 65536.0 - fDeg;
    return int(fDeg * 360.0 / 65536.0 + 0.5);
}

// A trap on the checked door (Terrorism's TerrorismDoorTrap, RandomOps' DoorTripwire; the scan the breach Peek uses):
// the team is told as the Peek tells it, and holds.
function TrapHold(R6RainbowTeam T, int nTraps)
{
    Caption(TeamCaptionFor(T, "trap on the door"));
    HoldTeam(T);
    log("[Cmd] stack_check_trap traps=" $ nTraps @ "hold=1");
}

// Dynamic Ops' Compliance key: the one its settings hold (DynamicSettings.ComplianceKey, config(DynamicOps);
// DynamicHUD.KeyEvent waits on it). The launcher moves the pack's H to V in the overlay
// (smarttarget::COMPLY_KEY); a player's own key stays his, and this reads whichever it is.
// IK_None when the settings class is missing or binds no key. Read once per controller.
function EInputKey ComplyKey()
{
    local class<Object> C;
    local Object O;
    local string s;

    if (m_bComplyKeyRead)
        return m_ComplyKey;
    m_bComplyKeyRead = true;
    m_ComplyKey = IK_None;
    if (ComplySettingsClass != "")
        C = class<Object>(DynamicLoadObject(ComplySettingsClass, class'Class', true));
    if (C != None)
    {
        O = new(None) C;
        s = O.GetPropertyText("ComplianceKey");
        // The key's text ("IK_V") into our own EInputKey property: the same text import the config read used.
        if (s != "")
            SetPropertyText("m_ComplyKey", s);
    }
    log("[Cmd] comply key=" $ GetEnum(enum'EInputKey', m_ComplyKey) @ "from=" $ ComplySettingsClass @ "text=" $ s);
    return m_ComplyKey;
}

// Why Comply cannot go out now ("" when it can): no Dynamic Ops HUD, no key bound to Compliance, or Dynamic
// Ops' Compliance rule off. The rule (DynamicOpsGame.Rules[10]) is not readable from here; DynamicHUD.KeyEvent
// answers it: for its key and any action but a press it returns true exactly when Compliance would be taken
// (rule on, game started and not over, no pause, no planning map, no window cursor, no menu, no console
// typing) and does nothing else (Dynamic Ops' DynamicHUD.uc:58-92). The cascade itself counts as a menu there
// (m_bAMenuIsDisplayed), so the flag is lifted for the question only.
function string ComplyWhy()
{
    local Interaction H;
    local EInputKey K;
    local EInputAction A;
    local bool bMenu, bOn;

    H = ComplyHud();
    if (H == None)
        return "No Dynamic Ops HUD";
    K = ComplyKey();
    if (K == IK_None)
        return "No key bound to Compliance";
    bMenu = m_Player.m_bAMenuIsDisplayed;
    m_Player.m_bAMenuIsDisplayed = false;
    A = IST_Hold;
    bOn = H.KeyEvent(K, A, 0.0);
    m_Player.m_bAMenuIsDisplayed = bMenu;
    if (!bOn)
        return "Compliance rule off";
    return "";
}

// Dynamic Ops' HUD (an interaction of the local player whose class name is ComplyHudClass), None
// without Dynamic Ops.
function Interaction ComplyHud()
{
    local int i;

    if (m_Player == None || m_Player.Player == None || ComplyHudClass == "")
        return None;
    for (i = 0; i < m_Player.Player.LocalInteractions.Length; i++)
        if (m_Player.Player.LocalInteractions[i] != None && string(m_Player.Player.LocalInteractions[i].Class.Name) ~= ComplyHudClass)
            return m_Player.Player.LocalInteractions[i];
    return None;
}

function bool DynOpsOn()
{
    return ComplyHud() != None;
}

// Comply (the cascade's row on a terrorist or civilian in Dynamic Ops): DynamicHUD takes no key under a
// menu, so the key press waits until the cascade and every menu are down (DeferredTick).
function ComplyOrder()
{
    local string sWhy;

    if (ComplyHud() == None)
    {
        log("[Cmd] refused: no Dynamic Ops HUD");
        return;
    }
    sWhy = ComplyWhy();
    if (sWhy != "")
    {
        log("[Cmd] refused:" @ sWhy);
        return;
    }
    m_bComplyPending = true;
    m_fComplyAt = m_Player.Level.TimeSeconds;
}

// Called from SmartTargetInstaller.Tick (the CA itself is not ticked): sends a pending Comply once.
function DeferredTick()
{
    local Interaction H;
    local bool bSent;
    local EInputKey K;
    local EInputAction A;

    // Test aid: a team killed a moment after its key, so it can die under a page that is up.
    if (m_iTestKillSlot >= 0 && m_Player != None && m_Player.Level.TimeSeconds >= m_fTestKillAt)
    {
        class'SmartTargetCmdTest'.static.TeamKill(self, m_iTestKillSlot);
        m_iTestKillSlot = -1;
    }
    if (bMenuSpy)
        MenuSpy();
    if (!m_bComplyPending)
        return;
    if (m_Player == None || m_Player.Player == None)
    {
        m_bComplyPending = false;
        return;
    }
    if (CmdListUp() || m_Player.m_bAMenuIsDisplayed || m_Player.Player.bShowWindowsMouse)
    {
        if (m_Player.Level.TimeSeconds - m_fComplyAt > 1.0)
        {
            m_bComplyPending = false;
            log("[Cmd] refused: comply timeout");
        }
        return;
    }
    m_bComplyPending = false;
    H = ComplyHud();
    if (H == None)
    {
        log("[Cmd] refused: no Dynamic Ops HUD");
        return;
    }
    // KeyEvent takes its key and action by reference.
    K = ComplyKey();
    A = IST_Press;
    bSent = H.KeyEvent(K, A, 0.0);
    K = ComplyKey();
    A = IST_Release;
    H.KeyEvent(K, A, 0.0);
    log("[Cmd] order team=" $ m_Player.m_TeamManager.m_iRainbowTeamName @ "target=none order=Comply sent=" $ bSent);
}

// Test aid (bMenuSpy): one `[MenuSpy]` line each time the flags a game menu or the planning map sets change.
function MenuSpy()
{
    local string s;
    local SmartTargetCmdList L;

    if (m_Player == None || m_Player.Player == None)
        return;
    L = CmdList();
    s = "page=" $ int(L != None && L.bVisible) @ "menu=" $ int(m_Player.m_bAMenuIsDisplayed)
        @ "wmouse=" $ int(m_Player.Player.bShowWindowsMouse) @ "map=" $ int(m_Player.Level.m_bInGamePlanningActive)
        @ "pauser=" $ int(m_Player.Level.Pauser != None);
    if (m_Player.Player.Console != None)
        s = s @ "uwin=" $ m_Player.Player.Console.GetPropertyText("bUWindowActive")
            @ "cstate=" $ m_Player.Player.Console.GetStateName();
    if (s == m_sMenuSpy)
        return;
    m_sMenuSpy = s;
    log("[MenuSpy]" @ s);
}

// The trapped-door memory: a door a scan found a trap at.
function NoteTrap(R6IORotatingDoor D)
{
    local int i;

    for (i = 0; i < m_TrapDoors.Length; i++)
        if (m_TrapDoors[i] == D)
            return;
    m_TrapDoors[m_TrapDoors.Length] = D;
}

// True only while the door is remembered and a trap is still there; a door whose trap is gone (or a
// deleted door) is forgotten on this call.
function bool DoorHasTrap(R6IORotatingDoor D)
{
    local int i;

    for (i = m_TrapDoors.Length - 1; i >= 0; i--)
    {
        if (m_TrapDoors[i] == None || m_TrapDoors[i].bDeleteMe)
        {
            m_TrapDoors.Remove(i, 1);
            continue;
        }
        if (m_TrapDoors[i] != D)
            continue;
        if (class'SmartTargetDoorKit'.static.FindTrap(D, TrapClasses) != None)
            return true;
        m_TrapDoors.Remove(i, 1);
        return false;
    }
    return false;
}

// The list's Check for Traps: what the first door tap does.
function TrapCheckOrder(R6CircumstantialActionQuery Q, R6IORotatingDoor D)
{
    if (D != None)
        CheckOrder(Q, D, true, "Check for Traps");
}

// Defuse Trap: the team works the trap at the door through its own query's first team action (the
// stock rose's path), with the stall watch on it.
function DefuseTrapOrder(R6IORotatingDoor D)
{
    local Actor Trap;
    local R6CircumstantialActionQuery Q;
    local R6AbstractCircumstantialActionQuery AQ;

    Trap = class'SmartTargetDoorKit'.static.FindTrap(D, TrapClasses);
    if (m_Player.m_RequestedCircumstantialAction == None)
        m_Player.SetRequestedCircumstantialAction();
    Q = m_Player.m_RequestedCircumstantialAction;
    if (Trap == None || Q == None || m_Player.m_TeamManager == None)
    {
        log("[Cmd] refused: the team cannot work this trap (trap=" $ Trap @ "query=" $ Q $ ")");
        return;
    }
    Q.iHasAction = 0;
    Q.iTeamActionIDList[0] = 0;
    AQ = Q;
    Trap.R6QueryCircumstantialAction(0.0, AQ, m_Player);
    if (Q.iHasAction != 1 || Q.iTeamActionIDList[0] == 0)
    {
        log("[Cmd] refused: the team cannot work this trap");
        return;
    }
    Q.aQueryTarget = Trap;
    Q.iTeamActionID = Q.iTeamActionIDList[0];
    BreachCancel(m_Player.m_TeamManager, "order");
    if (TrapWait(D))
        return;
    TeamPick(0, -1, false, "Defuse Trap");
    StallWatch(Trap, Q.iTeamActionIDList[0], "Defuse Trap");
}

// The stock order walks the man to a spot 80 uu from the trap, between the door and its path node. With the player in
// the doorway that spot is his: the man would stop short or look for another one through the trapped door. So the team
// asks him out first and goes to work by itself when he is.
function bool TrapWait(R6IORotatingDoor D)
{
    local vector vSide;

    vSide = m_Player.m_pawn.Location;
    if (m_StackedDoor == D)
        vSide = m_vStackPoint;
    m_vTrapWaitInto = class'SmartTargetDoorKit'.static.IntoRoom(D, vSide);
    if (!class'SmartTargetDoorKit'.static.InDoorway(m_Player.m_pawn, D, m_vTrapWaitInto))
        return false;
    m_TrapWaitDoor = D;
    m_TrapWaitTeam = m_Player.m_TeamManager;
    m_TrapWaitPawn = m_Player.m_pawn;
    m_iTrapWaitAction = m_TrapWaitTeam.m_iTeamAction;
    m_bTrapWaitApart = m_TrapWaitTeam.m_bTeamIsSeparatedFromLeader;
    m_bTrapWaitZulu = m_TrapWaitTeam.m_bCAWaitingForZuluGoCode;
    m_fTrapWaitAt = m_Player.Level.TimeSeconds;
    m_fTrapWaitAsk = 0.0;
    log("[Cmd] trap wait door=" $ D.Name @ "why=doorway");
    TrapWaitTick();
    return true;
}

function TrapWaitTick()
{
    local R6IORotatingDoor D;
    local float fWaited;
    local bool bInWay;
    local string sWhy;

    D = m_TrapWaitDoor;
    if (D == None)
        return;
    fWaited = m_Player.Level.TimeSeconds - m_fTrapWaitAt;
    sWhy = TrapWaitReplaced();
    if (sWhy != "")
    {
        TrapWaitOver(sWhy);
        return;
    }
    bInWay = class'SmartTargetDoorKit'.static.InDoorway(m_Player.m_pawn, D, m_vTrapWaitInto);
    if (class'SmartTargetDoorKit'.static.FindTrap(D, TrapClasses) == None)
        TrapWaitOver("no_trap");
    // The order goes through the query an open menu shows: not under his hand.
    else if (!bInWay && !CmdListUp() && !m_Player.m_bAMenuIsDisplayed)
    {
        TrapWaitOver("free");
        DefuseTrapOrder(D);
    }
    else if (fWaited >= class'SmartTargetBreach'.default.m_fDoorwaySecs)
    {
        if (bInWay)
            TrapWaitOver("doorway");
        else
            TrapWaitOver("menu");
        Caption(TeamCaptionFor(m_Player.m_TeamManager, "Defuse Trap stopped"));
        class'SmartTargetVoice'.static.CantDo(self, m_Player.m_TeamManager);
    }
    else if (bInWay && m_Player.Level.TimeSeconds >= m_fTrapWaitAsk)
    {
        m_fTrapWaitAsk = m_Player.Level.TimeSeconds + 4.0;
        Caption(TeamCaptionFor(m_Player.m_TeamManager, DoorwayText()));
    }
}

// Why a waiting Defuse Trap must not go out any more ("" while it may): the player took another team, is dead or is
// another man now, or the team has an order the mod did not see go out (the mod's own end the wait as they go:
// EndTrapWait).
function string TrapWaitReplaced()
{
    local R6RainbowTeam T;

    T = m_TrapWaitTeam;
    if (T == None || T != m_Player.m_TeamManager)
        return "team_switch";
    if (m_Player.m_pawn == None || !m_Player.m_pawn.IsAlive())
        return "dead";
    if (m_Player.m_pawn != m_TrapWaitPawn)
        return "new_pawn";
    // (The bits go to 0 when an order from before the wait is done.)
    if (T.m_iTeamAction == 0)
        m_iTrapWaitAction = 0;
    else if (T.m_iTeamAction != m_iTrapWaitAction)
        return "team_action";
    if (T.m_bTeamIsSeparatedFromLeader != m_bTrapWaitApart)
    {
        if (m_bTrapWaitApart)
            return "follow";
        return "hold";
    }
    if (m_bTrapWaitZulu && !T.m_bCAWaitingForZuluGoCode && T.m_iTeamAction != 0)
        return "zulu";
    return "";
}

// Team T has another order: a Defuse Trap that waits is not sent after it.
function EndTrapWait(R6RainbowTeam T, string sWhy)
{
    if (T != None && T == m_TrapWaitTeam)
        TrapWaitOver(sWhy);
}

function TrapWaitOver(string sWhy)
{
    log("[Cmd] trap wait over door=" $ m_TrapWaitDoor.Name @ "why=" $ sWhy @ "secs="
        $ class'SmartTargetDoorKit'.static.Secs(m_Player.Level.TimeSeconds - m_fTrapWaitAt));
    m_TrapWaitDoor = None;
    m_TrapWaitTeam = None;
    m_TrapWaitPawn = None;
}

// Starts the stall watch on an object order (the spec's contingency for Dynamic Ops objects: the AI
// may not act on them).
function StallWatch(Actor Target, int iAction, string sLabel)
{
    m_StallTarget = Target;
    m_iStallAction = iAction;
    m_sStallLabel = sLabel;
    m_fStallAt = m_Player.Level.TimeSeconds;
}

// Every frame: an order whose target is still there and still offers the same team action StallSecs
// after it went out logs one stall line.
function StallTick()
{
    local R6CircumstantialActionQuery Q;
    local R6AbstractCircumstantialActionQuery AQ;
    local int i, iSaved[4];
    local Actor aSaved;
    local bool bOffers;

    if (m_fStallAt <= 0.0 || m_Player == None || m_Player.Level.TimeSeconds - m_fStallAt < StallSecs)
        return;
    m_fStallAt = 0.0;
    if (m_StallTarget == None || m_StallTarget.bDeleteMe)
        return;
    Q = m_Player.m_RequestedCircumstantialAction;
    if (Q == None)
        return;
    aSaved = Q.aQueryTarget;
    for (i = 0; i < 4; i++)
        iSaved[i] = Q.iTeamActionIDList[i];
    Q.iHasAction = 0;
    for (i = 0; i < 4; i++)
        Q.iTeamActionIDList[i] = 0;
    AQ = Q;
    m_StallTarget.R6QueryCircumstantialAction(0.0, AQ, m_Player);
    for (i = 0; i < 4; i++)
        if (Q.iHasAction == 1 && Q.iTeamActionIDList[i] == m_iStallAction)
            bOffers = true;
    Q.aQueryTarget = aSaved;
    for (i = 0; i < 4; i++)
        Q.iTeamActionIDList[i] = iSaved[i];
    if (bOffers)
        log("[Cmd] stall target=" $ m_StallTarget.Class.Name @ "order=" $ m_sStallLabel);
}

// The heartbeat sensor's look: counts the live terrorists past the door within 1200 uu, logs the check and captions it.
function Look(R6RainbowTeam T, R6IORotatingDoor D, string sMethod)
{
    local int k;

    k = HbsContacts(D, m_vStackPoint);
    CheckLine(T, D, sMethod, k, 0);
    ContactCaption(T, k);
}

// The live terrorists the sensor finds past door D, seen from vFrom.
function int HbsContacts(R6IORotatingDoor D, vector vFrom)
{
    local vector n;
    local R6Terrorist X;
    local int k;

    n = class'SmartTargetDoorKit'.static.IntoRoom(D, vFrom);
    foreach m_Player.DynamicActors(class'R6Terrorist', X)
        if (X.IsAlive() && VSize(X.Location - D.Location) <= 1200.0 && class'SmartTargetDoorKit'.static.Depth(D, n, X.Location) >= 0.0)
            k++;
    return k;
}

function ContactCaption(R6RainbowTeam T, int nContacts)
{
    if (nContacts == 0)
        Caption(TeamCaptionFor(T, "door clear"));
    else
        Caption(TeamCaptionFor(T, nContacts @ "contacts behind the door"));
}


//-----------------------------------------------------------------------------
// Group select. With Twi's console, LB on an operator adds or removes them in
// m_Group (operators of any team); an LB order then goes to every one of them: a floor or wall
// is a move, a door is a stack (each walks by itself and holds, covering the door). Each member
// is sent with the calls Twi's MoveOut_EX makes for one operator, not with a team order, so the
// others of the team are not pulled along and no team entry starts. The last pick is mirrored
// into Twi's selAI so its Cover, Hold and Snipers commands keep working. No group breach: the
// player opens the door, or gives a normal team order.
//-----------------------------------------------------------------------------

function bool GroupActive()
{
    return m_Player != None && m_Player.Level.NetMode == NM_Standalone && m_Group.Length > 0;
}

function string GroupText()
{
    local int i;
    local string S;

    for (i = 0; i < m_Group.Length; i++)
        S = S @ (i + 1) $ ":" $ m_Group[i].Pawn @ "team" $ m_Group[i].m_TeamManager;
    return S;
}

//-----------------------------------------------------------------------------
// Tags: LB on a terrorist tags him. A team holds as many tags as
// it has living members, each tag claims one member, so the tags still free are members less tags
// placed. A second LB on a tagged terrorist takes his tag off. Numbered markers show each tag. The
// first tag also goes to the snipers as before (SmartTargetCmds.SnipersTag). Today the tags belong
// to the player's own team (team 0); other teams' tags wait on the wheel's scope reaching here.
//-----------------------------------------------------------------------------

// Living members of a team: 0 the player's own, 1 to 3 Green, Red, Gold.
function int TeamLiving(int iTeam)
{
    local R6RainbowTeam T;
    local int i, n;

    if (m_Player == None)
        return 0;
    if (iTeam == 0)
        T = m_Player.m_TeamManager;
    else
        T = R6RainbowTeam(R6AbstractGameInfo(m_Player.Level.Game).GetRainbowTeam(iTeam - 1));
    if (T == None)
        return 0;
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] != None && T.m_Team[i].IsAlive())
            n++;
    }
    return n;
}

function CleanTags()
{
    local int i;

    for (i = m_Tags.Length - 1; i >= 0; i--)
    {
        if (m_Tags[i] == None || !m_Tags[i].IsAlive())
        {
            m_Tags.Remove(i, 1);
            m_TagTeam.Remove(i, 1);
        }
    }
}

function int TagCount(int iTeam)
{
    local int i, n;

    for (i = 0; i < m_Tags.Length; i++)
    {
        if (m_TagTeam[i] == iTeam)
            n++;
    }
    return n;
}

function int TagsFreeFor(int iTeam)
{
    CleanTags();
    return TeamLiving(iTeam) - TagCount(iTeam);
}

function int TagsFree()
{
    return TagsFreeFor(0);
}

// Tags T, or takes his tag off when he has one. False when the team has no tag left.
function bool TagTarget(R6Terrorist T)
{
    local int i;

    if (T == None || !T.IsAlive())
        return false;
    CleanTags();
    for (i = 0; i < m_Tags.Length; i++)
    {
        if (m_Tags[i] == T)
        {
            log("[SmartTarget] tag removed" @ (i + 1) @ T);
            m_Tags.Remove(i, 1);
            m_TagTeam.Remove(i, 1);
            if (m_selTer == T)
                class'SmartTargetCmds'.static.SnipersTag(self, T);
            ShowHud("Tag removed");
            return true;
        }
    }
    if (TagsFreeFor(0) <= 0)
    {
        log("[SmartTarget] tag refused: tags full (" $ TagCount(0) @ "of" @ TeamLiving(0) $ ")");
        ShowHud("No tags left");
        return false;
    }
    m_Tags[m_Tags.Length] = T;
    m_TagTeam[m_TagTeam.Length] = 0;
    log("[SmartTarget] tag placed" @ m_Tags.Length @ "of" @ TeamLiving(0) @ T);
    log("[SmartTarget] tags free" @ TagsFreeFor(0));
    class'SmartTargetCmds'.static.SnipersTag(self, T);
    ShowHud("Tag " $ m_Tags.Length);
    class'SmartTargetVoice'.static.Play(self, "tag");
    return true;
}

// The numbered markers, in the team colour, over each tagged terrorist.
function DrawTagMarkers(Canvas C)
{
    local int i;
    local float X, Y, bw, bh;
    local Color Col;

    if (m_Tags.Length == 0 || m_Player == None || m_Player.m_TeamManager == None)
        return;
    Col = m_Player.m_TeamManager.GetTeamColor();
    for (i = 0; i < m_Tags.Length; i++)
    {
        if (m_Tags[i] == None || !m_Tags[i].IsAlive() || !BodyVisible(m_Tags[i], m_Player.m_pawn.Location))
            continue;
        if (TagRect(C, m_Tags[i], string(i + 1), X, Y, bw, bh))
            DrawTag(C, string(i + 1), X, Y, bw, bh, Col, 1.0);
    }
}

function int GroupFind(R6RainbowAI AI)
{
    local int i;

    for (i = 0; i < m_Group.Length; i++)
        if (m_Group[i] == AI)
            return i;
    return -1;
}

function GroupClear(string sWhy)
{
    if (m_Group.Length == 0)
        return;
    log("[SmartTarget] group: cleared (" $ sWhy $ "), was" @ GroupText());
    m_Group.Length = 0;
    m_bGroupSent = false;
    m_GroupScanDoor = None;
}

// Drop members that died or were swapped to the player. The group is the mod's own: nothing outside
// it (Twi's console, when a profile still has it) selects, replaces or clears it.
function GroupSync()
{
    local int i;
    local R6RainbowAI AI;

    if (m_Player == None)
        return;
    for (i = m_Group.Length - 1; i >= 0; i--)
    {
        AI = m_Group[i];
        if (AI == None || AI.Pawn == None || !AI.Pawn.IsAlive() || AI.Pawn == m_Player.m_pawn)
        {
            log("[SmartTarget] group: dropped member" @ (i + 1) @ AI @ "(dead, gone or the player)");
            m_Group.Remove(i, 1);
        }
    }
}

function R6RainbowAI RainbowAI(Actor A)
{
    local R6Rainbow R;

    R = R6Rainbow(A);
    if (R == None || R == m_Player.m_pawn || !R.IsAlive())
        return None;
    return R6RainbowAI(R.Controller);
}

function GroupToggle(R6Rainbow R)
{
    local R6RainbowAI AI;
    local int i;

    if (m_Player.Level.NetMode != NM_Standalone)
    {
        log("[SmartTarget] group: pick refused, not a standalone game");
        return;
    }
    GroupSync();
    log("[SmartTarget] group toggle: ray from" @ m_vAimEye @ "dir" @ m_vAimDir @ "hit" @ m_AimHitActor @ "at" @ m_vAimHit @ "picked" @ R);
    AI = RainbowAI(R);
    if (AI == None)
    {
        log("[SmartTarget] group: pick refused:" @ R @ "is dead, the player or has no AI");
        ShowHud("Not selectable");
        return;
    }
    i = GroupFind(AI);
    if (i >= 0)
    {
        m_Group.Remove(i, 1);
        log("[SmartTarget] group: deselected" @ R $ ", now" @ m_Group.Length @ "selected:" $ GroupText());
        if (m_Group.Length == 0)
            ShowHud("Selection cleared");
        else
            ShowHud("Deselected, " $ m_Group.Length $ " selected");
        return;
    }
    // A group that has had its order is done: the next pick starts a new group, so after stacking
    // two at one door, picking the third and aiming at another door sends only the third. The
    // earlier members stay where they were sent. Aim at one of them again to drop it instead.
    if (m_bGroupSent && m_bNewPickRestarts)
    {
        log("[SmartTarget] group: new pick after an order, starting a new group (the sent group stays put):" $ GroupText());
        m_Group.Length = 0;
    }
    m_bGroupSent = false;
    m_GroupScanDoor = None;
    m_Group[m_Group.Length] = AI;
    log("[SmartTarget] group: selected" @ R $ ", now" @ m_Group.Length @ "selected:" $ GroupText());
    ShowHud("Selected " $ m_Group.Length);
}

// What Twi's MakeTeamHold does: the team stops following its leader and every member but the
// player holds, so none of them walks off behind a leader that is sent somewhere. With bOnly set,
// only that operator is held (the team's flags are still set).
function HoldMembers(R6RainbowTeam T, R6RainbowAI bOnly)
{
    local int i;
    local R6RainbowAI AI;

    if (T == None)
        return;
    if (m_Search != None)
        m_Search.CancelTeam(T, "order");
    EndTrapWait(T, "hold");
    T.TeamIsSeparatedFromLead(true);
    T.m_bTeamIsHoldingPosition = true;
    T.m_bPlayerRequestedTeamReform = false;
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None || T.m_Team[i] == m_Player.Pawn)
            continue;
        AI = R6RainbowAI(T.m_Team[i].Controller);
        if (AI == None || (bOnly != None && AI != bOnly))
            continue;
        if (AI.IsInState('FollowLeader'))
        {
            AI.NextState = 'None';
            AI.GotoState('HoldPosition');
        }
        else
            AI.NextState = 'HoldPosition';
    }
}

function HoldTeam(R6RainbowTeam T)
{
    HoldMembers(T, None);
}

// Every team represented in the group is held before any member is sent, once per order (a member
// of another team would otherwise drag that team's unselected members along behind its leader).
function GroupHoldTeams()
{
    local int i, j;
    local bool bHeld;
    local R6RainbowTeam T;

    if (m_fHeldAt != m_Player.Level.TimeSeconds)
    {
        m_fHeldAt = m_Player.Level.TimeSeconds;
        m_HeldTeams.Length = 0;
    }
    for (i = 0; i < m_Group.Length; i++)
    {
        if (m_Group[i] == None)
            continue;
        T = m_Group[i].m_TeamManager;
        bHeld = false;
        for (j = 0; j < m_HeldTeams.Length; j++)
            if (m_HeldTeams[j] == T)
                bHeld = true;
        if (T == None || bHeld)
            continue;
        m_HeldTeams[m_HeldTeams.Length] = T;
        log("[SmartTarget] group: holding team" @ T @ "before the order (" $ T.m_iMemberCount @ "members)");
        // A group order takes these members: their team's breach order and pending Close end first,
        // as Search and Select Team do.
        BreachCancel(T, "group");
        HoldTeam(T);
    }
}

// Teams whose operatives are all selected follow their leader again (after a group's Follow).
function ReformTeams()
{
    local int i, j, k, iSel, iAll;
    local R6RainbowTeam T;
    local bool bDone;

    for (i = 0; i < m_Group.Length; i++)
    {
        T = m_Group[i].m_TeamManager;
        if (T == None)
            continue;
        bDone = false;
        for (j = 0; j < i; j++)
            if (m_Group[j].m_TeamManager == T)
                bDone = true;
        if (bDone)
            continue;
        iSel = 0;
        iAll = 0;
        for (k = 0; k < T.m_iMemberCount; k++)
            if (T.m_Team[k] != None && T.m_Team[k] != m_Player.Pawn && T.m_Team[k].IsAlive())
                iAll++;
        for (k = 0; k < m_Group.Length; k++)
            if (m_Group[k].m_TeamManager == T)
                iSel++;
        if (iSel < iAll)
            continue;
        if (T.m_bLeaderIsAPlayer)
            T.InstructPlayerTeamToFollowLead(false);
        else
            T.AITeamFollowPlanning();
    }
}

// One operator walks to a floor point and holds there (the pair of calls Twi's MoveOut_EX makes);
// with bCover it also watches vCover. A point a floor up or inside a wall is moved to a free spot
// first: vFloor is the floor, the pawn stands 80 uu above it. When no free spot is found near it, the
// order's base point (vBase) is used.
function GroupSend(R6RainbowAI AI, vector vFloor, vector vBase, vector vCover, bool bCover)
{
    local vector vHit;
    local R6Rainbow R;
    local bool bSpot;

    R = R6Rainbow(AI.Pawn);
    if (R == None)
        return;
    GroupHoldTeams();
    vHit = vFloor + vect(0,0,80);
    bSpot = R.FindSpot(vHit, vect(38,38,80));
    if (!bSpot)
    {
        log("[SmartTarget] group: no free spot at" @ vFloor @ "for" @ R $ ", using the order's base point" @ vBase);
        vHit = vBase + vect(0,0,80);
        R.FindSpot(vHit, vect(38,38,80));
    }
    if (AI.IsInState('TeamMoveTo'))
        AI.ResetTeamMoveTo();
    else
        AI.GotoState('HoldPosition');
    AI.FindPathToTargetLocation(vHit);
    if (bCover)
        AI.SetNoiseFocus(vCover);
    log("[SmartTarget] group: send" @ R @ "team" $ AI.m_TeamManager @ "from" @ R.Location @ "to" @ vHit @ "group:" $ GroupText());
}

function GroupStackAt(R6IORotatingDoor D)
{
    local vector vPoint, vBack, vFl, vDir;
    local int bUsed[16];
    local int i, n, k, iBest;
    local float fD, fBest;

    GroupCheckDrop("order");
    m_GroupScanDoor = None;
    n = Min(m_Group.Length, 16);
    if (!StackPointFor(D, vPoint))
    {
        log("[SmartTarget] group: stack refused at" @ D @ ": the door has no approach node");
        ShowHud("No stack point");
        return;
    }
    vDir = m_Player.m_pawn.Location - vPoint;
    vDir.Z = 0.0;
    vDir = Normal(vDir);
    log("[SmartTarget] group: stack" @ n @ "at" @ D @ "point" @ vPoint);
    // Nearest to the door first: the first takes the door's point, each next one 90 uu further
    // back on the player's side.
    for (k = 0; k < n; k++)
    {
        iBest = -1;
        fBest = 999999.0;
        for (i = 0; i < n; i++)
        {
            if (bUsed[i] != 0 || m_Group[i] == None || m_Group[i].Pawn == None)
                continue;
            fD = VSize(m_Group[i].Pawn.Location - vPoint);
            if (fD < fBest)
            {
                fBest = fD;
                iBest = i;
            }
        }
        if (iBest < 0)
            break;
        bUsed[iBest] = 1;
        if (k == 0)
            vFl = vPoint;
        else
        {
            vBack = vPoint + vDir * (90.0 * k);
            vBack.Z = vPoint.Z + 40.0;
            if (!FloorBelow(vBack, vFl))
                vFl = vPoint;
        }
        GroupSend(m_Group[iBest], vFl, vPoint, D.m_vVisibleCenter, true);
    }
    m_bGroupSent = true;
    m_GroupDoor = D;
    m_vGroupStack = vPoint;
    ShowHud("Stack up " $ n);
    class'SmartTargetVoice'.static.Play(self, "move");
}


// The member nearest the door.
function R6RainbowAI GroupFront(vector vNear)
{
    local int i;
    local float fD, fBest;
    local R6RainbowAI Best;

    fBest = 999999.0;
    for (i = 0; i < m_Group.Length; i++)
    {
        if (m_Group[i] == None || m_Group[i].Pawn == None)
            continue;
        fD = VSize(m_Group[i].Pawn.Location - vNear);
        if (fD < fBest)
        {
            fBest = fD;
            Best = m_Group[i];
        }
    }
    return Best;
}

// Is this the door the group is stacked on, with its front member at the stack point?
function bool GroupStackedAt(R6IORotatingDoor D)
{
    local R6RainbowAI F;

    if (D == None || D != m_GroupDoor || !m_bGroupSent || m_bBreachPending)
        return false;
    F = GroupFront(m_vGroupStack);
    return F != None && VSize(F.Pawn.Location - m_vGroupStack) < 200.0;
}

// Second tap at a group's door: the front member opens it with the pawn's own door action, a
// moment later the group walks in (GroupBreachTick). Group only: the team's entry state (m_Door,
// m_bEntryInProgress, which ECT's slot roles read) is not touched, and the rest of the team
// holds where it is.
function GroupBreach(R6IORotatingDoor D)
{
    local R6RainbowAI F;
    local R6Rainbow R;

    F = GroupFront(m_vGroupStack);
    R = R6Rainbow(F.Pawn);
    log("[SmartTarget] group: breach" @ D @ "opened by" @ R @ "then" @ m_Group.Length @ "go in");
    ShowHud("Open and enter " $ m_Group.Length);
    class'SmartTargetVoice'.static.Play(self, "breach");
    R.PlayDoorAnim(D);
    R.ServerPerformDoorAction(D, D.eDoorCircumstantialAction.CA_Open);
    m_bBreachPending = true;
    m_fBreachAt = m_Player.Level.TimeSeconds + 1.5;
}

// The list's checks for a selected group, and its first tap at a door (bTrapsOnly): it stacks at door D, unless it
// stands there, and its front member scans the door for traps; without bTrapsOnly a heartbeat sensor one of them carries then looks. The door is never touched, so
// without a sensor there is no look (the team's crack needs the steps of its breach runner).
function GroupCheck(R6IORotatingDoor D, bool bTrapsOnly)
{
    BreachCancel(m_Player.m_TeamManager, "order");
    m_bBreachPending = false;
    if (!GroupStackedAt(D))
    {
        GroupStackAt(D);
        if (m_GroupDoor != D)
            return;
    }
    m_GroupCheckDoor = D;
    m_bGroupCheckTraps = bTrapsOnly;
    m_fGroupCheckAt = m_Player.Level.TimeSeconds;
}

// Every frame: the group's check waits for its front member to stand at the door, and ends when the group is another
// one or has another order, when the door is opened, or when he never gets there.
function GroupCheckTick()
{
    local R6IORotatingDoor D;

    D = m_GroupCheckDoor;
    if (D == None)
        return;
    if (!GroupActive() || !m_bGroupSent || D != m_GroupDoor)
        GroupCheckDrop("selection");
    else if (D.bDeleteMe || D.m_bBroken || !D.m_bIsDoorClosed)
        GroupCheckDrop("door_open");
    else if (GroupStackedAt(D) && VSize(GroupFront(m_vGroupStack).Pawn.Velocity) < 10.0)
    {
        m_GroupCheckDoor = None;
        GroupLook(D);
    }
    else if (m_Player.Level.TimeSeconds - m_fGroupCheckAt > 30.0)
    {
        GroupCheckDrop("not_at_door");
        ShowHud("Not at the door");
    }
}

function GroupCheckDrop(string sWhy)
{
    if (m_GroupCheckDoor == None)
        return;
    log("[Cmd] group_check dropped door=" $ m_GroupCheckDoor.Name @ "why=" $ sWhy);
    m_GroupCheckDoor = None;
}

// The check itself, reported in the word of the front member's team.
function GroupLook(R6IORotatingDoor D)
{
    local R6RainbowAI F;
    local int i, nTraps, nContacts;
    local string sMethod;

    F = GroupFront(m_vGroupStack);
    m_GroupScanDoor = D;
    nTraps = class'SmartTargetDoorKit'.static.ScanTraps(D, TrapClasses);
    sMethod = "traps";
    if (nTraps == 0 && !m_bGroupCheckTraps)
    {
        sMethod = "none";
        for (i = 0; i < m_Group.Length; i++)
            if (m_Group[i] != None && HasHbs(R6Rainbow(m_Group[i].Pawn)))
                sMethod = "hbs";
    }
    if (sMethod == "hbs")
        nContacts = HbsContacts(D, m_vGroupStack);
    log("[Cmd] group_check door=" $ D.Name @ "by=" $ F.Pawn.Name @ "method=" $ sMethod @ "contacts=" $ nContacts
        @ "door_deg=" $ OpeningDeg(D) @ "traps=" $ nTraps);
    if (nTraps > 0)
    {
        NoteTrap(D);
        Caption(TeamCaptionFor(F.m_TeamManager, "trap on the door"));
    }
    else if (sMethod == "hbs")
        ContactCaption(F.m_TeamManager, nContacts);
    else if (sMethod == "none")
        Caption(TeamCaptionFor(F.m_TeamManager, "no trap found, no sensor"));
    else
        Caption(TeamCaptionFor(F.m_TeamManager, "no trap found"));
}

function GroupBreachTick()
{
    if (m_bBreachPending && m_Player != None && m_Player.Level.TimeSeconds >= m_fBreachAt)
    {
        m_bBreachPending = false;
        GroupEnter(m_GroupDoor);
    }
}

// Each member walks through the open door to a point inside, nearest first, fanned out sideways,
// and holds there covering the room ahead.
function GroupEnter(R6IORotatingDoor D)
{
    local vector vNearN, vFarN, vDir, vSide, vP, vFl, vCover;
    local int bUsed[16];
    local int i, k, n, iBest, iLat;
    local float fD, fBest;

    if (D == None || D.m_DoorActorA == None || D.m_DoorActorB == None)
        return;
    if (VSize(D.m_DoorActorA.Location - m_vGroupStack) < VSize(D.m_DoorActorB.Location - m_vGroupStack))
    {
        vNearN = D.m_DoorActorA.Location;
        vFarN = D.m_DoorActorB.Location;
    }
    else
    {
        vNearN = D.m_DoorActorB.Location;
        vFarN = D.m_DoorActorA.Location;
    }
    vDir = vFarN - vNearN;
    vDir.Z = 0.0;
    vDir = Normal(vDir);
    vSide.X = -vDir.Y;
    vSide.Y = vDir.X;
    vCover = vFarN + vDir * 500.0 + vect(0,0,60);
    n = Min(m_Group.Length, 16);
    log("[SmartTarget] group: enter" @ D @ n @ "members, far side" @ vFarN @ "heading" @ vDir);
    for (k = 0; k < n; k++)
    {
        iBest = -1;
        fBest = 999999.0;
        for (i = 0; i < n; i++)
        {
            if (bUsed[i] != 0 || m_Group[i] == None || m_Group[i].Pawn == None)
                continue;
            fD = VSize(m_Group[i].Pawn.Location - vNearN);
            if (fD < fBest)
            {
                fBest = fD;
                iBest = i;
            }
        }
        if (iBest < 0)
            break;
        bUsed[iBest] = 1;
        iLat = (k + 1) / 2;
        if ((k % 2) == 0)
            iLat = -iLat;
        vP = vFarN + vDir * (140.0 + 90.0 * (k / 2)) + vSide * (60.0 * iLat);
        vP.Z = vFarN.Z + 40.0;
        if (!FloorBelow(vP, vFl))
            vFl = vFarN;
        GroupSend(m_Group[iBest], vFl, vFarN, vCover, true);
    }
}

function GroupMoveTo()
{
    local vector vFloor, vDir, vSide, vFl;
    local int i, n, iLat;

    // The same finder as the ungrouped order (ResolvePoint): one source of truth for where LB aims. A
    // wall hit is stepped off along its normal and back toward the player, then dropped to the floor.
    if (!ResolvePoint(vFloor))
    {
        log("[SmartTarget] group: move refused: nothing to walk to under the crosshair");
        ShowHud("No target");
        return;
    }
    GroupCheckDrop("order");
    n = m_Group.Length;
    vDir = vFloor - m_Player.m_pawn.Location;
    vDir.Z = 0.0;
    vDir = Normal(vDir);
    vSide.X = -vDir.Y;
    vSide.Y = vDir.X;
    log("[SmartTarget] group: move" @ n @ "to" @ vFloor);
    // Fanned out sideways: 0, +1, -1, +2, -2 ... times 70 uu, so they do not pile on one spot.
    for (i = 0; i < n; i++)
    {
        if (m_Group[i] == None || m_Group[i].Pawn == None)
            continue;
        iLat = (i + 1) / 2;
        if ((i % 2) == 0)
            iLat = -iLat;
        vFl = vFloor + vSide * (70.0 * iLat);
        vFl.Z = vFloor.Z + 40.0;
        if (!FloorBelow(vFl, vFl))
            vFl = vFloor;
        GroupSend(m_Group[i], vFl, vFloor, vect(0,0,0), false);
    }
    m_vOrderPoint = vFloor;
    m_fOrderAt = m_Player.Level.TimeSeconds;
    m_bGroupSent = true;
    ShowHud("Move " $ n);
    class'SmartTargetVoice'.static.Play(self, "move");
}

// The engine's plain white square, found at run time (the compile set has no Engine textures).
function Texture BoxTexture()
{
    if (m_TexBox == None && !m_bTexBoxTried)
    {
        m_bTexBoxTried = true;
        m_TexBox = Texture(DynamicLoadObject("Engine.WhiteSquareTexture", class'Texture', true));
        if (m_TexBox == None)
            m_TexBox = Texture(DynamicLoadObject("Engine.DefaultTexture", class'Texture', true));
        log("[SmartTarget] group tag box texture:" @ m_TexBox);
    }
    return m_TexBox;
}

// A solid box in the current draw colour.
function GroupBox(Canvas C, float X, float Y, float W, float H)
{
    if (BoxTexture() == None)
        return;
    C.SetPos(X, Y);
    C.DrawTile(m_TexBox, W, H, 0, 0, 2, 2);
}

// Where a tag sits for an operator: just over the head. The head bone ("R6 Head") is where the model
// really is, standing, crouched, kneeling or prone. Without a good bone (the origin comes back when
// the frame was not fetched, or a bone far from the pawn) the top of the collision cylinder is used:
// R6 resizes it for crouch and prone, so it follows the posture too. A margin lifts the tag clear of
// the helmet.
function vector GroupHeadPoint(Pawn P)
{
    local vector vHead, vTop;

    vTop = P.Location + vect(0,0,1) * P.CollisionHeight;
    vHead = P.GetBoneCoords('R6 Head', true).Origin;
    if (VSize(vHead - P.Location) > P.CollisionHeight * 2.0 || VSize(vHead) < 1.0)
        vHead = vTop;
    return vHead + vect(0,0,1) * m_fTagMargin;
}

// A number over each selected operator, numbered in pick order. The number is drawn with the HUD's
// own resident font (the one the HUD feedback text uses; the 22/36pt fonts the tag once loaded at
// run time did not always draw), the box scales with the screen. The box is white-on-dark with a team
// colour edge, just over the head (GroupHeadPoint). An operator hidden behind a wall or a door frame
// gets no tag: a trace from the eye to the head, chest or pelvis must be clear (any one), else the
// number would float over the wall with nobody there. The final box is kept on the screen (clamped);
// a tag whose box lands on the first-person weapon (the lower right) is drawn see-through.
function bool BodyVisible(Pawn P, vector vCam)
{
    local int i;

    for (i = 0; i < 3; i++)
        if (m_Player.m_pawn.FastTrace(BodyPoint(P, i), vCam))
            return true;
    return false;
}

// The tag box for an operator or terrorist: where it lands on the screen (false: not drawn).
function bool TagRect(Canvas C, Pawn P, string sT, out float X, out float Y, out float bw, out float bh)
{
    local vector vCam, vTop;
    local rotator rCam;
    local float k, fW, fH;

    vCam = m_Player.m_pawn.Location + m_Player.m_pawn.EyePosition();
    rCam = m_Player.m_pawn.GetViewRotation();
    k = class'SmartTargetLayout'.static.Scale(C);
    vTop = GroupHeadPoint(P);
    if ((Normal(vTop - vCam) dot vector(rCam)) <= 0.0)
        return false;
    if (!BodyVisible(P, vCam))
        return false;
    // The BOOL result of GetScreenCoordinate flaps frame to frame for points inside the screen, so
    // only X and Y are used (the point is in front: dot test above).
    C.GetScreenCoordinate(X, Y, vTop, vCam, rCam);
    C.Font = TextFont(class'SmartTargetText'.static.Pick(C.SizeY));
    C.StrLen(sT, fW, fH);
    bw = FMax(fW + 8.0 * k, 16.0 * k);
    bh = FMax(fH + 4.0 * k, 14.0 * k);
    X = X - bw / 2.0;
    Y = Y - bh;
    // Entirely off the screen: nothing to show. Partly off: pushed back in.
    if (X + bw < 0.0 || X > C.SizeX || Y + bh < 0.0 || Y > C.SizeY)
        return false;
    X = FClamp(X, 2.0, C.SizeX - bw - 2.0);
    Y = FClamp(Y, 2.0, C.SizeY - bh - 2.0);
    return true;
}

function DrawTag(Canvas C, string sT, float X, float Y, float bw, float bh, Color Col, float fAlpha)
{
    local float bd;

    bd = 2.0 * class'SmartTargetLayout'.static.Scale(C);
    C.SetDrawColor(Col.R, Col.G, Col.B, 255.0 * fAlpha);
    GroupBox(C, X - bd, Y - bd, bw + 2.0 * bd, bh + 2.0 * bd);
    C.SetDrawColor(0, 0, 0, 215.0 * fAlpha);
    GroupBox(C, X, Y, bw, bh);
    C.SetDrawColor(255, 255, 255, 255.0 * fAlpha);
    C.Font = TextFont(class'SmartTargetText'.static.Pick(C.SizeY));
    DrawTextCenteredInBox(C, sT, X, Y, bw, bh);
}

function DrawGroupMarks(Canvas C)
{
    local int i;
    local float X, Y, bw, bh, fAlpha;
    local Color Col;
    local R6RainbowAI AI;

    if (m_Player == None || m_Player.m_pawn == None || m_Player.m_TeamManager == None || m_bNoTags)
        return;
    C.UseVirtualSize(false);
    C.Style = 5;
    Col = m_Player.m_TeamManager.GetTeamColor();
    for (i = 0; i < 16; i++)
        m_iTagShown[i] = 0;
    for (i = 0; i < m_Group.Length && i < 16; i++)
    {
        AI = m_Group[i];
        if (AI == None || AI.Pawn == None)
            continue;
        if (!TagRect(C, AI.Pawn, string(i + 1), X, Y, bw, bh))
            continue;
        m_iTagShown[i] = 1;
        m_TagX[i] = X;
        m_TagY[i] = Y;
        m_TagW[i] = bw;
        m_TagH[i] = bh;
        fAlpha = 1.0;
        if (Abs(X + bw / 2.0 - 0.61 * C.SizeX) < m_fWeaponZoneX * C.SizeX && Y > m_fWeaponZoneY * C.SizeY)
            fAlpha = 0.4;
        DrawTag(C, string(i + 1), X, Y, bw, bh, Col, fAlpha);
    }
    DrawTagMarkers(C);
    DrawSniperTag(C);
}

// The terrorist tagged for the snipers: a red box with a T, flashing for a second.
function DrawSniperTag(Canvas C)
{
    local float X, Y, bw, bh, fT;
    local Color Col;

    if (m_tempTer == None || m_fLastTagTime <= 0.0)
        return;
    fT = m_Player.Level.TimeSeconds - m_fLastTagTime;
    if (fT > 1.0)
    {
        m_tempTer = None;
        return;
    }
    if (int(fT * 5.0) % 2 != 0)
        return;
    if (!TagRect(C, m_tempTer, "T", X, Y, bw, bh))
        return;
    Col.R = 220;
    Col.G = 40;
    Col.B = 40;
    Col.A = 255;
    DrawTag(C, "T", X, Y, bw, bh, Col, 1.0);
}

// The door tap (the team key's tap, the smart command's key). First tap: the team stacks and checks the door for
// traps, which stays shut. Second tap while it stands there: Ease Open & Clear; one that comes during the check is
// remembered and goes in when the check ends without a trap. At a trapped door the team says so and holds.
// With a group selected: the group's stack or breach.
function DoorTap(R6CircumstantialActionQuery Q, R6IORotatingDoor D, bool bFast)
{
    if (GroupActive())
    {
        GroupDoorTap(D);
        return;
    }
    if (m_CheckDoor == D && m_CheckTeam == m_Player.m_TeamManager)
    {
        m_bTapNext = true;
        m_bTapNextFast = bFast;
        log("[Cmd] tap next door=" $ D.Name @ "order=EaseClear fast=" $ bFast);
        CaptionOrder(class'SmartTargetBreach'.static.MethodLabel(class'SmartTargetBreach'.static.MethodByKey("EaseClear")) @ "next", "Stack & Check");
        return;
    }
    if (StackedAt(D))
    {
        if (DoorHasTrap(D))
            TrapHold(m_Player.m_TeamManager, class'SmartTargetDoorKit'.static.ScanTraps(D, TrapClasses));
        else
            EaseClearOrder(D, bFast);
        return;
    }
    if (GoingIn(D))
    {
        TapGoingIn(D);
        return;
    }
    FastBegin(m_Player.m_TeamManager, "tap", bFast);
    StackAt(Q, D, true);
}

// The door tap of a selected group: its stack and the trap scan, or its breach once it stands there. It never goes in
// at a trap it has found. A tap with no scan of this door by this group, because it is still to come or was given up
// (GroupCheckDrop), does the scan and leaves the door shut; the next tap goes in.
function GroupDoorTap(R6IORotatingDoor D)
{
    if (m_bBreachPending && D == m_GroupDoor)
        return;   // they are going in
    BreachCancel(m_Player.m_TeamManager, "order");
    if (GroupStackedAt(D))
    {
        if (m_GroupScanDoor != D || m_GroupCheckDoor == D)
        {
            if (m_GroupCheckDoor != D)
                m_bGroupCheckTraps = true;
            m_GroupCheckDoor = None;
            GroupLook(D);
            return;
        }
        GroupCheckDrop("order");
        if (DoorHasTrap(D))
            Caption(TeamCaptionFor(GroupFront(m_vGroupStack).m_TeamManager, "trap on the door"));
        else
            GroupBreach(D);
    }
    else
        GroupCheck(D, true);
}

// The command list's Stack & Check: the stack, the trap scan and a look, also when the team is stacked there already.
function StackCheckOrder(R6CircumstantialActionQuery Q, R6IORotatingDoor D)
{
    CheckOrder(Q, D, false, "Stack & Check");
}

// A check from the command list at the list's door, and its [Cmd] order line. It never opens the door to go in: that is
// the tap's second step, for the team and for a selected group.
function CheckOrder(R6CircumstantialActionQuery Q, R6IORotatingDoor D, bool bTrapsOnly, string sLabel)
{
    m_Player.m_RequestedCircumstantialAction = Q;
    GroupSync();
    if (GroupActive())
        GroupCheck(D, bTrapsOnly);
    else
        StackAt(Q, D, bTrapsOnly);
    OrderLine(string(D.Name), sLabel);
}

// The one-tap command. The pad sends it a double-tap window after the LB tap; the tap itself sent
// SmartAim, so what the crosshair was on at the tap is what the command acts on.
function SmartCommand()
{
    m_bSnapActive = m_fSnapAt > 0.0 && m_Player != None && m_Player.Level.TimeSeconds - m_fSnapAt <= m_fSnapMax;
    SmartCommandNow();
    m_bSnapActive = false;
    m_fSnapAt = 0.0;
    m_SnapActor = None;
}

function SmartCommandNow()
{
    local R6CircumstantialActionQuery Q;
    local R6IORotatingDoor D;
    local vector vSaved;
    local bool bHave;
    local Actor A;
    local bool bFast;

    if (m_Player == None || m_Player.m_pawn == None || m_Player.m_TeamManager == None)
        return;
    // Refusals say why: a command key that does nothing with no log line looks like a lost key.
    if (!m_Player.CanIssueTeamOrder())
    {
        log("[SmartTarget] smart command refused: cannot issue team orders (alone, team on a ladder, or planning)");
        return;
    }
    if (bVisible || m_Player.m_bAMenuIsDisplayed)
    {
        log("[SmartTarget] smart command refused: a rose or menu is open (team rose" @ bVisible @ "menu" @ m_Player.m_bAMenuIsDisplayed $ ")");
        return;
    }

    // Fast: the Run input held at the tap makes the order Fast: Shift where the profile binds Shift to
    // Run, the pad's L3 (its mapper holds Run for an LB tap). The mod never sees the Shift key itself here: a key the
    // game binds (Zoom, Run) does not reach this interaction (a run logged no Shift event). A selected group is operators of any team, not a team's order: no Fast there.
    bFast = m_Player.m_bPlayerRun != 0;
    if (bFast && GroupActive())
    {
        log("[Fast] unsupported route=group");
        bFast = false;
    }
    Q = m_Player.m_CurrentCircumstantialAction;
    bHave = (Q != None && Q.iHasAction == 1);
    m_Player.m_RequestedCircumstantialAction = Q;

    // 0. A Rainbow under the crosshair is selected (or deselected), a terrorist is tagged for the
    //    snipers.
    GroupSync();
    if (m_bSnapActive)
        A = m_SnapActor;
    else
        A = ActorAhead();
    if (R6Rainbow(A) != None && A != m_Player.m_pawn)
    {
        GroupToggle(R6Rainbow(A));
        return;
    }
    if (R6Terrorist(A) != None && Pawn(A).IsAlive())
    {
        TagTarget(R6Terrorist(A));
        return;
    }

    // 1. A closed door under the crosshair.
    if (bHave)
    {
        D = R6IORotatingDoor(Q.aQueryTarget);
        // The door the team is going in by: the game calls it open past 90 deg, and its default order would close it.
        if (D != None && !GroupActive() && GoingIn(D))
        {
            TapGoingIn(D);
            return;
        }
        if (D != None && D.m_bIsDoorClosed && !D.m_bTreatDoorAsWindow)
        {
            DoorTap(Q, D, bFast);
            return;
        }
        // 2. Another object with team orders: the game's default order for it.
        if (Q.aQueryTarget != None && Q.aQueryTarget != m_Player)
        {
            if (GroupActive())
            {
                // A team order would reach the whole team, not the selected operators.
                log("[SmartTarget] group: order on" @ Q.aQueryTarget @ "refused, a group is selected:" $ GroupText());
                ShowHud("Clear selection first");
                return;
            }
            ShowHud("Orders");
            BreachCancel(m_Player.m_TeamManager, "order");
            FastBegin(m_Player.m_TeamManager, "tap_order", bFast);
            m_Player.m_TeamManager.TeamActionRequest(Q);
            return;
        }
    }

    // With Rainbows selected, any other target is a move for them (the floor under walls and
    // ceilings is found for each). Double-tap LB still falls in.
    if (GroupActive() && DoorAhead() == None)
    {
        GroupMoveTo();
        return;
    }

    // 3. A closed door within reach ahead.
    D = DoorAhead();
    if (D != None && (Q != None || GroupActive()))
    {
        DoorTap(Q, D, bFast);
        return;
    }

    // 4. A floor, wall or corner: Team Move To the point, out of reach of "regroup" range.
    if (bHave && Q.aQueryTarget == m_Player && (m_bSmartActive || Q.iInRange == 0)
        && !(m_bSmartActive && VSize(m_vSmartPoint - m_Player.m_pawn.Location) <= m_Player.m_fCircumstantialActionRange))
    {
        vSaved = m_Player.m_vDefaultLocation;
        if (m_bSmartActive)
            m_Player.m_vDefaultLocation = m_vSmartPoint;
        m_Player.SetRequestedCircumstantialAction();
        m_Player.m_vDefaultLocation = vSaved;
        NoteMove(m_Player.m_vRequestedLocation);
        ShowHud("Move");
        m_vOrderPoint = m_Player.m_vRequestedLocation;
        m_fOrderAt = m_Player.Level.TimeSeconds;
        m_fOrderNextLog = m_fOrderAt;
        m_iOrderLogs = 0;
        log("[SmartTarget] smart command: move to" @ m_vOrderPoint);
        BreachCancel(m_Player.m_TeamManager, "order");
        FastBegin(m_Player.m_TeamManager, "tap_move", bFast);
        m_Player.m_TeamManager.TeamActionRequest(Q);
        return;
    }

    // 5. Nothing valid (or a spot at the player's feet): fall in.
    ShowHud("Fall in");
    log("[SmartTarget] smart command: fall in");
    BreachCancel(m_Player.m_TeamManager, "order");
    FastBegin(m_Player.m_TeamManager, "tap_fall_in", bFast);
    m_Player.RegroupOnMe();
}

//-----------------------------------------------------------------------------
// The team rose on its own key (alias SmartTeamRose): the game's team rose, with our
// orders-anywhere targets, for whatever is under the crosshair, door or not. Key down opens it
// with nothing highlighted; the mouse picks; key up or a click fires the highlighted entry.
// Key up on an entry with a submenu opens the submenu and leaves the rose open.
//-----------------------------------------------------------------------------

function OpenTeamRose()
{
    local R6CircumstantialActionQuery Q;

    if (m_Player == None || m_Player.m_pawn == None || bVisible || !m_Player.CanIssueTeamOrder())
        return;
    if (m_Player.m_bAMenuIsDisplayed || m_Player.Level.NetMode != NM_Standalone)
        return;

    Q = m_Player.m_CurrentCircumstantialAction;
    if (Q == None || Q.iHasAction != 1)
        return;

    PrepareTeamQuery();

    Q.iInRange = 0;     // the game draws the team rose only for a target out of reach
    m_bTeamRoseOpen = true;
    DisplayMenu(true);
    m_iCurrentMnuChoice = -1;
    LogTeamRoseLabels(Q);
}

// The game's requested query for a team order on what the crosshair is on, with our smart point as
// its location (the game reads the default location only during the call). The team rose and the
// command list both start from it.
function R6CircumstantialActionQuery PrepareTeamQuery()
{
    local vector vSaved;

    vSaved = m_Player.m_vDefaultLocation;
    if (m_bSmartActive)
        m_Player.m_vDefaultLocation = m_vSmartPoint;
    m_Player.SetRequestedCircumstantialAction();
    m_Player.m_vDefaultLocation = vSaved;
    return m_Player.m_RequestedCircumstantialAction;
}

// One pick of the game's team rose on the requested query (PrepareTeamQuery): slot iItem, or its
// sub-entry iSubItem (-1: none); a right click (bZulu) queues it on Zulu. The same path as the
// rose's own clicks (ItemClicked / ItemRightClicked), so Cover Here, ROE and a selected group's move
// behave as on the rose. Logs one [Cmd] order line.
function TeamPick(int iItem, int iSubItem, bool bZulu, string sLabel)
{
    local R6CircumstantialActionQuery R;
    local int iAction, iSub;

    FastDrop(m_Player.m_TeamManager);
    R = m_Player.m_RequestedCircumstantialAction;
    if (R == None || m_Player.m_TeamManager == None || iItem < 0 || iItem > 3)
        return;
    iAction = R.iTeamActionIDList[iItem];
    iSub = -1;
    if (iSubItem >= 0)
    {
        m_iCurrentSubMnuChoice = iItem;
        m_iCurrentMnuChoice = iSubItem;
        iSub = R.iTeamSubActionsIDList[iItem * 4 + iSubItem];
    }
    else
    {
        m_iCurrentSubMnuChoice = -1;
        m_iCurrentMnuChoice = iItem;
    }
    if (bZulu)
        ItemRightClicked(m_iCurrentMnuChoice);
    else
        ItemClicked(m_iCurrentMnuChoice);
    m_iCurrentMnuChoice = -1;
    m_iCurrentSubMnuChoice = -1;
    log("[Cmd] order team=" $ m_Player.m_TeamManager.m_iRainbowTeamName @ "target=" $ R.aQueryTarget.Name @ "order=" $ sLabel @ "action=" $ iAction @ "sub=" $ iSub @ "zulu=" $ bZulu);
}

// The [Cmd] order line for an order that is not a door's or the rose's (go codes, team commands,
// Stack & Check).
function OrderLine(string sTarget, string sLabel)
{
    log("[Cmd] order team=" $ m_Player.m_TeamManager.m_iRainbowTeamName @ "target=" $ sTarget @ "order=" $ sLabel @ "action=-1 sub=-1 zulu=False");
}

//-----------------------------------------------------------------------------
// Door orders, shared by the 8-way wheel and the command list.
//-----------------------------------------------------------------------------

// What stops a door order: "" when it may go.
function string DoorRefusal(R6IORotatingDoor D)
{
    if (D == None || D.bDeleteMe || m_Player == None || m_Player.m_TeamManager == None)
        return "door changed";
    if (m_Player.m_pawn == None || !m_Player.m_pawn.IsAlive())
        return "dead";
    if (!m_Player.CanIssueTeamOrder())
        return "cannot issue team orders";
    return "";
}

// One door order (the caller checked DoorRefusal). iSector is the wheel's sector
// (SmartTargetCmdEntries): 1 Stack Up, 7 ROE, else the stock order for the door's state
// (bDoorOpen, as the caller showed it) with the stock sub-action iSubAction (-1: none).
function DoorOrder(R6CircumstantialActionQuery Q, R6IORotatingDoor D, int iSector, bool bDoorOpen, int iSubAction, bool bZulu, string sLabel)
{
    if (iSector == 7)
    {
        CmdRoe();
        log("[Cmd] order team=" $ m_Player.m_TeamManager.m_iRainbowTeamName @ "door=" $ D.Name @ "order=ROE action=-1 sub=-1 zulu=False now=" $ class'SmartTargetAdv'.static.RoeText(m_Player));
        return;
    }
    // (ROE changes no movement: a Fast token goes on through it.)
    FastDrop(m_Player.m_TeamManager);
    if (iSector == 1)
    {
        CmdStack(Q, D);
        if (m_StackedDoor != D)
            return;
        log("[Cmd] order team=" $ m_Player.m_TeamManager.m_iRainbowTeamName @ "door=" $ D.Name @ "order=Stack Up action=-1 sub=-1 zulu=False");
        CaptionOrder(sLabel);
        return;
    }
    DoorStockOrder(Q, D, class'SmartTargetCmdEntries'.static.DoorAction(iSector, bDoorOpen), iSubAction, bZulu, sLabel);
}

// Every stock door order goes out here (eDoorCircumstantialAction iAction, sub-action iSubAction):
// an armed Stack & Check is dropped, then the game's own team request, or its Zulu queue.
function DoorStockOrder(R6CircumstantialActionQuery Q, R6IORotatingDoor D, int iAction, int iSubAction, bool bZulu, string sLabel)
{
    CancelCheck("order");
    // SPIKE (2026-12-03, tested with the command list): a closed door's Open, Grenade & Clear
    // (stock action 4) with a grenade, not queued on Zulu, at an unlocked door is the
    // crack-peek-throw-flood entry (SmartTargetCQB), for the wheel and the list alike. Zulu, an open
    // door (action 8) and a locked door keep the stock order.
    if (!bZulu && iAction == 4 && iSubAction >= 9 && !D.m_bIsDoorLocked)
    {
        log("[Cmd] order team=" $ m_Player.m_TeamManager.m_iRainbowTeamName @ "door=" $ D.Name @ "order=" $ sLabel @ "action=" $ iAction @ "sub=" $ iSubAction @ "zulu=" $ bZulu @ "cqb=1");
        CaptionOrder(sLabel);
        CqbStart(D, Q, iSubAction);
        return;
    }
    // Close at a door that swings toward the team (bug 5): the stock closer stands on the node, in the leaf's
    // way, and the bumped leaf swings open again. Our close: the closer steps out of the arc, then shuts it.
    if (!bZulu && iAction == int(D.eDoorCircumstantialAction.CA_Close) && !D.m_bIsDoorClosed
        && class'SmartTargetDoorKit'.static.SwingsToward(D, class'SmartTargetDoorKit'.static.IntoRoom(D, m_Player.m_pawn.Location))
        && StartCloseJob(D))
    {
        log("[Cmd] order team=" $ m_Player.m_TeamManager.m_iRainbowTeamName @ "door=" $ D.Name @ "order=" $ sLabel @ "action=" $ iAction @ "sub=" $ iSubAction @ "zulu=False arc_safe=1");
        CaptionOrder(sLabel);
        return;
    }
    Q.aQueryTarget = D;
    if (bZulu)
        m_Player.m_TeamManager.TeamActionRequestWaitForZuluGoCode(Q, iAction, iSubAction);
    else
        m_Player.m_TeamManager.TeamActionRequestFromRoseDesVents(Q, iAction, iSubAction);
    log("[Cmd] order team=" $ m_Player.m_TeamManager.m_iRainbowTeamName @ "door=" $ D.Name @ "order=" $ sLabel @ "action=" $ iAction @ "sub=" $ iSubAction @ "zulu=" $ bZulu);
    if (bZulu)
        CaptionOrder(sLabel @ "on Zulu", sLabel);
    else
        CaptionOrder(sLabel);
}

//-----------------------------------------------------------------------------
// The 8-way command wheel (SmartTargetCmdWheel): opened here for a door, so the game's team rose
// keeps every other target. The wheel has no key of its own; the team key's release comes here.
//-----------------------------------------------------------------------------

function SmartTargetCmdWheel CmdWheel()
{
    local int i;

    if (m_Player == None || m_Player.Player == None)
        return None;
    for (i = 0; i < m_Player.Player.LocalInteractions.Length; i++)
        if (SmartTargetCmdWheel(m_Player.Player.LocalInteractions[i]) != None
            && SmartTargetCmdWheel(m_Player.Player.LocalInteractions[i]).m_Player == m_Player)
            return SmartTargetCmdWheel(m_Player.Player.LocalInteractions[i]);
    return None;
}

// The command list (SmartTargetCmdList) on this controller.
function SmartTargetCmdList CmdList()
{
    local int i;

    if (m_Player == None || m_Player.Player == None)
        return None;
    for (i = 0; i < m_Player.Player.LocalInteractions.Length; i++)
        if (SmartTargetCmdList(m_Player.Player.LocalInteractions[i]) != None
            && SmartTargetCmdList(m_Player.Player.LocalInteractions[i]).m_Player == m_Player)
            return SmartTargetCmdList(m_Player.Player.LocalInteractions[i]);
    return None;
}

function bool CmdListUp()
{
    local SmartTargetCmdList L;

    L = CmdList();
    return L != None && L.bVisible;
}

// Opens the command list for what the crosshair is on: a door (not one treated as a window) with the
// circumstantial query, as the wheel; any other target with the requested query (PrepareTeamQuery),
// as the team rose; nothing with neither. Single player only, as the roses.
// What the LB cascade orders, in order: (1) a door (not a window-door) from the circumstantial query;
// (2) what the crosshair is on when it is a living operative other than the player or a living terrorist
// who has not surrendered; (3) the requested query's target (PrepareTeamQuery: the floor, a hostage, a
// ladder, a device, a surrendered terrorist...); (4) nothing. Q and D come back for the order paths.
function Actor CmdTarget(out R6CircumstantialActionQuery Q, out R6IORotatingDoor D)
{
    local Actor A;
    local R6Rainbow R;
    local R6Terrorist X;

    D = None;
    Q = m_Player.m_CurrentCircumstantialAction;
    if (Q != None && Q.iHasAction == 1)
    {
        D = R6IORotatingDoor(Q.aQueryTarget);
        if (D != None && D.m_bTreatDoorAsWindow)
            D = None;
        if (D != None)
        {
            m_Player.SetRequestedCircumstantialAction();
            return D;
        }
    }
    A = ActorAhead();
    R = R6Rainbow(A);
    X = R6Terrorist(A);
    Q = PrepareTeamQuery();
    if (R != None && R != m_Player.Pawn && R.IsAlive())
        return R;
    if (X != None && X.IsAlive() && !X.m_bIsKneeling)
        return X;
    if (Q != None && Q.iHasAction == 1 && Q.aQueryTarget != None)
        return Q.aQueryTarget;
    Q = None;
    return None;
}

// Opens the LB cascade for what CmdTarget finds. Single player only, as the roses.
function OpenCmdList()
{
    local R6CircumstantialActionQuery Q;
    local R6IORotatingDoor D;
    local SmartTargetCmdList L;
    local Actor T;
    local int iDropped;

    L = ListForOpen(iDropped);
    if (L == None)
        return;
    T = CmdTarget(Q, D);
    L.OpenFor(Q, D, T);
    if (iDropped != 0)
        log("[Cmd] list: action hold dropped");
}

// The refusals both pages share; the list when it may open. An Action hold under way would open the game's
// team rose over the page at 0.4 s, and its release would send the default order: the page takes over, so
// the hold is dropped.
// Opens the RB TEAM page (single player), with the cascade's refusals.
function OpenTeamPage()
{
    local SmartTargetCmdList L;
    local int iDropped;

    L = ListForOpen(iDropped, true);
    if (L == None)
        return;
    L.OpenTeam();
    if (iDropped != 0)
        log("[Cmd] list: action hold dropped");
}

// bTeamPage: the TEAM page orders the other teams too, so it opens for a player whose own team has no other
// member (the stock CanIssueTeamOrder refuses a team of one; the single-player go rose it replaces never
// asked). Its lines grey per team. The planning map still refuses it.
function SmartTargetCmdList ListForOpen(out int iDropped, optional bool bTeamPage)
{
    local SmartTargetCmdList L;

    iDropped = 0;
    if (m_Player == None || m_Player.m_pawn == None || m_Player.m_TeamManager == None || bVisible || m_Player.m_bAMenuIsDisplayed)
        return None;
    if (m_Player.Level.NetMode != NM_Standalone)
        return None;
    if (bTeamPage)
    {
        if (m_Player.Level.m_bInGamePlanningActive)
        {
            log("[Cmd] refused: the planning map is up");
            return None;
        }
    }
    else if (!m_Player.CanIssueTeamOrder())
    {
        log("[Cmd] refused: cannot issue team orders");
        return None;
    }
    L = CmdList();
    if (L == None)
        return None;
    if (m_bActionKeyDown)
    {
        iDropped = 1;
        m_bIgnoreNextActionKeyRelease = true;
        if (m_Player.m_RequestedCircumstantialAction != None)
            m_Player.m_RequestedCircumstantialAction.m_bNeedsTick = false;
    }
    return L;
}

// Opens the wheel when the circumstantial target is a door (not one treated as a window). True when
// the key press is spoken for: the wheel opened, or a team that cannot take orders was refused.
function bool OpenCmdWheel()
{
    local R6CircumstantialActionQuery Q;
    local R6IORotatingDoor D;
    local SmartTargetCmdWheel W;

    if (m_Player == None || m_Player.m_pawn == None || bVisible || m_Player.m_bAMenuIsDisplayed)
        return false;
    if (m_Player.Level.NetMode != NM_Standalone)
        return false;
    Q = m_Player.m_CurrentCircumstantialAction;
    if (Q == None || Q.iHasAction != 1)
        return false;
    D = R6IORotatingDoor(Q.aQueryTarget);
    if (D == None || D.m_bTreatDoorAsWindow)
        return false;
    if (!m_Player.CanIssueTeamOrder())
    {
        log("[Cmd] refused: cannot issue team orders");
        return true;
    }
    W = CmdWheel();
    if (W == None)
        return false;
    m_Player.SetRequestedCircumstantialAction();
    W.OpenAt(D, Q);
    return true;
}

function ReleaseCmdWheel()
{
    local SmartTargetCmdWheel W;

    W = CmdWheel();
    if (W != None && W.bVisible)
        W.Release();
}

// Drops an armed or running Stack & Check: a later order to the team replaces it, so a
// check armed on one door never fires at another or during an entry.
function CancelCheck(string sWhy)
{
    // A later order drops a pending Close too: its shut would meet the next entry.
    CloseJobCancel(sWhy);
    // And whatever else the player's team still has: its breach order, a Defuse Trap that waits.
    if (m_Player != None)
        BreachCancel(m_Player.m_TeamManager, sWhy);
    if (m_Cqb != None)
        m_Cqb.Cancel(sWhy);
    ForgetStack(sWhy);
}

//-----------------------------------------------------------------------------
// Breach slice A: the team door orders. BreachOrder is
// the one entry point (console names, the command list). One running order per team.
//-----------------------------------------------------------------------------

function int TeamSlot(R6RainbowTeam T)
{
    return Clamp(T.m_iRainbowTeamName, 0, 2);
}

function SmartTargetBreach BreachRunner(R6RainbowTeam T)
{
    local int i;

    i = TeamSlot(T);
    if (m_Breach[i] == None)
        m_Breach[i] = new(None) class'SmartTargetBreach';
    return m_Breach[i];
}

// Starts method iMethod (SmartTargetBreach.M_*) for team T at door D, on Zulu when bZulu. Refused orders
// log `[Breach] refused ...` and `[Cmd] refused: <why>`. True when started.
function bool BreachOrder(R6RainbowTeam T, R6IORotatingDoor D, int iMethod, bool bZulu)
{
    local SmartTargetBreach B;
    local string sWhy, sLabel;

    sLabel = class'SmartTargetBreach'.static.MethodLabel(iMethod);
    if (m_Player == None || m_Player.m_pawn == None || !m_Player.m_pawn.IsAlive())
        sWhy = "dead";
    else if (T == None || D == None || D.bDeleteMe)
        sWhy = "no door";
    else if (T == m_Player.m_TeamManager && !m_Player.CanIssueTeamOrder())
        sWhy = "cannot issue team orders";
    else if (sLabel == "")
        sWhy = "no such order";
    // The new order must pass its gate before the running one is dropped (a refused order keeps the old one).
    if (sWhy == "")
        sWhy = class'SmartTargetBreach'.static.Gate(T, D, iMethod);
    if (sWhy == "")
    {
        B = BreachRunner(T);
        B.Cancel("new_order");
        if (T == m_Player.m_TeamManager)
            CancelCheck("order");
        sWhy = B.Start(self, T, D, iMethod, bZulu);
    }
    if (sWhy != "")
    {
        log("[Breach] refused team=" $ T.m_iRainbowTeamName @ "door=" $ D.Name @ "method=" $ class'SmartTargetBreach'.static.MethodKey(iMethod) @ "reason=" $ class'SmartTargetBreach'.static.Underscore(sWhy));
        log("[Cmd] refused:" @ sWhy);
        CaptionOrder(sLabel $ ":" @ sWhy, "Not" @ sLabel);
        return false;
    }
    log("[Cmd] order team=" $ T.m_iRainbowTeamName @ "door=" $ D.Name @ "order=" $ sLabel @ "action=-1 sub=-1 zulu=" $ bZulu @ "breach=" $ class'SmartTargetBreach'.static.MethodKey(iMethod));
    if (bZulu)
        CaptionOrder(sLabel @ "on Zulu", sLabel);
    else
        CaptionOrder(sLabel);
    FastDrop(T);
    return true;
}

// The door a console breach order is for: the test door, else the closed door ahead, else the nearest
// door within 400 uu.
function R6IORotatingDoor BreachDoor()
{
    local R6IORotatingDoor D, Best;
    local float f, fBest;

    if (m_BreachTestDoor != None && !m_BreachTestDoor.bDeleteMe)
        return m_BreachTestDoor;
    Best = DoorAhead();
    if (Best != None)
        return Best;
    fBest = 400.0;
    foreach m_Player.AllActors(class'R6IORotatingDoor', D)
    {
        if (D.m_bTreatDoorAsWindow)
            continue;
        f = VSize(D.Location - m_Player.m_pawn.Location);
        if (f < fBest)
        {
            fBest = f;
            Best = D;
        }
    }
    return Best;
}

// Any other order to a team stops its running breach order first, so the player's order is the last
// word: the stock rose's clicks (and the list's query lines, which go through them), the go codes but Zulu, team
// holds and regroups, the Action key's team order, Stack & Check and Stack Up; the door and breach orders come
// through CancelCheck. Every order the mod sees passes here.
function BreachCancel(R6RainbowTeam T, string sWhy)
{
    FastDrop(T);
    if (T != None && m_Breach[TeamSlot(T)] != None)
        m_Breach[TeamSlot(T)].Cancel(sWhy);
    if (T != None && T == m_CloseTeam)
        CloseJobCancel(sWhy);
    EndTrapWait(T, sWhy);
    if (T != None && T == m_ReadyTeam)
        ForgetStack(sWhy);
}

// A pending Close (StartCloseJob) is dropped: a later order, a team switch or a group order took the team.
// The closer is let go only if he is still on his way to the safe spot.
function CloseJobCancel(string sWhy)
{
    local R6RainbowAI AI;

    if (m_CloseJobDoor == None)
        return;
    log("[Cmd] close cancelled door=" $ m_CloseJobDoor.Name @ "by=" $ class'SmartTargetBreach'.static.Underscore(sWhy)
        @ "step=" $ m_iCloseStep);
    if (m_Closer != None && m_iCloseStep == 1)
    {
        AI = R6RainbowAI(m_Closer.Controller);
        if (AI != None && AI.IsInState('FindPathToTarget'))
        {
            AI.NextState = 'None';
            AI.GotoState('HoldPosition');
        }
    }
    m_CloseJobDoor = None;
    m_Closer = None;
    m_CloseTeam = None;
    m_iCloseStep = 0;
}

// The TEAM lines queued on Zulu.
function int ZuluQueueCount()
{
    return m_ZqCode.Length;
}

function bool QueueOnZulu(int iCode, int iMask, string sLabel)
{
    local int i;

    if (m_ZqCode.Length >= 8)
    {
        log("[Cmd] refused: zulu queue full");
        return false;
    }
    i = m_ZqCode.Length;
    m_ZqCode[i] = iCode;
    m_ZqMask[i] = iMask;
    m_ZqLabel[i] = sLabel;
    return true;
}

// A Zulu reaching the teams in iMask: each queued line fires once for the live teams it still waits
// for among them; those bits are cleared even for a dead team; spent entries are dropped. Returns the
// teams the lines went out to.
function int ZuluRelease(int iMask)
{
    local int i, ti, m, n;
    local SmartTargetCmdCtx X;
    local array<int> Codes, Masks;
    local array<string> Labels;

    // Take the due shares first, so a line fired below cannot touch the queue under the loop.
    for (i = 0; i < m_ZqCode.Length; i++)
    {
        m = m_ZqMask[i] & iMask;
        if (m == 0)
            continue;
        m_ZqMask[i] = m_ZqMask[i] & ~iMask;
        Codes[Codes.Length] = m_ZqCode[i];
        Masks[Masks.Length] = m;
        Labels[Labels.Length] = m_ZqLabel[i];
    }
    for (i = m_ZqCode.Length - 1; i >= 0; i--)
        if (m_ZqMask[i] == 0)
        {
            m_ZqCode.Remove(i, 1);
            m_ZqMask.Remove(i, 1);
            m_ZqLabel.Remove(i, 1);
        }
    X = new(None) class'SmartTargetCmdCtx';
    for (i = 0; i < Codes.Length; i++)
    {
        class'SmartTargetTeamOrders'.static.FillTeams(self, X);
        m = Masks[i];
        for (ti = 0; ti < 3; ti++)
            if (X.TeamLive[ti] == 0)
                m = m & ~(1 << ti);
        if (m == 0)
            continue;
        X.iTicks = m;
        if (class'SmartTargetTeamOrders'.static.Fire(self, X, Codes[i], false, false, Labels[i], true))
            for (ti = 0; ti < 3; ti++)
                if ((m & (1 << ti)) != 0)
                    n++;
    }
    return n;
}

// The Zulu go code for team slot ti only (the TEAM page's Zulu).
function BreachZuluTeam(int ti)
{
    if (ti >= 0 && ti < 3 && m_Breach[ti] != None && m_Breach[ti].Active())
        m_Breach[ti].ZuluPressed();
}

function BreachCancelAll(string sWhy)
{
    local int i;

    for (i = 0; i < 3; i++)
        if (m_Breach[i] != None)
            m_Breach[i].Cancel(sWhy);
    if (m_TrapWaitDoor != None)
        TrapWaitOver(sWhy);
}

// The Zulu go code, from whatever input gave it, before the stock reset runs.
function BreachZulu()
{
    local int i;

    for (i = 0; i < 3; i++)
        if (m_Breach[i] != None && m_Breach[i].Active())
            m_Breach[i].ZuluPressed();
}

// A key press bound to a go code or a team hold/regroup (the stock execs run after this; nothing is eaten).
function BreachKeyWatch(EInputKey eKey)
{
    if (eKey == IK_None || m_Player.m_TeamManager == None)
        return;
    if (eKey == m_Player.GetKey("GoCodeZulu"))
    {
        BreachZulu();
        class'SmartTargetTeamOrders'.static.ZuluStock(self);
    }
    else if (eKey == m_Player.GetKey("ToggleAllTeamsHold"))
        BreachCancelAll("order");
    else if (eKey == m_Player.GetKey("GoCodeAlpha") || eKey == m_Player.GetKey("GoCodeBravo") || eKey == m_Player.GetKey("GoCodeCharlie")
        || eKey == m_Player.GetKey("ToggleTeamHold") || eKey == m_Player.GetKey("RegroupOnMe"))
        BreachCancel(m_Player.m_TeamManager, "order");
}

// The stock rose's clicks: a team order (the ROE toggle is not one).
function ItemClicked(int iItem)
{
    if (!RoeClick(iItem))
        BreachCancel(m_Player.m_TeamManager, "order");
    Super.ItemClicked(iItem);
}

function ItemRightClicked(int iItem)
{
    if (!RoeClick(iItem))
        BreachCancel(m_Player.m_TeamManager, "order");
    Super.ItemRightClicked(iItem);
}

function bool RoeClick(int iItem)
{
    local R6CircumstantialActionQuery R;

    R = m_Player.m_RequestedCircumstantialAction;
    if (R == None)
        R = m_Player.m_CurrentCircumstantialAction;
    return R != None && m_iCurrentSubMnuChoice < 0 && iItem >= 0 && iItem < 4
        && R.iTeamActionIDList[iItem] == class'SmartTargetAdv'.static.RoeId();
}

// A console breach order (Cmd<Method>_EX): the player's team, the door ahead.
function BreachCmd(string sKey)
{
    local bool bZulu;

    bZulu = m_bBreachZuluNext;
    m_bBreachZuluNext = false;
    BreachOrder(m_Player.m_TeamManager, BreachDoor(), class'SmartTargetBreach'.static.MethodByKey(sKey), bZulu);
}

// The door zone rule: built once the player has a pawn in a single-player mission, and again after a restart (the
// new CA finds the manager, whose reset cleared it).
//-----------------------------------------------------------------------------
// The weapon guard (missing a weapon after switching operators). Two weapon changes that
// overlap on one member (the breach order's switch to the item-slot gun and the pack AI's re-arm,
// ECTRainbowAI.EnsureRainbowIsArmed, or any two SwitchWeapon calls before the first change ends) leave him with
// nothing in hand: the second switch finds its weapon already in hand and sets no pending weapon
// (R6Rainbow.GetWeapon), and the end of its animation (R6Rainbow.ChangingWeaponEnd) puts that empty pending weapon
// in his hands. From then every change hangs: R6Rainbow.GetWeapon needs a weapon in hand, ChangingWeaponEnd
// returns without one, and the player's SwitchWeapon reads the empty hand (the "Accessed None" in our log).
// A member of the player's team (the player included) found with no weapon in hand, or changing with nothing to
// change to, for half a second is given the weapon of his current group (else his primary, else his pistol) and his
// group is set to it; the player's is raised in first person as the stock possession raises a changed weapon
// (R6RainbowTeam.UpdateFirstPersonWeaponMemory). A member whose group does not match the weapon in his hands has
// the group set. Every 0.25 s, at most four pawns.
//
//   [SmartTarget] weapon_guard who=<pawn> player=<b> why=<no_weapon|nothing_pending|group> engine=<weapon> cur=<n>
//-----------------------------------------------------------------------------
function WeaponGuard()
{
    local R6RainbowTeam T;
    local R6Rainbow R;
    local int i, k;
    local string sWhy;
    local float fNow;

    if (m_Player == None || m_Player.Level.NetMode != NM_Standalone)
        return;
    SwitchDueTick();
    // The CE pack's kill blood, switched off by CmdTestNoTerro_EX so its own tick dropped the removed terrorists, back on.
    if (m_KillBloodActor != None && m_Player.Level.TimeSeconds >= m_fKillBloodBackAt)
    {
        if (!m_KillBloodActor.bDeleteMe)
            m_KillBloodActor.SetPropertyText("bKillBlood", "True");
        log("[ZoneTest] kill_blood back=" $ m_KillBloodActor.GetPropertyText("bKillBlood"));
        m_KillBloodActor = None;
    }
    if (m_bTestAmmo && m_Player.Level.TimeSeconds >= m_fTestAmmoAt)
    {
        m_fTestAmmoAt = m_Player.Level.TimeSeconds + 1.0;
        TestAmmo();
    }
    T = m_Player.m_TeamManager;
    if (T == None)
        return;
    fNow = m_Player.Level.TimeSeconds;
    for (i = 0; i < T.m_iMemberCount && i < 4; i++)
    {
        R = T.m_Team[i];
        if (R == None || !R.IsAlive() || R.m_bIsClimbingLadder)
            continue;
        sWhy = "";
        if (R.EngineWeapon == None)
            sWhy = "no_weapon";
        else if (R.m_bChangingWeapon && R.PendingWeapon == None && !R.EngineWeapon.IsInState('RaiseWeapon')
            && !R.EngineWeapon.IsInState('DiscardWeapon'))
            sWhy = "nothing_pending";
        else if (!R.m_bChangingWeapon && R.PendingWeapon == None && R.GetWeaponInGroup(R.m_iCurrentWeapon) != R.EngineWeapon
            && R.EngineWeapon.m_InventoryGroup >= 1 && R.EngineWeapon.m_InventoryGroup <= 4)
        {
            log("[SmartTarget] weapon_guard who=" $ R.Name @ "player=" $ R.m_bIsPlayer @ "why=group engine=" $ R.EngineWeapon.Class.Name
                @ "cur=" $ R.m_iCurrentWeapon @ "to=" $ R.EngineWeapon.m_InventoryGroup);
            R.m_iCurrentWeapon = R.EngineWeapon.m_InventoryGroup;
        }
        k = GuardIndex(R);
        if (sWhy == "")
        {
            if (k >= 0)
                m_fGuardSince[k] = 0.0;
            continue;
        }
        if (k < 0)
        {
            k = m_GuardPawn.Length;
            m_GuardPawn[k] = R;
            m_fGuardSince[k] = 0.0;
        }
        if (m_fGuardSince[k] == 0.0)
            m_fGuardSince[k] = fNow;
        else if (fNow - m_fGuardSince[k] >= 0.5)
        {
            m_fGuardSince[k] = 0.0;
            ArmAgain(R, sWhy);
        }
    }
}

// Every weapon the player and his team carry (the four slots: primary, secondary and the two item slots, the breaching
// shotgun's among them) has a full clip and at least two spare, for the test list's "ammo is on" (a test aid only).
function TestAmmo()
{
    local R6Pawn P;
    local R6EngineWeapon W;
    local int i, k, nAdded;

    // The self-kit follows the player when he takes over another team member (the stock NextMember).
    P = R6Pawn(m_Player.Pawn);
    if (m_bTestKit && R6Rainbow(P) != None && P.IsAlive() && (P.m_WeaponsCarried[3] == None || !P.m_WeaponsCarried[3].IsA('SmartTargetBreachGun')))
        class'SmartTargetBreachGunTest'.static.KitSelf(self);
    for (k = -1; k < 4; k++)
    {
        if (k < 0)
            P = R6Pawn(m_Player.Pawn);
        else if (m_Player.m_TeamManager != None && k < m_Player.m_TeamManager.m_iMemberCount)
            P = m_Player.m_TeamManager.m_Team[k];
        else
            P = None;
        if (P == None || !P.IsAlive())
            continue;
        for (i = 0; i < 4; i++)
        {
            W = P.m_WeaponsCarried[i];
            if (W == None)
                continue;
            if (W.GetNbOfClips() < 2)
            {
                W.AddClips(2);
                nAdded++;
            }
            if (W.NumberOfBulletsLeftInClip() < W.GetClipCapacity() && !P.m_bReloadingWeapon)
                W.FullCurrentClip();
        }
    }
    if (nAdded > 0)
        log("[ZoneTest] ammo clips_added_to=" $ nAdded $ " weapons");
}

// An AI member's change to weapon group g, never on top of a change under way: R6RainbowAI.SwitchWeapon during a
// change sets the group without a pending weapon when the wanted weapon is still the one in hand, and the change's
// end then empties his hands (see WeaponGuard). His group is first set to the weapon in his hands, so the stock
// "already in this group" check sees the truth. Queued while he changes; WeaponGuard sends it when the change ends
// (dropped after 5 s or when the member is the player's).
function SwitchWhenFree(R6Rainbow R, int g)
{
    local int k;

    if (R == None || !R.IsAlive() || R6RainbowAI(R.Controller) == None)
        return;
    for (k = 0; k < m_SwitchDue.Length; k++)
        if (m_SwitchDue[k] == R)
            break;
    if (R.m_bChangingWeapon)
    {
        if (k == m_SwitchDue.Length || m_iSwitchTo[k] != g)
        {
            m_fSwitchAt[k] = m_Player.Level.TimeSeconds;
            log("[SmartTarget] weapon_switch who=" $ R.Name @ "to=" $ g @ "queued=True cur=" $ R.m_iCurrentWeapon);
        }
        m_SwitchDue[k] = R;
        m_iSwitchTo[k] = g;
        return;
    }
    if (k < m_SwitchDue.Length)
    {
        m_SwitchDue.Remove(k, 1);
        m_iSwitchTo.Remove(k, 1);
        m_fSwitchAt.Remove(k, 1);
    }
    SwitchNow(R, g);
}

function SwitchNow(R6Rainbow R, int g)
{
    if (R.EngineWeapon != None && R.GetWeaponInGroup(R.m_iCurrentWeapon) != R.EngineWeapon && R.EngineWeapon.m_InventoryGroup >= 1
        && R.EngineWeapon.m_InventoryGroup <= 4)
        R.m_iCurrentWeapon = R.EngineWeapon.m_InventoryGroup;
    if (R.GetWeaponInGroup(g) == None || R.GetWeaponInGroup(g) == R.EngineWeapon)
    {
        R.m_iCurrentWeapon = g;
        return;
    }
    R6RainbowAI(R.Controller).SwitchWeapon(g);
}

// The queued changes whose member is free again.
function SwitchDueTick()
{
    local int k;
    local R6Rainbow R;

    for (k = m_SwitchDue.Length - 1; k >= 0; k--)
    {
        R = m_SwitchDue[k];
        if (R != None && R.IsAlive() && R6RainbowAI(R.Controller) != None && R.m_bChangingWeapon
            && m_Player.Level.TimeSeconds - m_fSwitchAt[k] < 5.0)
            continue;
        if (R != None && R.IsAlive() && R6RainbowAI(R.Controller) != None && !R.m_bChangingWeapon)
        {
            log("[SmartTarget] weapon_switch who=" $ R.Name @ "to=" $ m_iSwitchTo[k] @ "queued=sent");
            SwitchNow(R, m_iSwitchTo[k]);
        }
        m_SwitchDue.Remove(k, 1);
        m_iSwitchTo.Remove(k, 1);
        m_fSwitchAt.Remove(k, 1);
    }
}

function int GuardIndex(R6Rainbow R)
{
    local int i;

    for (i = 0; i < m_GuardPawn.Length; i++)
        if (m_GuardPawn[i] == R)
            return i;
    return -1;
}

// The weapon of his current group, else his primary, else his pistol, with ammunition if one has it.
static function R6EngineWeapon UsableWeapon(R6Rainbow R)
{
    local R6EngineWeapon W;
    local int g;

    W = R.GetWeaponInGroup(R.m_iCurrentWeapon);
    if (W != None && W.HasAmmo())
        return W;
    for (g = 1; g <= 2; g++)
    {
        W = R.GetWeaponInGroup(g);
        if (W != None && W.HasAmmo())
            return W;
    }
    W = R.GetWeaponInGroup(R.m_iCurrentWeapon);
    if (W == None)
        W = R.GetWeaponInGroup(1);
    if (W == None)
        W = R.GetWeaponInGroup(2);
    return W;
}

function ArmAgain(R6Rainbow R, string sWhy)
{
    local R6EngineWeapon W;

    W = R.EngineWeapon;
    if (W == None || sWhy == "nothing_pending")
        W = UsableWeapon(R);
    if (W == None)
        return;
    R.PendingWeapon = None;
    R.m_bWeaponTransition = false;
    R.EngineWeapon = W;
    R.m_iCurrentWeapon = W.m_InventoryGroup;
    W.bHidden = false;
    R.AttachWeapon(W, W.m_AttachPoint);
    if (R.m_bIsPlayer && R6PlayerController(R.Controller) != None)
    {
        // As the stock possession raises a weapon changed under it: the first-person raise ends the change
        // (R6Weapons.FirstPersonAnimOver clears m_bChangingWeapon).
        R.m_bChangingWeapon = true;
        if (W.IsInState('RaiseWeapon'))
            W.BeginState();
        else
            W.GotoState('RaiseWeapon');
    }
    else
        R.m_bChangingWeapon = false;
    log("[SmartTarget] weapon_guard who=" $ R.Name @ "player=" $ R.m_bIsPlayer @ "why=" $ sWhy @ "engine=" $ W.Class.Name @ "cur=" $ R.m_iCurrentWeapon);
}

function ZonesTick()
{
    if (m_Player == None || m_Player.m_pawn == None || m_Player.Level.NetMode != NM_Standalone)
        return;
    if (m_Zones == None || m_Zones.bDeleteMe || !m_Zones.m_bBuilt)
        class'SmartTargetDoorZones'.static.Get(self);
}

// The door zone indicator beside the stock action icon (SmartTargetZoneHud): shown while the player holds a shotgun
// and aims at a zone of a door in reach, with the stock icon's HUD option on. No shotgun in hand: no query at all.
function ZoneHudTick(Canvas C)
{
    local R6IORotatingDoor D;
    local R6GameOptions GameOptions;
    local Pawn P;
    local int iAim, iGone;
    local bool bShow;

    if (m_Player != None)
        P = m_Player.m_pawn;
    if (P != None && P.IsAlive() && P.EngineWeapon != None && int(P.EngineWeapon.m_eWeaponType) == 3 && !m_bZoneHudOff
        && m_Zones != None && !m_Zones.bDeleteMe && m_Player.m_TeamManager != None && !m_Player.m_bAMenuIsDisplayed
        && !m_Player.Level.m_bInGamePlanningActive)
    {
        GameOptions = class'Actor'.static.GetGameOptions();
        if (GameOptions.HUDShowActionIcon || m_Player.m_bShowCompleteHUD)
        {
            iAim = m_Zones.ZoneUnderAim(P, D);
            if (iAim != 0)
            {
                iGone = m_Zones.Gone(D);
                bShow = (iGone & 7) != 7;
            }
        }
    }
    if (!bShow)
    {
        if (m_sZoneAimSig != "")
        {
            m_sZoneAimSig = "";
            log("[Zone] aim_off");
        }
        return;
    }
    class'SmartTargetZoneHud'.static.Draw(C, self, D, iAim, iGone, class'SmartTargetZoneHud'.static.HingeRight(D, m_Player.Rotation));
}

function BreachTick()
{
    local int i;

    if (m_Player == None)
        return;
    for (i = 0; i < 3; i++)
        if (m_Breach[i] != None && m_Breach[i].Active())
            m_Breach[i].Tick();
    TrapWaitTick();
    if (m_iBreachTestKill != 0 || m_iBreachTestZulu != 0 || m_iBreachTestGo != 0 || m_iBreachTestStay != 0 || m_iBreachTestPossess != 0)
        class'SmartTargetBreachTest'.static.Tick(self);
}

// The team status line of a running breach order: the stock team state when one exists (iStockState >= 0),
// and our caps text (SmartTarget.int [Status], English when the file is not found). "" clears the line.
function BreachStatus(R6RainbowTeam T, string sKey, int iStockState)
{
    local string sText, sSrc;

    switch (iStockState)
    {
        case 1: T.SetTeamState(TS_Waiting); break;
        case 2: T.SetTeamState(TS_Holding); break;
        case 8: T.SetTeamState(TS_LockPicking); break;
        case 9: T.SetTeamState(TS_OpeningDoor); break;
        case 10: T.SetTeamState(TS_ClosingDoor); break;
        case 13: T.SetTeamState(TS_ClearingRoom); break;
        case 14: T.SetTeamState(TS_Grenading); break;
        case 20: T.SetTeamState(TS_SettingBreach); break;
    }
    if (sKey == "")
    {
        m_sStatusOf[TeamSlot(T)] = "";
        return;
    }
    sText = Localize("Status", sKey, "SmartTarget");
    sSrc = "int";
    if (sText == "" || InStr(sText, "<?") >= 0)
    {
        sText = class'SmartTargetBreach'.static.StatusFallback(sKey);
        sSrc = "fallback";
    }
    // Each team's status belongs to that team only: it shows while it is the player's team.
    m_sStatusOf[TeamSlot(T)] = class'SmartTargetDecide'.static.TeamLabel(T.m_iRainbowTeamName) $ ":" @ sText;
    log("[Breach] status team=" $ T.m_iRainbowTeamName @ "text=" $ class'SmartTargetBreach'.static.Underscore(sText) @ "src=" $ sSrc);
}

// Fast orders: one token per team, made before the order is dispatched and ended
// at its real end (SmartTargetFast). The player's own Run is never touched. bFast false still ends the team's old
// token: a newer order replaces it.
function SmartTargetFast FastObj()
{
    if (m_Fast == None)
    {
        m_Fast = new(None) class'SmartTargetFast';
        m_Fast.CA = self;
    }
    return m_Fast;
}

function FastBegin(R6RainbowTeam T, string sRoute, bool bFast, optional bool bZulu)
{
    if (T == None || m_Player == None)
        return;
    if (bFast)
        FastObj().Begin(T, sRoute, bZulu);
    else if (m_Fast != None)
        m_Fast.EndTeam(T, "new_order");
}

// Any order dispatched without a token of its own ends the team's token (a newer order replaces it). A token made in
// this same instant is the order being dispatched: it stays.
function FastDrop(R6RainbowTeam T)
{
    if (m_Fast != None && T != None)
        m_Fast.Drop(T);
}

function FastDropAll()
{
    local int i;

    if (m_Fast != None)
        for (i = 0; i < 3; i++)
            m_Fast.DropSlot(i);
}

function FastEnd(R6RainbowTeam T, string sWhy)
{
    if (m_Fast != None)
        m_Fast.EndTeam(T, sWhy);
}

function FastOrderOver(R6RainbowTeam T, string sOutcome)
{
    if (m_Fast != None)
        m_Fast.OrderOver(T, sOutcome);
}

function FastTick()
{
    if (m_Fast != None)
        m_Fast.Tick();
}

function bool FastLive(R6RainbowTeam T)
{
    return m_Fast != None && T != None && m_Fast.Live(TeamSlot(T));
}

// The approach watch: a door or breach order fired from the cascade, its team's approach to
// the door sampled each frame (who moved, who ran: moving and not walking, the top speed), one `[Cmd] approach`
// line when it ends: 1.5 s after the last AI member stopped, 6 s with nobody moving, the 15 s cap, or the next one.
function ApproachStart(R6RainbowTeam T, string sOrder, bool bFast)
{
    local int i;

    if (m_ApprTeam != None)
        ApproachEnd("next");
    if (T == None || m_Player == None)
        return;
    m_ApprTeam = T;
    m_sApprOrder = sOrder;
    m_bApprFast = bFast;
    m_fApprAt = m_Player.Level.TimeSeconds;
    m_fApprMovedAt = 0.0;
    m_fApprSpeedMax = 0.0;
    for (i = 0; i < 4; i++)
    {
        m_iApprMove[i] = 0;
        m_iApprRun[i] = 0;
    }
}

function ApproachTick()
{
    local int i;
    local R6Rainbow R;
    local vector V;
    local float f, fNow;
    local SmartTargetBreach B;

    if (m_ApprTeam == None || m_Player == None)
        return;
    fNow = m_Player.Level.TimeSeconds;
    for (i = 0; i < m_ApprTeam.m_iMemberCount && i < 4; i++)
    {
        R = m_ApprTeam.m_Team[i];
        if (R == None || R.m_bIsPlayer || !R.IsAlive())
            continue;
        V = R.Velocity;
        V.Z = 0.0;
        f = VSize(V);
        if (f > m_fApprSpeedMax)
            m_fApprSpeedMax = f;
        if (f > 30.0)
        {
            m_iApprMove[i]++;
            m_fApprMovedAt = fNow;
            if (!R.bIsWalking)
                m_iApprRun[i]++;
        }
    }
    // A breach order's approach is its own steps: done once the runner is past them (S_MOVE 1, S_APPROACH 2).
    B = m_Breach[TeamSlot(m_ApprTeam)];
    if (B != None && B.Active() && B.m_iStep > 2)
        ApproachEnd("in_position");
    else if (m_fApprMovedAt > 0.0 && fNow - m_fApprMovedAt > 1.5)
        ApproachEnd("stopped");
    else if (m_fApprMovedAt <= 0.0 && fNow - m_fApprAt > 6.0)
        ApproachEnd("no_move");
    else if (fNow - m_fApprAt > 15.0)
        ApproachEnd("cap");
}

function ApproachEnd(string sWhy)
{
    local int i, iLead;
    local string sLead;
    local float fShare;

    if (m_ApprTeam == None)
        return;
    iLead = -1;
    for (i = 0; i < 4; i++)
        if (m_iApprMove[i] > 0 && (iLead < 0 || m_iApprMove[i] > m_iApprMove[iLead]))
            iLead = i;
    sLead = "none";
    if (iLead >= 0)
    {
        if (m_ApprTeam.m_Team[iLead] != None)
            sLead = string(m_ApprTeam.m_Team[iLead].Name);
        fShare = float(m_iApprRun[iLead]) / float(m_iApprMove[iLead]);
    }
    else
        iLead = 0;
    log("[Cmd] approach team=" $ m_ApprTeam.m_iRainbowTeamName @ "order=" $ class'SmartTargetBreach'.static.Underscore(m_sApprOrder)
        @ "fast=" $ m_bApprFast @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(m_Player.Level.TimeSeconds - m_fApprAt)
        @ "lead=" $ sLead @ "lead_moving=" $ m_iApprMove[iLead] @ "lead_run=" $ m_iApprRun[iLead]
        @ "lead_run_share=" $ class'SmartTargetDoorKit'.static.Secs(fShare) @ "speed_max=" $ int(m_fApprSpeedMax) @ "why=" $ sWhy);
    m_ApprTeam = None;
    m_bApprFast = false;
}

// Our Close (bug 5): the front AI member walks to a spot beyond the leaf's reach on the latch side, holds, and
// shuts the door from there (the door's own close, its stock action); the rest of the team holds.
function bool StartCloseJob(R6IORotatingDoor D)
{
    local int i;
    local R6Rainbow R;
    local R6RainbowAI AI;
    local vector n, F;

    m_Closer = None;
    for (i = 0; i < m_Player.m_TeamManager.m_iMemberCount && m_Closer == None; i++)
    {
        R = m_Player.m_TeamManager.m_Team[i];
        if (R != None && !R.m_bIsPlayer && R.IsAlive() && R6RainbowAI(R.Controller) != None)
            m_Closer = R;
    }
    if (m_Closer == None)
        return false;
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, m_Player.m_pawn.Location);
    m_vCloseSpot = class'SmartTargetDoorKit'.static.SpotAt(D, n, 200.0, -60.0);
    if (FloorBelow(m_vCloseSpot + vect(0,0,40), F))
        m_vCloseSpot = F + vect(0,0,80);
    m_Closer.FindSpot(m_vCloseSpot, vect(38,38,80));
    HoldTeam(m_Player.m_TeamManager);
    AI = R6RainbowAI(m_Closer.Controller);
    AI.NextState = 'None';
    AI.GotoState('HoldPosition');
    AI.FindPathToTargetLocation(m_vCloseSpot);
    m_CloseJobDoor = D;
    m_CloseTeam = m_Player.m_TeamManager;
    m_fCloseAt = m_Player.Level.TimeSeconds;
    m_iCloseStep = 1;
    log("[Cmd] close door=" $ D.Name @ "who=" $ m_Closer.Name @ "safe_spot=1");
    return true;
}

function CloseJobTick()
{
    local vector V;

    if (m_CloseJobDoor == None || m_Player == None)
        return;
    // A team switch (ours, the stock key, any) takes the order away from the job's team.
    if (m_Player.m_TeamManager != m_CloseTeam)
    {
        CloseJobCancel("team_switch");
        return;
    }
    if (m_Closer == None || !m_Closer.IsAlive() || m_CloseJobDoor.bDeleteMe)
    {
        m_CloseJobDoor = None;
        m_Closer = None;
        return;
    }
    if (m_iCloseStep == 1)
    {
        V = m_Closer.Location - m_vCloseSpot;
        V.Z = 0.0;
        if (VSize(V) < 60.0 || m_Player.Level.TimeSeconds - m_fCloseAt > 6.0)
        {
            m_Closer.PlayDoorAnim(m_CloseJobDoor);
            m_Closer.ServerPerformDoorAction(m_CloseJobDoor, int(m_CloseJobDoor.eDoorCircumstantialAction.CA_Close));
            m_iCloseStep = 2;
            log("[Cmd] close shut door=" $ m_CloseJobDoor.Name @ "from_dist=" $ int(VSize(V)) @ "secs=" $ int(m_Player.Level.TimeSeconds - m_fCloseAt));
        }
        return;
    }
    if (OpeningDeg(m_CloseJobDoor) <= 2 || m_Player.Level.TimeSeconds - m_fCloseAt > 12.0)
    {
        log("[Cmd] close done door=" $ m_CloseJobDoor.Name @ "deg=" $ OpeningDeg(m_CloseJobDoor) @ "secs=" $ int(m_Player.Level.TimeSeconds - m_fCloseAt));
        m_CloseJobDoor = None;
        m_Closer = None;
    }
}

// The pad's key to the CE pack's Wire Defusal panel: the panel names only the keyboard keys, and
// the pad's defusal table (rs3-pad mapper/defuse.rs) is drawn here while the installer's mask has 8192 and the pad
// is in use. One line under the panel (it fills 45..435 of a 480-high virtual screen), in the ladder font for the height.
static function string DefuseLegend()
{
    return "Pad: D-pad up 1 / right 2 / down 3 / left 4 / Y 5 cut a wire, B withdraw";
}

function bool DefusePanelUp()
{
    local int i;

    if (m_bTestLegend)
        return true;
    if (ViewportOwner == None)
        return false;
    for (i = 0; i < ViewportOwner.LocalInteractions.Length; i++)
        if (SmartTargetInstaller(ViewportOwner.LocalInteractions[i]) != None)
            return (SmartTargetInstaller(ViewportOwner.LocalInteractions[i]).m_iRoseOpen & 8192) != 0;
    return false;
}

function DrawDefuseLegend(Canvas C)
{
    local bool bShow;
    local float k, W, H, fClipX, fOrgX;

    // The pad lets go of its hint key in defusal mode (NumPad3 is wire 3), so "the pad is in use" is the hint held
    // within 2 s of the panel coming up, latched while it is up.
    if (m_bPadHint && m_Player != None)
        m_fPadHintAt = m_Player.Level.TimeSeconds;
    bShow = DefusePanelUp();
    if (bShow && !m_bDefuseWasUp)
        m_bDefusePad = m_bPadHint || (m_Player != None && m_fPadHintAt > 0.0 && m_Player.Level.TimeSeconds - m_fPadHintAt < 2.0);
    m_bDefuseWasUp = bShow;
    bShow = bShow && (m_bPadHint || m_bDefusePad || m_bTestLegend);
    if (bShow != m_bLegendShown)
    {
        m_bLegendShown = bShow;
        log("[Cmd] defuse legend" @ bShow);
    }
    if (!bShow)
        return;
    // The text scales with the screen's height (SmartTargetText's ladder: 14pt at 480 lines, 36pt at 1080), a
    // step down at a time while the legend does not fit on one line of the screen.
    C.UseVirtualSize(false);
    C.Style = 1;
    k = C.SizeY / 480.0;
    FitFont(C, DefuseLegend(), C.SizeX * 0.96, 24.0 * k);
    // The canvas keeps the clip of the virtual 800 columns the HUD drew in: the line wraps there unless it is reset.
    fClipX = C.ClipX;
    fOrgX = C.OrgX;
    C.ClipX = C.SizeX;
    C.OrgX = 0.0;
    C.TextSize(DefuseLegend(), W, H);
    C.SetDrawColor(0, 0, 0, 255);
    C.SetPos((C.SizeX - W) / 2.0 + 1.0, 446.0 * k + 1.0);
    C.DrawText(DefuseLegend());
    C.SetDrawColor(255, 230, 150, 255);
    C.SetPos((C.SizeX - W) / 2.0, 446.0 * k);
    C.DrawText(DefuseLegend());
    C.ClipX = fClipX;
    C.OrgX = fOrgX;
}

// The mission is over or changing: no Fast token outlives it.
event NotifyLevelChange()
{
    if (m_Fast != None)
        m_Fast.EndAll("mission_end");
    Super.NotifyLevelChange();
}

// The status line drawn now ("" for none).
function string StatusText()
{
    local int i;

    if (m_Player == None || m_Player.m_TeamManager == None)
        return "";
    i = TeamSlot(m_Player.m_TeamManager);
    if (m_Breach[i] == None || !m_Breach[i].Active())
        return "";
    return m_sStatusOf[i];
}

function DrawStatus(Canvas C)
{
    local float fS;
    local Color Col;

    fS = C.SizeX / 800.0;
    Col = m_Player.m_TeamManager.GetTeamColor();
    C.UseVirtualSize(false);
    C.Style = 5;
    C.SetDrawColor(Col.R, Col.G, Col.B, 255);
    FitFont(C, StatusText(), 300.0 * fS, 24.0 * fS);
    DrawTextCenteredInBox(C, StatusText(), C.SizeX / 2.0 - 150.0 * fS, C.SizeY - 146.0 * fS, 300.0 * fS, 24.0 * fS);
}

// SPIKE (2026-12-03): the wheel's closed-door Open, Grenade & Clear (SmartTargetCQB).
function SmartTargetCQB Cqb()
{
    if (m_Cqb == None)
        m_Cqb = new(None) class'SmartTargetCQB';
    return m_Cqb;
}

function CqbStart(R6IORotatingDoor D, R6CircumstantialActionQuery Q, int iSub)
{
    Cqb().Start(self, D, Q, iSub);
}

// The wheel's Stack Up: the stack half of the door tap. It never sends another order: the game's default one for a shut
// door opens it.
function CmdStack(R6CircumstantialActionQuery Q, R6IORotatingDoor D)
{
    local vector vPoint;

    if (!StackPointFor(D, vPoint))
    {
        m_StackedDoor = None;   // what the callers look at
        log("[Cmd] refused: no stack point at" @ D);
        ShowHud("No stack point");
        return;
    }
    BreachCancel(m_Player.m_TeamManager, "order");
    CloseJobCancel("stack");
    CancelCheck("stack");
    m_StackedDoor = D;
    m_vStackPoint = vPoint;
    log("[SmartTarget] smart command: stack up at" @ D @ "point" @ vPoint);
    SendMoveTo(Q, vPoint);
}

// The wheel's ROE: the game's own exec, as the team rose's ROE entry.
function CmdRoe()
{
    local string sRoe;

    sRoe = class'SmartTargetAdv'.static.RoeText(m_Player);
    m_Player.RulesOfEngagement();
    log("[SmartTarget] ROE pick:" @ sRoe @ "->" @ class'SmartTargetAdv'.static.RoeText(m_Player));
}

// The ROE key's press: refused while a rose or menu is up or with no team, else CmdRoe and the
// caption "<Team>: ROE <mode>".
function RoeKey()
{
    if (m_Player == None || m_Player.m_pawn == None || m_Player.m_TeamManager == None)
        return;
    if (bVisible || m_Player.m_bAMenuIsDisplayed)
    {
        log("[SmartTarget] ROE key refused: a rose or menu is open");
        return;
    }
    CmdRoe();
    Caption(TeamCaption("ROE" @ class'SmartTargetAdv'.static.RoeText(m_Player)));
}

// A team order's or check's caption on the HUD line ("Red: Open & Clear"), when captions are on
// (bCaptions, default True). Logged for the tests and the session log.
function Caption(string S)
{
    if (!bCaptions || S == "")
        return;
    ShowHud(S);
    log("[SmartTarget] hud:" @ m_sHud);
}

function string TeamCaption(string S)
{
    return TeamCaptionFor(m_Player.m_TeamManager, S);
}

// A caption in team T's word (an order that finishes after a team switch is still that team's).
function string TeamCaptionFor(R6RainbowTeam T, string S)
{
    if (T == None)
        return S;
    return class'SmartTargetDecide'.static.TeamLabel(T.m_iRainbowTeamName) $ ":" @ S;
}

// The doorway caption (option 1 of 2): a breach order's flood has nobody through and the player
// stands in the stock Clear's way. The order goes on; the caption line says so, in the team's word.
function DoorwayBlocked(R6RainbowTeam T, R6IORotatingDoor D, int iDepth, int iLat, float fFloodSecs)
{
    Caption(TeamCaptionFor(T, DoorwayText()));
    log("[Cmd] doorway blocked team=" $ T.m_iRainbowTeamName @ "door=" $ D.Name @ "player=" $ iDepth $ "," $ iLat
        @ "flood_secs=" $ class'SmartTargetDoorKit'.static.Secs(fFloodSecs) @ "caption=" $ class'SmartTargetBreach'.static.Underscore(m_sHud)
        @ "shown=" $ (m_sHud != "" && m_Player.Level.TimeSeconds < m_fHudUntil));
}

static function string DoorwayText()
{
    return "Step out of the doorway";
}

// The doorway caption in its widest team word against the caption box (DrawHud: 300 x 32 of 800 wide), in the
// font DrawHud draws it in, for the cascade's fit check (game_smart_cascade_480, game_smart_text_scale); then
// every CA text site's worst string (TextFitLog).
function CaptionFit(Canvas C)
{
    local int i, iStep, iPt;
    local float W, H, fWide, fHigh, fBox, fBoxH;
    local string s, sWide;

    fBox = 300.0 * C.SizeX / 800.0;
    fBoxH = 32.0 * C.SizeX / 800.0;
    for (i = 0; i < 4; i++)
    {
        s = class'SmartTargetDecide'.static.TeamLabel(i) $ ":" @ DoorwayText();
        iStep = FitFont(C, s, fBox, fBoxH);
        TextBoxSize(C, s, fBox, fBoxH, W, H);
        if (W > fWide)
        {
            fWide = W;
            fHigh = H;
            sWide = s;
            iPt = class'SmartTargetText'.static.Pt(iStep);
        }
    }
    log("[Cmd] caption fit size=" $ C.SizeX $ "x" $ C.SizeY @ "text=" $ class'SmartTargetBreach'.static.Underscore(sWide)
        @ "pt=" $ iPt @ "w=" $ int(fWide) @ "box=" $ int(fBox) @ "h=" $ int(fHigh) @ "boxh=" $ int(fBoxH)
        @ "ok=" $ (fWide <= fBox && fHigh <= fBoxH));
    TextFitLog(C);
}

//-----------------------------------------------------------------------------
// HUD text size (SmartTargetText): every CA text site draws in the ladder's font for the screen's height,
// a step smaller at a time while its string does not fit its box.
//-----------------------------------------------------------------------------

// Ladder step i's font (the stock m_Font when the game has no such font).
function Font TextFont(int i)
{
    local int j;

    if (!m_bTextFontsTried)
    {
        m_bTextFontsTried = true;
        for (j = 0; j < class'SmartTargetText'.static.Steps(); j++)
            m_TextFont[j] = Font(DynamicLoadObject(class'SmartTargetText'.static.FontName(j), class'Font', true));
    }
    if (m_TextFont[i] == None)
        return m_Font;
    return m_TextFont[i];
}

// The size S takes in C.Font drawn by DrawTextCenteredInBox in a W x H box (wrapped at W, as it wraps).
function TextBoxSize(Canvas C, string S, float W, float H, out float fW, out float fH)
{
    local bool bCenter;
    local float fOX, fOY, fCX, fCY;

    bCenter = C.bCenter;
    fOX = C.OrgX;
    fOY = C.OrgY;
    fCX = C.ClipX;
    fCY = C.ClipY;
    C.bCenter = true;
    C.OrgX = 0;
    C.OrgY = 0;
    C.ClipX = W;
    C.ClipY = H;
    C.SetPos(0, 0);
    C.StrLen(S, fW, fH);
    C.bCenter = bCenter;
    C.OrgX = fOX;
    C.OrgY = fOY;
    C.ClipX = fCX;
    C.ClipY = fCY;
}

// Sets C.Font for S in a W x H box: the ladder's pick for the height, one step down at a time while S does
// not fit (the smallest step when none does). Returns the step set.
function int FitFont(Canvas C, string S, float W, float H)
{
    local int i;
    local float fW, fH;

    for (i = class'SmartTargetText'.static.Pick(C.SizeY); i > 0; i--)
    {
        C.Font = TextFont(i);
        TextBoxSize(C, S, W, H, fW, fH);
        if (fW <= W && fH <= H)
            return i;
    }
    C.Font = TextFont(0);
    return 0;
}

// Keeps S in sWide when it is wider than fWide in the ladder's font for this height.
function Wider(Canvas C, string S, out string sWide, out float fWide)
{
    local float W, H;

    C.Font = TextFont(class'SmartTargetText'.static.Pick(C.SizeY));
    C.TextSize(S, W, H);
    if (W > fWide)
    {
        fWide = W;
        sWide = S;
    }
}

// One site's fit: its worst string S in its W x H box, in the font FitFont gives it.
function LogTextFit(Canvas C, string sSite, string S, float W, float H)
{
    local int iStep;
    local float fW, fH;

    iStep = FitFont(C, S, W, H);
    TextBoxSize(C, S, W, H, fW, fH);
    log("[Cmd] text fit site=" $ sSite $ " size=" $ C.SizeX $ "x" $ C.SizeY @ "text=" $ class'SmartTargetBreach'.static.Underscore(S)
        @ "ladder=" $ class'SmartTargetText'.static.Pt(class'SmartTargetText'.static.Pick(C.SizeY))
        @ "pt=" $ class'SmartTargetText'.static.Pt(iStep) @ "w=" $ int(fW) @ "box=" $ int(W) @ "h=" $ int(fH) @ "boxh=" $ int(H)
        @ "ok=" $ (fW <= W && fH <= H));
}

// Every CA text site's worst string against its box at this canvas size (logged with the cascade's fit).
function TextFitLog(Canvas C)
{
    local int i;
    local float k, fS, X, Y, W, H, fW, fH, fWide;
    local string sWide, sStatus[4];

    fS = C.SizeX / 800.0;
    for (i = 0; i < 4; i++)
    {
        Wider(C, class'SmartTargetDecide'.static.TeamLabel(i) $ ":" @ DoorwayText(), sWide, fWide);
        Wider(C, class'SmartTargetDecide'.static.TeamLabel(i) $ ":" @ "hostage in sight, frag held", sWide, fWide);
    }
    LogTextFit(C, "caption", sWide, 300.0 * fS, 32.0 * fS);
    sStatus[0] = "SettingBreach";
    sStatus[1] = "ShootingLock";
    sStatus[2] = "ClearingRoom";
    sStatus[3] = "LockPicking";
    sWide = "";
    fWide = 0.0;
    for (i = 0; i < 12; i++)
        Wider(C, class'SmartTargetDecide'.static.TeamLabel(i / 4) $ ":" @ Localize("Status", sStatus[i % 4], "SmartTarget"), sWide, fWide);
    LogTextFit(C, "status", sWide, 300.0 * fS, 24.0 * fS);
    LogTextFit(C, "fast_arm", "FAST", 120.0 * fS, 28.0 * fS);
    k = class'SmartTargetLayout'.static.Scale(C);
    LogTextFit(C, "fast_rose", "FAST", 60.0 * k, 20.0 * k);
    // A tag's box is its text's size plus a margin (TagRect): it fits by construction.
    C.Font = TextFont(class'SmartTargetText'.static.Pick(C.SizeY));
    C.StrLen("16", fW, fH);
    LogTextFit(C, "tag", "16", FMax(fW + 8.0 * k, 16.0 * k), FMax(fH + 4.0 * k, 14.0 * k));
    class'SmartTargetLayout'.static.LabelBox(C, 0, X, Y, W, H);
    LogTextFit(C, "defuse_legend", DefuseLegend(), C.SizeX * 0.96, 24.0 * C.SizeY / 480.0);
    LogTextFit(C, "rose_label", Localize("RDVOrder", "Order_OpenGrenadeClear", "R6Menu"), W, class'SmartTargetLayout'.static.LabelRoom(C));
}

// An order's caption (audit R1): the pad's pulse and the hand signal come from the order itself, whatever the
// caption setting; only the line shown carries the team's word. sRing replaces the order text for the pulse
// (a refusal rings as one).
function CaptionOrder(string sOrder, optional string sRing)
{
    if (sRing == "")
        sRing = sOrder;
    RingPad(sRing);
    if (!bCaptions || sOrder == "")
        return;
    SetHud(TeamCaption(sOrder));
    log("[SmartTarget] hud:" @ m_sHud);
}

// The labels, once per open, for the game log (docs/devenv.md).
function LogTeamRoseLabels(R6CircumstantialActionQuery Q)
{
    local int i, Id;
    local string S, L;

    for (i = 0; i < 4; i++)
    {
        Id = Q.iTeamActionIDList[i];
        if (class'SmartTargetAdv'.static.IsOurId(Id))
            S = class'SmartTargetAdv'.static.Label(Id, m_Player);
        else if (Q.aQueryTarget != None)
            S = Q.aQueryTarget.R6GetCircumstantialActionString(Id);
        else
            S = "";
        if (i > 0)
            L = L @ "|";
        L = L @ S;
    }
    log("[SmartTarget] team rose labels:" @ L);
}

function DisplayMenu(bool bDisplay, optional bool bOpen)
{
    // No second menu over the command list (the stock Action-hold tick calls this whatever is up).
    if (bDisplay && CmdListUp())
    {
        log("[Cmd] list: team rose refused (the list is up)");
        return;
    }
    Super.DisplayMenu(bDisplay, bOpen);
    if (!bDisplay)
        m_bTeamRoseOpen = false;
    else
    {
        m_iContactStamp = class'SmartTargetContact'.static.Stamp(m_Player);
        m_bOnlyHit = class'SmartTargetContact'.static.InGrace(m_Player, m_fContactClosedAt);
        m_fNextContactScan = 0.0;
    }
}

// Under fire: the team rose (opened by its key or a held Action) closes with no order.
function CheckContact()
{
    local string R;
    local bool bScan;

    if (m_Player == None || !bVisible)
        return;
    bScan = (m_Player.Level.TimeSeconds >= m_fNextContactScan);
    if (bScan)
        m_fNextContactScan = m_Player.Level.TimeSeconds + 0.1;
    R = class'SmartTargetContact'.static.Reason(m_Player, m_iContactStamp, bScan, m_bOnlyHit);
    if (R != "")
    {
        log("[SmartTarget] team rose closed by contact:" @ R);
        m_fContactClosedAt = m_Player.Level.TimeSeconds;
        DisplayMenu(false);
    }
}

// A door: the 8-way command wheel (modern commands, phase 1). Anything else: the game's team rose,
// whose key-up (the alias sAlias) then fires.
function WheelOrRose(string sAlias)
{
    m_sRoseAlias = sAlias;
    if (!OpenCmdWheel())
        OpenTeamRose();
}

// The command name (Twi's names) the player has bound to this key, "" when none.
function string KeyCommand(EInputKey eKey)
{
    local int i;
    local string S;

    for (i = 0; i < class'SmartTargetCmds'.static.NameCount(); i++)
    {
        S = class'SmartTargetCmds'.static.NameAt(i);
        if (m_Player.GetKey(S) == eKey)
            return S;
    }
    return "";
}

// The launcher's TEST RUN runs a test aid by name, with no key binding (the host calls this through
// ProcessEvent). Only a name of the commands' table runs, as a key bound to it would run it; any other
// name is refused, so the launcher can report it.
function bool RunAid(string N)
{
    local int i;

    for (i = 0; i < class'SmartTargetCmds'.static.NameCount(); i++)
    {
        if (class'SmartTargetCmds'.static.NameAt(i) ~= N)
        {
            class'SmartTargetCmds'.static.Run(self, N);
            return true;
        }
    }
    return false;
}

function bool KeyEvent(EInputKey eKey, EInputAction eAction, FLOAT fDelta)
{
    local string sCmd;

    if (m_Player != None && eAction == IST_Press)
        BreachKeyWatch(eKey);

    // The command list is up: every press but the team key's and the pad hint's (which the pad presses
    // again at its menu-mode switch) is the list's (its numbers,
    // Escape, Backspace, the mouse). Releases still reach the keys below, so none stays down.
    if (m_Player != None && eAction != IST_Release && CmdListUp() && eKey != m_Player.GetKey("SmartTeamRose")
        && eKey != m_Player.GetKey("SmartPadHint")
        && !(m_Player.Level.NetMode == NM_Standalone && eKey == m_Player.GetKey("SmartGoRose")))
        return false;

    if (m_Player != None && (eAction == IST_Press || eAction == IST_Release))
    {
        if (eKey == m_Player.GetKey("SmartAim"))
        {
            if (eAction == IST_Press)
                TakeAimSnapshot();
            return true;
        }
        // The squad commands by Twi's names (Action_EX, Hold_EX, ...): the key the profile binds to one.
        sCmd = KeyCommand(eKey);
        if (sCmd != "")
        {
            if (eAction == IST_Press && !bVisible && !m_Player.m_bAMenuIsDisplayed)
                class'SmartTargetCmds'.static.Run(self, sCmd);
            return true;
        }
    }
    if (m_Player != None && eKey == m_Player.GetKey("SmartCommand"))
    {
        if (eAction == IST_Press && !m_bCmdKeyDown)
        {
            m_bCmdKeyDown = true;
            SmartCommand();
        }
        else if (eAction == IST_Press)
            log("[SmartTarget] smart command key ignored: the last press was never released");
        else if (eAction == IST_Release)
            m_bCmdKeyDown = false;
        return true;
    }
    // The ROE key (alias SmartRoe; the pad's D-pad up tap away from a door): the
    // game's own cycle, as the rose's ROE pick, with a caption. Not while a rose or menu is up.
    if (m_Player != None && eKey == m_Player.GetKey("SmartRoe"))
    {
        if (eAction == IST_Press)
            RoeKey();
        return true;
    }
    if (m_Player != None && eKey == m_Player.GetKey("SmartPadHint"))
    {
        if (eAction == IST_Press)
            m_bPadHint = true;
        else if (eAction == IST_Release)
            m_bPadHint = false;
        return true;
    }
    if (m_Player != None && eKey == m_Player.GetKey("SmartTeamRose"))
    {
        if (eAction == IST_Press && !m_bTeamKeyDown)
        {
            m_bTeamKeyDown = true;
            // The LB cascade, a toggle: the key again closes it; with the TEAM page up it switches pages.
            if (CmdListUp() && CmdList().m_bTeamPage)
            {
                CmdList().CloseList("switch");
                OpenCmdList();
            }
            else if (CmdListUp())
                CmdList().CloseList("key");
            else
                OpenCmdList();
        }
        else if (eAction == IST_Release)
            m_bTeamKeyDown = false;
        return true;
    }
    // The go-rose key (SmartGoRose: =, the pad's RB hold and left-pad touch): in single player the TEAM page,
    // a toggle; with the cascade up it switches pages. In multiplayer the go rose's own.
    if (m_Player != None && m_Player.Level.NetMode == NM_Standalone && eKey == m_Player.GetKey("SmartGoRose"))
    {
        if (eAction == IST_Press && !m_bGoKeyDown)
        {
            m_bGoKeyDown = true;
            if (CmdListUp() && CmdList().m_bTeamPage)
                CmdList().CloseList("key");
            else if (CmdListUp())
            {
                CmdList().CloseList("switch");
                OpenTeamPage();
            }
            else
                OpenTeamPage();
        }
        else if (eAction == IST_Release)
            m_bGoKeyDown = false;
        return true;
    }
    // The 8-way wheel's own alias (SmartCmdWheel): the team key's behaviour before the command list,
    // kept for comparison until the radial lands.
    if (m_Player != None && eKey == m_Player.GetKey("SmartCmdWheel"))
    {
        if (eAction == IST_Press && !m_bWheelKeyDown)
        {
            m_bWheelKeyDown = true;
            WheelOrRose("SmartCmdWheel");
        }
        else if (eAction == IST_Release)
        {
            m_bWheelKeyDown = false;
            ReleaseCmdWheel();
        }
        return true;
    }
    return Super.KeyEvent(eKey, eAction, fDelta);
}

state MenuDisplayed
{
    function bool KeyEvent(EInputKey eKey, EInputAction eAction, FLOAT fDelta)
    {
        // IK_F24: the engine closes a menu with it when the window loses the focus or the pad is gone, whatever key
        // is bound to the cancel (rs3-pad keys.rs, MENU_CANCEL).
        if (m_Player != None && (eKey == IK_F24 || eKey == m_Player.GetKey("SmartRoseCancel")))
        {
            if (eAction == IST_Press)
            {
                // A rose that the held Action key opened: its release would give the default order.
                if (m_bActionKeyDown)
                    m_bIgnoreNextActionKeyRelease = true;
                DisplayMenu(false);
            }
            return true;
        }
        if (m_bTeamRoseOpen && m_Player != None && m_sRoseAlias != "" && eKey == m_Player.GetKey(m_sRoseAlias))
        {
            if (eAction == IST_Press)
            {
                if (m_sRoseAlias == "SmartCmdWheel")
                    m_bWheelKeyDown = true;
                else
                    m_bTeamKeyDown = true;
                return true;
            }
            if (eAction == IST_Release)
            {
                m_bTeamKeyDown = false;
                m_bWheelKeyDown = false;
                if (m_iCurrentMnuChoice != -1 && MenuItemEnabled(m_iCurrentMnuChoice))
                {
                    if (CurrentItemHasSubMenu())
                    {
                        m_Player.PlaySound(m_RoseSelectSnd, SLOT_Menu);
                        GotoSubMenu();
                        m_iCurrentMnuChoice = -1;
                        return true;
                    }
                    m_Player.PlaySound(m_RoseSelectSnd, SLOT_Menu);
                    ItemClicked(m_iCurrentMnuChoice);
                }
                DisplayMenu(false);
                return true;
            }
        }
        return Super.KeyEvent(eKey, eAction, fDelta);
    }
}

defaultproperties
{
    m_iTestKillSlot=-1
    bCaptions=True
    bVoiceSpy=False
    bMenuSpy=False
    bFitCheck=False
    TrapClasses(0)="TerrorismDoorTrap"
    TrapClasses(1)="DoorTripwire"
    TrapClasses(2)="DynamicDoorTrap"
    TrapClasses(3)="DynamicTripwire"
    ComplyHudClass="DynamicHUD"
    ComplySettingsClass="R6DynamicOps.DynamicSettings"
    StallSecs=30.0
    m_bNewPickRestarts=true
    m_fHoldToOpen=0.4
    m_fDoorAheadRange=300.0
    m_fTagMargin=18.0
    m_fBodyRadius=34.0
    m_fSnapMax=0.7
    m_fWeaponZoneX=0.11
    m_fWeaponZoneY=0.45
    m_fDoorFloorTol=120.0
    m_fResolveInterval=0.05
    m_fFloorNormalZ=0.7
    m_fDropDistance=500.0
    m_fNavSnapRadius=350.0
    m_fNavOkRadius=350.0
    m_fNavMaxSnap=1200.0
    m_fMaxAbove=250.0
    m_fMaxBelow=500.0
    m_fFirstStep=60.0
    m_fSecondStep=130.0
    m_fThirdStep=300.0
    m_iLogBudget=25
}
