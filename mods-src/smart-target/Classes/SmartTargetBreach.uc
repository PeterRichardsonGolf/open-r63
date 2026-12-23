//=============================================================================
// SmartTargetBreach: the team door orders of breach slice A, one public entry point,
// SmartTargetCA.BreachOrder(team, door, method, zulu), used by the console names and the command list.
//
// Static part: the method table (keys for the logs, labels in the game's commo style), the gear each
// method needs (Gate) and the team's gear bits. Instance part: one running order for one team, a step
// machine over stock pieces (see the plan's gap audit), ticked by SmartTargetCA every frame.
//=============================================================================
class SmartTargetBreach extends Object;

const M_BREACH_CLEAR = 0;
const M_BREACH_FLASH = 1;
const M_BREACH_GAS = 2;
const M_BREACH = 3;
const M_SHOTGUN_CLEAR = 4;
const M_SHOTGUN_FLASH = 5;
const M_PEEK_CLEAR = 6;
const M_EASE_OPEN = 7;
const M_PEEK = 8;
const M_ON_MY_GRENADE = 9;
const M_PEEK_CLEAR_OPEN = 10;   // Peek & Clear at an open door: a look round the frame, then Clear
const M_EASE_CLEAR = 11;        // the second door tap: Ease Open's steps, then Clear
// The checks (SmartTargetCA.StackAt) run on the same steps. They are not orders of the table (MethodCount): no gate
// bit, no list line.
const M_STACK_CHECK = 12;       // the trap scan, then the heartbeat sensor's count or Peek's crack, look and close
const M_TRAP_CHECK = 13;        // the trap scan only: the door stays shut

// The gear bits, as SmartTargetCmdEntries' GEAR_* values.
const G_FRAG = 1;
const G_GAS = 2;
const G_FLASH = 4;
const G_SMOKE = 8;
const G_CHARGE = 16;
const G_SHOTGUN = 32;
const G_PLAYER_GRENADE = 256;   // the player carries a grenade (On My Grenade)

// Steps of a running order.
const S_IDLE = 0;
const S_MOVE = 1;       // the team moves to the hold point (stock team move)
const S_APPROACH = 2;   // the workers walk to their spots beside the frame
const S_PICK = 3;       // a locked door is picked first (crack methods)
const S_PLACE = 4;      // the stock charge placement
const S_ZULU = 5;       // waiting for the Zulu go code
const S_ACT = 6;        // the loud or quiet step of the method
const S_PEEK = 7;       // the look through the crack
const S_THROW = 8;      // the grenade after the breach: thrown, then its fuse
const S_FLOOD = 9;      // the door opened fully and the stock Clear given; the entry watched
const S_GRENADE = 10;   // On My Grenade: waiting for the player's grenade, then its fuse
const S_CLOSE = 11;     // Peek: the door eased shut again
const S_SETTLE = 12;    // Ease Open / Breach: waiting for the door to finish
const S_DOORWAY = 13;   // Ease Open & Clear: the door stays shut until the player is out of the doorway

var SmartTargetCA CA;
var R6RainbowTeam T;
var R6IORotatingDoor D;
var int     m_iMethod;
var bool    m_bZulu;
var int     m_iStep;
var float   m_fStartAt, m_fStepAt, m_fLastTick, m_fSub;
var vector  m_vN;                // the door's normal into the room
var bool    m_bToward;           // the door swings toward the team
var vector  m_vHold, m_vWorkSpot, m_vPullSpot, m_vThrowSpot;
var R6Rainbow m_Worker;          // opener, charge setter or shooter
var int     m_iWorkGroup;
var R6EngineWeapon m_WorkWeapon;
var R6Rainbow m_Puller;          // shotgun on a door swinging toward the shooter: the next man pulls
var R6Rainbow m_Thrower;
var int     m_iThrowGroup;
var bool    m_bWorkerThere, m_bPullerThere, m_bThrowerThere;
var bool    m_bGoCodeSet;        // we set the team's go code to hold the stock charge placement
var bool    m_bZuluLogged;
var int     m_iLockHP0, m_iShots, m_iShotsAfter;
var int     m_iLockAtShot, m_iDoorAtShot;   // the lock's and door's hit points when the last shell went (its result comes after)
var float   m_fNoLineAt;          // since when the shooter has had no line to the lock (0: he has one)
var int     m_iShotSpot;          // which shooter spot (ShotSpot) he works from
var float   m_fSetterSentAt;      // when ClearSetter sent the setter out of his blast (0: not)
var int     m_iSafeUsed;          // bits of the blast-safe spots already given out (PickSafeSpot)
var int     m_iResultN;           // the last shell whose result is logged
var float   m_fStepLogAt;         // the next "still in this step" line (the runner never waits silently)
var float   m_fNextShot, m_fBlockAt;
var bool    m_bTrigger;
var bool    m_bLockBroken;
var R6Grenade m_Grenade;
var float   m_fThrowAt, m_fFuse;
var vector  m_vGrenadeLast;       // where the thrown grenade was last seen
var string  m_sGrenade;
var int     m_iWiden;
var float   m_fCrackDeg;
var float   m_fPawnWaitAt;
var int     m_iContacts, m_iHostages, m_iTraps, m_iMaxContacts;
var float   m_fClearSince, m_fNextScan;
var array<R6Terrorist> m_Seen;
var array<R6Grenade> m_Known;    // On My Grenade: the player's grenades already in the air at arming
var float   m_fFloodAt, m_fFirstInAt;
var float   m_fDoorwayAt;         // the next doorway check of the flood
var int     m_iMaxIn;
var string  m_sFirstIn;
var bool    m_bWarnedMoved;
var bool    m_bBumped;           // a check's crack was set back once after a bump
var bool    m_bCracked;          // a check eased the leaf open and has not set it back yet
var int     m_iCrackFrom;        // the leaf's angle before that
var float   m_fAskedAt;          // Ease Open & Clear: when the team first asked the player out of the doorway (0: not)
var float   m_fAskNext;
var float   m_fDoorwaySecs;      // how long an order waits for him to step out (also Defuse Trap's)
var bool    m_bTapSaid;          // Ease Open & Clear: a tap on its door was answered once
var int     m_iDegBefore;
var string  m_sOutcome;
var int     m_iRetry;            // the worker was sent again once after stopping short
var bool    m_bZuluSet;          // we set the team's stock Zulu wait (SetZulu)
var bool    m_bZuluGiven;        // a Zulu go code came after the order (CA.BreachZulu), whenever it came
var bool    m_bChargeOnDoor;     // the setter's charge is already on this door (a re-issued order reuses it)
var bool    m_bDetonated;
var bool    m_bBlastHold;        // the detonation waits for friendlies to leave the blast
var float   m_fBlastAt;
var array<Pawn> m_BlastWho;      // InBlast's pawns
var array<Pawn> m_BlastSent;     // team members sent out of the blast this order
var bool    m_bDoorWasOpen;      // the door was open before the method's step: nothing pushes it back
var int     m_iZoneAim;          // the door zone the shooter aims at (the latch, SmartTargetDoorZone Z_LATCH)
var R6Rainbow m_GunBackFor;      // the member whose gun this order already put away (once per member)

static function int MethodCount()
{
    return 12;
}

static function string MethodKey(int m)
{
    switch (m)
    {
        case 0: return "BreachClear";
        case 1: return "BreachFlashClear";
        case 2: return "BreachGasClear";
        case 3: return "Breach";
        case 4: return "ShotgunClear";
        case 5: return "ShotgunFlashClear";
        case 6: return "PeekClear";
        case 7: return "EaseOpen";
        case 8: return "Peek";
        case 9: return "OnMyGrenade";
        case 10: return "PeekClearOpen";
        case 11: return "EaseClear";
        case 12: return "StackCheck";
        case 13: return "TrapCheck";
    }
    return "";
}

static function string MethodLabel(int m)
{
    switch (m)
    {
        case 0: return "Breach Charge & Clear";
        case 1: return "Breach Charge, Flash & Clear";
        case 2: return "Breach Charge, Gas & Clear";
        case 3: return "Breach Charge";
        case 4: return "Shotgun & Clear";
        case 5: return "Shotgun, Flash & Clear";
        case 6: return "Peek & Clear";
        case 7: return "Ease Open";
        case 8: return "Peek";
        case 9: return "On My Grenade";
        case 10: return "Peek & Clear";
        case 11: return "Ease Open & Clear";
        case 12: return "Stack & Check";
        case 13: return "Check for Traps";
    }
    return "";
}

// Spaces to underscores, so a log field stays one word.
static function string Underscore(string s)
{
    local int i;
    local string sOut;

    i = InStr(s, " ");
    while (i >= 0)
    {
        sOut = sOut $ Left(s, i) $ "_";
        s = Mid(s, i + 1);
        i = InStr(s, " ");
    }
    return sOut $ s;
}

// The status line's English text when SmartTarget.int is not found.
static function string StatusFallback(string sKey)
{
    switch (sKey)
    {
        case "SettingBreach": return "SETTING BREACH";
        case "OpeningDoor": return "OPENING DOOR";
        case "ClosingDoor": return "CLOSING DOOR";
        case "Flash": return "FLASH";
        case "Gas": return "GAS";
        case "ClearingRoom": return "CLEARING ROOM";
        case "Peeking": return "PEEKING";
        case "ShootingLock": return "SHOOTING LOCK";
        case "LockPicking": return "LOCK PICKING";
        case "Waiting": return "WAITING";
    }
    return sKey;
}

static function int MethodByKey(string s)
{
    local int m;

    for (m = 0; m < MethodCount(); m++)
        if (MethodKey(m) ~= s)
            return m;
    return -1;
}

static function bool IsCheck(int m)
{
    return m == M_STACK_CHECK || m == M_TRAP_CHECK;
}

static function int CheckByKey(string s)
{
    if (s ~= MethodKey(M_STACK_CHECK))
        return M_STACK_CHECK;
    return M_TRAP_CHECK;
}

static function bool IsBreach(int m)
{
    return m >= M_BREACH_CLEAR && m <= M_BREACH;
}

static function bool IsShotgun(int m)
{
    return m == M_SHOTGUN_CLEAR || m == M_SHOTGUN_FLASH;
}

// The grenade a method throws after its breach: 4 flash, 2 gas, 0 none (gear bits).
static function int ThrowBit(int m)
{
    if (m == M_BREACH_FLASH || m == M_SHOTGUN_FLASH)
        return G_FLASH;
    if (m == M_BREACH_GAS)
        return G_GAS;
    return 0;
}

// Whether the order ends with the team going in (the stock Clear).
static function bool Enters(int m)
{
    return m != M_BREACH && m != M_EASE_OPEN && m != M_PEEK && !IsCheck(m);
}

// "" when method m can be ordered at a door in this state with this gear, else why not.
static function string GateBits(int m, int iGear, bool bDoorOpen, bool bWindow)
{
    if (bWindow)
        return "window";
    // The open-door Peek & Clear needs an open door and no gear.
    if (m == M_PEEK_CLEAR_OPEN)
    {
        if (!bDoorOpen)
            return "door closed";
        return "";
    }
    if (bDoorOpen && m != M_ON_MY_GRENADE)
        return "door open";
    if (IsBreach(m) && (iGear & G_CHARGE) == 0)
        return "no breach charge";
    if (IsShotgun(m) && (iGear & G_SHOTGUN) == 0)
        return "no shotgun";
    if ((ThrowBit(m) & G_FLASH) != 0 && (iGear & G_FLASH) == 0)
        return "no flash";
    if ((ThrowBit(m) & G_GAS) != 0 && (iGear & G_GAS) == 0)
        return "no gas";
    if (m == M_ON_MY_GRENADE && (iGear & G_PLAYER_GRENADE) == 0)
        return "no grenade";
    return "";
}

static function name GrenadeBullet(int iBit)
{
    switch (iBit)
    {
        case G_FRAG: return 'R6FragGrenade';
        case G_GAS: return 'R6TearGasGrenade';
        case G_FLASH: return 'R6FlashBang';
        case G_SMOKE: return 'R6SmokeGrenade';
    }
    return '';
}

static function string GrenadeWord(int iBit)
{
    switch (iBit)
    {
        case G_FRAG: return "Frag";
        case G_GAS: return "Gas";
        case G_FLASH: return "Flash";
        case G_SMOKE: return "Smoke";
    }
    return "none";
}

// The first live AI member of T (skipping Skip) who carries the gear bit, and the weapon group it is in:
// a grenade type or a breaching charge with ammo in group 3 or 4; for a shotgun (weapon type 3, WT_ShotGun, whatever
// its class) with ammo, first one in an item slot (the breaching shotgun, groups 3 and 4), then a primary or
// secondary one (groups 1 and 2).
static function R6Rainbow Carrier(R6RainbowTeam T, int iBit, out int iGroup, optional R6Rainbow Skip, optional R6IORotatingDoor D)
{
    local int i, g, g0, g1;
    local R6Rainbow R;
    local R6EngineWeapon W;

    if (T == None)
        return None;
    g0 = 3;
    g1 = 4;
    // A charge this team already set on door D is the one to use (a re-issued breach detonates it).
    if (iBit == G_CHARGE && D != None)
    {
        R = PlacedCharge(T, D, iGroup, Skip);
        if (R != None)
            return R;
    }
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        R = T.m_Team[i];
        if (R == None || R == Skip || R.m_bIsPlayer || !R.IsAlive() || R6RainbowAI(R.Controller) == None)
            continue;
        for (g = g0; g <= g1; g++)
        {
            W = R.GetWeaponInGroup(g);
            if (W == None || !W.HasAmmo())
                continue;
            if (iBit == G_SHOTGUN && int(W.m_eWeaponType) == 3)
            {
                iGroup = g;
                return R;
            }
            if (iBit == G_CHARGE && W.IsA('R6BreachingChargeGadget'))
            {
                iGroup = g;
                return R;
            }
            if (iBit <= G_SMOKE && int(W.m_eWeaponType) == 6 && W.HasBulletType(GrenadeBullet(iBit)))
            {
                iGroup = g;
                return R;
            }
        }
    }
    // A shotgun as a primary or secondary weapon, once no member carries the breaching shotgun in an item slot.
    if (iBit == G_SHOTGUN)
    {
        for (i = 0; i < T.m_iMemberCount; i++)
        {
            R = T.m_Team[i];
            if (R == None || R == Skip || R.m_bIsPlayer || !R.IsAlive() || R6RainbowAI(R.Controller) == None)
                continue;
            for (g = 1; g <= 2; g++)
            {
                W = R.GetWeaponInGroup(g);
                if (W != None && W.HasAmmo() && int(W.m_eWeaponType) == 3)
                {
                    iGroup = g;
                    return R;
                }
            }
        }
    }
    return None;
}

static function bool HasGrenade(R6Pawn P)
{
    local int g;
    local R6EngineWeapon W;

    if (P == None)
        return false;
    for (g = 3; g <= 4; g++)
    {
        W = P.GetWeaponInGroup(g);
        if (W != None && int(W.m_eWeaponType) == 6 && W.HasAmmo())
            return true;
    }
    return false;
}

// The live AI member whose breaching charge sits on door D, and its group; None when none does.
static function R6Rainbow PlacedCharge(R6RainbowTeam T, R6IORotatingDoor D, out int iGroup, optional R6Rainbow Skip)
{
    local int i, g;
    local R6Rainbow R;
    local R6BreachingChargeGadget W;

    for (i = 0; i < T.m_iMemberCount; i++)
    {
        R = T.m_Team[i];
        if (R == None || R == Skip || R.m_bIsPlayer || !R.IsAlive() || R6RainbowAI(R.Controller) == None)
            continue;
        for (g = 3; g <= 4; g++)
        {
            W = R6BreachingChargeGadget(R.GetWeaponInGroup(g));
            if (W != None && W.m_bChargeInPosition && W.m_IORDoor == D)
            {
                iGroup = g;
                return R;
            }
        }
    }
    return None;
}

static function int TeamGear(R6RainbowTeam T, optional R6IORotatingDoor D)
{
    local int n, g;

    if (Carrier(T, G_FRAG, g) != None) n = n | G_FRAG;
    if (Carrier(T, G_GAS, g) != None) n = n | G_GAS;
    if (Carrier(T, G_FLASH, g) != None) n = n | G_FLASH;
    if (Carrier(T, G_SMOKE, g) != None) n = n | G_SMOKE;
    if (Carrier(T, G_CHARGE, g, None, D) != None) n = n | G_CHARGE;
    if (Carrier(T, G_SHOTGUN, g) != None) n = n | G_SHOTGUN;
    if (T.m_bLeaderIsAPlayer && HasGrenade(T.m_TeamLeader)) n = n | G_PLAYER_GRENADE;
    return n;
}

// "" when the team can be given method m at door D now, else why not (the command list hides it).
static function string Gate(R6RainbowTeam T, R6IORotatingDoor D, int m)
{
    if (T == None || D == None)
        return "no door";
    if (T.m_iMemberCount < 2)
        return "no team";
    return GateBits(m, TeamGear(T, D), !D.m_bIsDoorClosed, D.m_bTreatDoorAsWindow);
}


//-----------------------------------------------------------------------------
// The runner: one order for one team. Every step logs one `[Breach] <step> ...` line.
//-----------------------------------------------------------------------------

function float Now()
{
    return CA.m_Player.Level.TimeSeconds;
}

function bool Active()
{
    return m_iStep != S_IDLE;
}

static function string WhoName(Actor A)
{
    if (A == None)
        return "none";
    return string(A.Name);
}

function L(string sStep, optional string sRest)
{
    if (sRest != "")
        sRest = sRest $ " ";
    log("[Breach]" @ sStep @ "team=" $ T.m_iRainbowTeamName @ "door=" $ WhoName(D) @ "method=" $ MethodKey(m_iMethod)
        @ "carrier=" $ WhoName(m_Worker) @ sRest $ "t=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStartAt));
}

// Where everyone is and what the stock team does, for `still` and `flood` (docs/devenv.md): the team's stock
// action bits and hold, the player's depth and lateral offset from the doorway (into the room is +), and each
// AI member as name:controller state:depth,lateral:action target.
function string TeamState()
{
    local int i;
    local R6Rainbow R;
    local R6RainbowAI AI;
    local string s, sTarget;

    s = "team_action=" $ T.m_iTeamAction @ "hold=" $ int(T.m_bTeamIsHoldingPosition);
    if (CA.m_Player.Pawn != None)
        s = s @ "player=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, CA.m_Player.Pawn.Location))
            $ "," $ int(class'SmartTargetDoorKit'.static.Lateral(D, CA.m_Player.Pawn.Location));
    s = s @ "members=";
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        R = T.m_Team[i];
        if (R == None || R.m_bIsPlayer || !R.IsAlive())
            continue;
        AI = R6RainbowAI(R.Controller);
        sTarget = "none";
        if (AI != None && AI.m_ActionTarget != None)
            sTarget = string(AI.m_ActionTarget.Name);
        if (Right(s, 1) != "=")
            s = s $ ";";
        s = s $ R.Name $ ":";
        if (R.Controller != None)
            s = s $ R.Controller.GetStateName();
        else
            s = s $ "None";
        s = s $ ":" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, R.Location)) $ "," $ int(class'SmartTargetDoorKit'.static.Lateral(D, R.Location))
            $ ":" $ sTarget;
    }
    return s;
}

function GoStep(int i)
{
    m_iStep = i;
    m_fStepAt = Now();
    m_fSub = 0.0;
    m_fStepLogAt = 0.0;
}

function int Deg()
{
    if (D == None)
        return 0;
    return class'SmartTargetDoorKit'.static.OpeningDeg(D);
}

function Status(string sKey, int iStockState)
{
    CA.BreachStatus(T, sKey, iStockState);
}

function vector TeamSide()
{
    // The team stands stacked: its side is the stack's, wherever the player has walked since.
    if (FromStack() && CA.m_StackedDoor == D)
        return CA.m_vStackPoint;
    if (T.m_bLeaderIsAPlayer && CA.m_Player.Pawn != None)
        return CA.m_Player.Pawn.Location;
    return T.m_TeamLeader.Location;
}

// The live AI member nearest the doorway on the team's side, not Skip.
function R6Rainbow FrontMember(optional R6Rainbow Skip)
{
    local int i;
    local R6Rainbow R, Best;
    local float f, fBest;
    local vector M;

    M = class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 64.0, -40.0);
    fBest = 1000000.0;
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        R = T.m_Team[i];
        if (R == None || R == Skip || R.m_bIsPlayer || !R.IsAlive() || R6RainbowAI(R.Controller) == None)
            continue;
        f = VSize(R.Location - M);
        if (f < fBest)
        {
            fBest = f;
            Best = R;
        }
    }
    return Best;
}

function R6Door NearNode()
{
    return class'SmartTargetDoorKit'.static.NodeAt(D, m_vN);
}

// A point a pawn can be sent to: the floor under v plus a pawn's half height, nudged clear (FindSpot).
// A spot inside a wall (no clear line to the doorway) falls back to one in line with the doorway.
function vector Standable(vector v, R6Rainbow R)
{
    local vector F, M;

    M = class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 64.0, -60.0);
    M.Z = v.Z;
    if (!CA.m_Player.FastTrace(v, M))
        v = class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 64.0, -100.0);
    if (CA.FloorBelow(v + vect(0,0,40), F))
        v = F + vect(0,0,80);
    if (R != None)
        R.FindSpot(v, vect(38,38,80));
    return v;
}

function SendTo(R6Rainbow R, out vector v, string sAs)
{
    local R6RainbowAI AI;

    AI = R6RainbowAI(R.Controller);
    if (AI == None)
        return;
    v = Standable(v, R);
    AI.NextState = 'None';
    if (AI.IsInState('TeamMoveTo'))
        AI.ResetTeamMoveTo();
    else
        AI.GotoState('HoldPosition');
    // Pathed to the door's near node (on the graph, our side), then the straight last steps to the spot.
    AI.FindPathToTargetLocation(v, NearNode());
    L("approach", "who=" $ R.Name @ "as=" $ sAs @ "dist=" $ int(VSize(v - R.Location)) @ "lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(D, v))
        @ "depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, v)));
}

function bool Arrived(R6Rainbow R, vector v)
{
    local R6RainbowAI AI;
    local vector V2;
    local float fNear;

    if (R == None || !R.IsAlive())
        return true;
    V2 = R.Location - v;
    V2.Z = 0.0;
    if (VSize(V2) < 56.0)
        return true;
    AI = R6RainbowAI(R.Controller);
    // Stopped short of a spot he cannot quite reach (a pawn or a prop on it): near enough. An order from the stack
    // wants him beside the frame, not in front of the door.
    fNear = 150.0;
    if (FromStack())
    {
        fNear = 100.0;
        if (class'SmartTargetDoorKit'.static.Lateral(D, R.Location) < 100.0)
            return false;
    }
    return AI != None && Now() - m_fStepAt > 2.0 && AI.IsInState('HoldPosition') && VSize(R.Velocity) < 10.0 && VSize(V2) < fNear;
}

function Hold(R6Rainbow R)
{
    local R6RainbowAI AI;

    if (R == None)
        return;
    AI = R6RainbowAI(R.Controller);
    if (AI == None)
        return;
    AI.NextState = 'None';
    AI.GotoState('HoldPosition');
}

function bool IsCrackMethod()
{
    return m_iMethod == M_PEEK_CLEAR || m_iMethod == M_EASE_OPEN || m_iMethod == M_PEEK || m_iMethod == M_ON_MY_GRENADE
        || m_iMethod == M_EASE_CLEAR;
}

// The door tap's orders and the checks: the team is stacked at the door first (SmartTargetCA.StackAt), and nothing is
// done to the door unless the front man stands beside the latch jamb (Arrived; else failed:not_at_door).
function bool FromStack()
{
    return m_iMethod == M_EASE_CLEAR || IsCheck(m_iMethod);
}

// Starts the order; "" when started, else why not.
function string Start(SmartTargetCA C, R6RainbowTeam Team, R6IORotatingDoor Door, int iMethod, bool bOnZulu)
{
    local int g;
    local string sWhy;

    CA = C;
    T = Team;
    D = Door;
    m_iMethod = iMethod;
    m_bZulu = bOnZulu;
    m_fStartAt = Now();
    m_fLastTick = m_fStartAt;
    m_Worker = None;
    m_Puller = None;
    m_Thrower = None;
    m_WorkWeapon = None;
    m_iWorkGroup = 0;
    m_iThrowGroup = 0;
    m_bWorkerThere = false;
    m_bPullerThere = false;
    m_bThrowerThere = false;
    m_bGoCodeSet = false;
    m_bZuluLogged = false;
    m_iShots = 0;
    m_iShotsAfter = 0;
    m_GunBackFor = None;
    m_fNextShot = 0.0;
    m_fBlockAt = 0.0;
    m_bTrigger = false;
    m_bLockBroken = false;
    m_Grenade = None;
    m_sGrenade = GrenadeWord(ThrowBit(iMethod));
    m_iWiden = 0;
    m_fPawnWaitAt = 0.0;
    m_iContacts = 0;
    m_iHostages = 0;
    m_iTraps = 0;
    m_iMaxContacts = 0;
    m_Seen.Remove(0, m_Seen.Length);
    m_Known.Remove(0, m_Known.Length);
    m_fFloodAt = 0.0;
    m_fFirstInAt = 0.0;
    m_iMaxIn = 0;
    m_sFirstIn = "";
    m_bWarnedMoved = false;
    m_bBumped = false;
    m_bCracked = false;
    m_fAskedAt = 0.0;
    m_bTapSaid = false;
    m_sOutcome = "";
    m_iRetry = 0;
    m_bZuluSet = false;
    m_bZuluGiven = false;
    m_bChargeOnDoor = false;
    m_bDetonated = false;
    m_bBlastHold = false;
    m_bDoorWasOpen = false;
    m_BlastWho.Remove(0, m_BlastWho.Length);
    m_BlastSent.Remove(0, m_BlastSent.Length);
    m_fNoLineAt = 0.0;
    m_fStepLogAt = 0.0;
    m_iResultN = 0;
    m_iSafeUsed = 0;
    m_fSetterSentAt = 0.0;
    sWhy = Gate(T, D, iMethod);
    if (sWhy != "")
        return sWhy;

    m_vN = class'SmartTargetDoorKit'.static.IntoRoom(D, TeamSide());
    m_bToward = class'SmartTargetDoorKit'.static.SwingsToward(D, m_vN);
    m_iDegBefore = Deg();
    if (IsBreach(iMethod))
        m_Worker = Carrier(T, G_CHARGE, m_iWorkGroup, None, D);
    else if (IsShotgun(iMethod))
        m_Worker = Carrier(T, G_SHOTGUN, m_iWorkGroup);
    else
        m_Worker = FrontMember();
    if (m_Worker == None)
        return "no carrier";
    if (m_iWorkGroup > 0)
        m_WorkWeapon = m_Worker.GetWeaponInGroup(m_iWorkGroup);
    m_bChargeOnDoor = IsBreach(iMethod) && R6BreachingChargeGadget(m_WorkWeapon) != None
        && R6BreachingChargeGadget(m_WorkWeapon).m_bChargeInPosition && R6BreachingChargeGadget(m_WorkWeapon).m_IORDoor == D;
    if (ThrowBit(iMethod) != 0)
    {
        m_Thrower = Carrier(T, ThrowBit(iMethod), m_iThrowGroup, m_Worker);
        if (m_Thrower == None)
            m_Thrower = Carrier(T, ThrowBit(iMethod), m_iThrowGroup);
    }
    if (IsShotgun(iMethod) && m_bToward)
        m_Puller = FrontMember(m_Worker);
    m_vHold = class'SmartTargetDoorKit'.static.Spot(D, m_vN, 3);
    if (IsCheck(iMethod))
        m_vHold = CA.m_vStackPoint;
    if (IsShotgun(iMethod))
        m_vWorkSpot = ShotSpot(0);
    else
        m_vWorkSpot = class'SmartTargetDoorKit'.static.Spot(D, m_vN, 0);
    m_vPullSpot = class'SmartTargetDoorKit'.static.Spot(D, m_vN, 0);
    m_vThrowSpot = class'SmartTargetDoorKit'.static.Spot(D, m_vN, 2);

    L("order", "label=" $ Underscore(MethodLabel(iMethod)) @ "zulu=" $ bOnZulu @ "swing=" $ class'SmartTargetDoorKit'.static.SwingWord(m_bToward)
        @ "locked=" $ D.m_bIsDoorLocked @ "lock_hp=" $ D.m_iCurrentLockHP @ "deg=" $ m_iDegBefore @ "group=" $ m_iWorkGroup
        @ "thrower=" $ WhoName(m_Thrower) @ "grenade=" $ m_sGrenade @ "puller=" $ WhoName(m_Puller) @ "members=" $ T.m_iMemberCount
        @ "reuse_charge=" $ int(m_bChargeOnDoor));
    // A check's team is on its way to the stack point already.
    if (!IsCheck(iMethod))
        TeamMove();
    // A non-Zulu order clears a pending Zulu as stock does (the team move's stock request already has).
    // A Zulu order sets the stock wait once the team has moved (BeginApproach): the stock team move itself
    // waits for the go code while it is set.
    if (!bOnZulu && T.m_bCAWaitingForZuluGoCode)
        T.ResetZuluGoCode();
    GoStep(S_MOVE);
    return "";
}

// The rest of the team to the hold point, back from the doorway (the stock team move); skipped when
// the team is already there.
function TeamMove()
{
    local R6Rainbow R;
    local vector F;

    R = FrontMember();
    if (R != None && VSize(R.Location - m_vHold) < 250.0)
    {
        L("move", "skipped=1");
        return;
    }
    F = m_vHold;
    if (CA.FloorBelow(m_vHold + vect(0,0,40), F) == false)
        F = NearNode().Location;
    if (T.m_bLeaderIsAPlayer && T == CA.m_Player.m_TeamManager && CA.m_Player.m_CurrentCircumstantialAction != None)
        CA.SendMoveTo(CA.m_Player.m_CurrentCircumstantialAction, F);
    else
    {
        T.m_iTeamAction = 256;
        T.MoveTeamTo(F);
    }
    L("move", "to_lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(D, F)) @ "to_depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, F)));
}

function Cancel(string sWhy)
{
    if (Active())
        Finish("cancelled:" $ Underscore(sWhy));
}

function Finish(string sOutcome)
{
    local R6RainbowAI AI;

    if (m_bTrigger && m_Worker != None)
    {
        AI = R6RainbowAI(m_Worker.Controller);
        if (AI != None)
            AI.StopFiring();
    }
    m_bTrigger = false;
    // A check that ends after its crack leaves the door as it found it. Opened wider since: someone else's doing.
    if (m_bCracked && D != None && !D.bDeleteMe && !D.m_bBroken && float(Deg()) <= m_fCrackDeg + 6.0)
    {
        class'SmartTargetDoorKit'.static.Crack(D, float(m_iCrackFrom), 1.0, None);
        L("close", "deg=" $ Deg() @ "to=" $ m_iCrackFrom @ "why=" $ sOutcome);
    }
    m_bCracked = false;
    Release(sOutcome);
    RestoreGoCode();
    if (T.m_BreachingDoor == D)
        T.m_BreachingDoor = None;
    m_sOutcome = sOutcome;
    L("outcome", "outcome=" $ sOutcome @ "deg=" $ Deg() @ "broken=" $ (D != None && D.m_bBroken) @ "locked=" $ (D != None && D.m_bIsDoorLocked) @ "shots=" $ m_iShots
        @ "contacts=" $ m_iMaxContacts @ "first_in=" $ m_sFirstIn @ "max_inside=" $ m_iMaxIn);
    m_iStep = S_IDLE;
    CA.FastOrderOver(T, sOutcome);
    // The native team state the order set (SETTING BREACH, WAITING...) does not outlive it (audit I4): the members
    // it drove hold now; the stock Clear of an entry sets its own.
    if (sOutcome != "entered")
        Status("", 2);
    else
        Status("", -1);
    // The performing team's word, not the team the player commands now (audit I3).
    if (sOutcome == "entered")
        CA.Caption(CA.TeamCaptionFor(T, "room entered"));
    else if (sOutcome == "breached")
        CA.Caption(CA.TeamCaptionFor(T, "door breached"));
    else if (Left(sOutcome, 7) == "failed:" || Left(sOutcome, 5) == "held:" || sOutcome == "flood_no_entry")
        CA.Caption(CA.TeamCaptionFor(T, MethodLabel(m_iMethod) @ "stopped"));
    if (IsCheck(m_iMethod))
        CA.CheckOver(T, D, sOutcome);
}

// The setter steps back from his own charge, beyond its blast: the stock fall-back spot is gone with
// the stock state's last steps.
function ClearSetter()
{
    local vector v;

    m_bWorkerThere = false;
    v = BlastSafeSpot(PickSafeSpot());
    SendTo(m_Worker, v, "clear_blast");
    m_fSetterSentAt = Now();
}

// The blast-safe spot (BlastSafeSpot) a member walks to: one not taken yet, and of those the farthest from the
// thrower's line to the doorway, so nobody stepping out of the blast stands in the flash's arc (the latch-side spot
// alone put the setter between a latch-side thrower and the door). In order when there is no throw.
function int PickSafeSpot()
{
    local int k, kBest;
    local float f, fBest;
    local vector A, B, P;

    kBest = -1;
    fBest = -1.0;
    for (k = 0; k < 3; k++)
    {
        if ((m_iSafeUsed & (1 << k)) != 0)
            continue;
        if (ThrowBit(m_iMethod) == 0 || m_Thrower == None)
        {
            kBest = k;
            break;
        }
        A = class'SmartTargetDoorKit'.static.Flat(m_Thrower.Location);
        B = class'SmartTargetDoorKit'.static.Flat(D.m_vVisibleCenter);
        P = class'SmartTargetDoorKit'.static.Flat(BlastSafeSpot(k));
        f = SegDist(P, A, B);
        if (f > fBest)
        {
            fBest = f;
            kBest = k;
        }
    }
    if (kBest < 0)
        kBest = 2;
    m_iSafeUsed = m_iSafeUsed | (1 << kBest);
    return kBest;
}

static function float SegDist(vector P, vector A, vector B)
{
    local float t, l;

    l = VSize(B - A);
    if (l < 1.0)
        return VSize(P - A);
    t = FClamp(((P - A) dot (B - A)) / (l * l), 0.0, 1.0);
    return VSize(P - (A + t * (B - A)));
}

// A spot beyond the charge's blast radius on the team's side: 0 the latch side, 1 the hinge side, 2 straight back.
function vector BlastSafeSpot(int k)
{
    switch (k)
    {
        case 0: return class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 200.0, -170.0);
        case 1: return class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, -80.0, -170.0);
    }
    return class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 64.0, -240.0);
}

// Every member this order drove is put back in a plain stock state: out of the charge, lock-pick and
// path states it started, the gadget put away; a Zulu wait we set and nobody gave is dropped. Members already
// in the stock Clear are left to it. The player's own order, if one caused this, runs after this.
function Release(string sOutcome)
{
    if (m_bZuluSet && T.m_bCAWaitingForZuluGoCode)
    {
        T.ResetZuluGoCode();
        L("release", "zulu_wait=dropped");
    }
    ReleaseOne(m_Worker, sOutcome);
    if (m_Puller != m_Worker)
        ReleaseOne(m_Puller, sOutcome);
    if (m_Thrower != m_Worker && m_Thrower != m_Puller)
        ReleaseOne(m_Thrower, sOutcome);
}

function ReleaseOne(R6Rainbow R, string sOutcome)
{
    local R6RainbowAI AI;
    local name St;

    if (R == None || !R.IsAlive())
        return;
    AI = R6RainbowAI(R.Controller);
    if (AI == None)
        return;
    GunBack(R, OutcomeWord(sOutcome));
    St = AI.GetStateName();
    if (St == 'PlaceBreachingCharge' || St == 'DetonateBreachingCharge' || St == 'LockPickDoor' || St == 'FindPathToTarget'
        || (St == 'BumpBackUp' && m_iStep < S_FLOOD))
    {
        L("release", "who=" $ R.Name @ "state=" $ St);
        Hold(R);
    }
    // Not for a member whose breaching gun GunBack already put away: it chose his group (his secondary when the primary
    // is dry, fix pass 4), and a switch to group 1 here would overwrite it in the queue.
    if (m_GunBackFor != R && (AI.m_iActionUseGadgetGroup != 0 || R.m_iCurrentWeapon >= 3))
    {
        AI.ResetGadgetGroup();
        CA.SwitchWhenFree(R, 1);
        L("release", "who=" $ R.Name @ "gadget=put_away");
    }
}

// The way out of an order, for the weapon_back line: finished, cancelled, timeout or the failure's word.
static function string OutcomeWord(string sOutcome)
{
    if (Left(sOutcome, 10) == "cancelled:")
        return "cancelled";
    if (sOutcome == "failed:timeout" || Left(sOutcome, 13) == "failed:stall_")
        return "timeout";
    if (Left(sOutcome, 7) == "failed:")
        return Mid(sOutcome, 7);
    return "finished";
}

function RestoreGoCode()
{
    if (!m_bGoCodeSet)
        return;
    m_bGoCodeSet = false;
    if (!T.m_bCAWaitingForZuluGoCode && T.m_eGoCode == GOCODE_Zulu)
        T.m_eGoCode = GOCODE_None;
}

function Tick()
{
    if (m_iStep == S_IDLE)
        return;
    if (CA == None || CA.m_Player == None || T == None)
    {
        m_iStep = S_IDLE;
        return;
    }
    if (D == None || D.bDeleteMe)
    {
        // The door went away mid-order: the members are released and the go code restored as on any end
        // (audit I2).
        Finish("cancelled:door_gone");
        return;
    }
    if (T.m_iMemberCount < 2)
    {
        Finish("failed:no_team");
        return;
    }
    if (NeedWorker() && !WorkerOk() && !RePick())
        return;
    if (m_iStep < S_ACT && !m_bWarnedMoved && Deg() > m_iDegBefore + 10)
    {
        // The door was bumped or opened by someone else before the loud step (docs/re/door-natives.md:
        // an ajar door opens on touch): logged, and the order goes on.
        m_bWarnedMoved = true;
        L("warn", "door_moved deg=" $ Deg());
    }
    if (Watchdog())
        return;
    // On Zulu they wait for the go code first, and ask then (BeginAct).
    if (m_iMethod == M_EASE_CLEAR && !OnHoldForZulu() && (m_iStep == S_MOVE || m_iStep == S_APPROACH || m_iStep == S_DOORWAY))
    {
        if (PlayerInDoorway())
            AskOut();
        else if (m_iStep != S_DOORWAY)
            m_fAskedAt = 0.0;
    }
    if (CA.m_iBreachTestFreeze != 0 && m_iStep == S_APPROACH)
        return;   // test scaffolding (CmdBreachFreeze_EX): the step's own logic never runs, the watchdog must end it
    switch (m_iStep)
    {
        case S_MOVE: MoveTick(); break;
        case S_APPROACH: ApproachTick(); break;
        case S_PICK: PickTick(); break;
        case S_PLACE: PlaceTick(); break;
        case S_ZULU: ZuluTick(); break;
        case S_ACT: ActTick(); break;
        case S_PEEK: PeekTick(); break;
        case S_THROW: ThrowTick(); break;
        case S_FLOOD: EntryTick(); break;
        case S_GRENADE: GrenadeTick(); break;
        case S_CLOSE: CloseTick(); break;
        case S_DOORWAY: DoorwayTick(); break;
    }
    m_fLastTick = Now();
}

static function string StepName(int i)
{
    switch (i)
    {
        case S_MOVE: return "move";
        case S_APPROACH: return "approach";
        case S_PICK: return "pick";
        case S_PLACE: return "place";
        case S_ZULU: return "zulu";
        case S_ACT: return "act";
        case S_PEEK: return "peek";
        case S_THROW: return "throw";
        case S_FLOOD: return "flood";
        case S_GRENADE: return "grenade";
        case S_CLOSE: return "close";
        case S_DOORWAY: return "doorway";
    }
    return "idle";
}

// The most a step may take: past it the order stops with a stall line (never a silent hang). The Zulu
// wait has none: it waits for the player, as the stock one does, and says so every 5 s.
static function float StepBudget(int i)
{
    switch (i)
    {
        case S_MOVE: return 15.0;
        case S_APPROACH: return 25.0;
        case S_PICK: return 45.0;
        case S_PLACE: return 35.0;
        case S_ACT: return 40.0;
        case S_PEEK: return 10.0;
        case S_THROW: return 10.0;
        case S_FLOOD: return 20.0;
        case S_GRENADE: return 65.0;
        case S_CLOSE: return 6.0;
    }
    return 0.0;
}

// A "still" line every 5 s a step runs, and the watchdog: true when it ended the order.
function bool Watchdog()
{
    local float fIn, fMax;

    fIn = Now() - m_fStepAt;
    if (fIn >= 5.0 && Now() >= m_fStepLogAt)
    {
        m_fStepLogAt = Now() + 5.0;
        L("still", "step=" $ StepName(m_iStep) @ "secs=" $ int(fIn) @ TeamState());
    }
    fMax = StepBudget(m_iStep);
    if (fMax > 0.0 && fIn > fMax)
    {
        L("stall", "what=" $ StepName(m_iStep) @ "watchdog=1 secs=" $ int(fIn));
        CA.m_iBreachTestFreeze = 0;
        Finish("failed:stall_" $ StepName(m_iStep));
        return true;
    }
    return false;
}

function bool WorkerOk()
{
    return m_Worker != None && m_Worker.IsAlive() && R6RainbowAI(m_Worker.Controller) != None;
}

// The worker is needed until the door is open: after that the throw has its own carrier and the
// flood its own front man. A charge already on the door goes off without its setter.
function bool NeedWorker()
{
    if (IsBreach(m_iMethod) && (m_bDetonated || ChargeLive()))
        return false;
    if (m_iStep == S_MOVE || m_iStep == S_APPROACH || m_iStep == S_PICK || m_iStep == S_PLACE || m_iStep == S_ZULU || m_iStep == S_DOORWAY)
        return true;
    if (m_iStep == S_ACT)
        return !DoorIsOpen() && !m_bLockBroken;
    return false;
}

function bool ChargeLive()
{
    local R6BreachingChargeGadget W;

    W = R6BreachingChargeGadget(m_WorkWeapon);
    return W != None && !W.bDeleteMe && W.m_bChargeInPosition;
}

// Another member takes the worker's part; false (and the order ended) when nobody can.
function bool RePick()
{
    local R6Rainbow Was;
    local int g;

    Was = m_Worker;
    GunBack(Was, "replaced");
    if (IsBreach(m_iMethod))
        m_Worker = Carrier(T, G_CHARGE, g, Was, D);
    else if (IsShotgun(m_iMethod))
        m_Worker = Carrier(T, G_SHOTGUN, g, Was);
    else
        m_Worker = FrontMember(Was);
    if (m_Worker == None)
    {
        m_Worker = Was;
        Finish("failed:no_carrier");
        return false;
    }
    if (g > 0)
    {
        m_iWorkGroup = g;
        m_WorkWeapon = m_Worker.GetWeaponInGroup(g);
    }
    L("repick", "who=" $ m_Worker.Name @ "was=" $ WhoName(Was) @ "step=" $ m_iStep);
    if (m_iStep == S_PLACE || m_iStep == S_PICK || m_iStep == S_DOORWAY || (m_iStep == S_ACT && IsShotgun(m_iMethod)))
    {
        m_bWorkerThere = false;
        m_bLockBroken = false;
        BeginApproach();
    }
    else if (m_iStep == S_APPROACH)
    {
        m_bWorkerThere = false;
        SendTo(m_Worker, m_vWorkSpot, "worker");
    }
    return true;
}

function MoveTick()
{
    local R6Rainbow R;

    R = FrontMember();
    if (Now() - m_fStepAt < 0.5)
        return;
    if ((R != None && VSize(R.Location - m_vHold) < 300.0 && T.LastMemberIsStationary()) || Now() - m_fStepAt > 10.0)
    {
        if (Now() - m_fStepAt > 10.0)
            L("stall", "what=move");
        // Who leads the stack is known only now.
        if (IsCheck(m_iMethod) && R != None)
            m_Worker = R;
        BeginApproach();
    }
}

// The player gave the Zulu go code (CA.BreachZulu: the key, the go rose, the list), before the stock reset runs.
// It counts whenever it comes: during the team move (before the stock wait is set) it is remembered; during the
// charge placement the stock reset would put the go code back to None and the stock state would detonate by
// itself, so the backup it restores is Zulu (the hold) and the order detonates itself after the placement.
function ZuluPressed()
{
    if (!m_bZulu || m_iStep == S_IDLE)
        return;
    if (!m_bZuluGiven)
        L("zulu_pressed", "step=" $ m_iStep);
    m_bZuluGiven = true;
}

// The Zulu wait is the stock one (TeamActionRequestWaitForZuluGoCode's first lines) and its stock voice.
function SetZulu()
{
    if (!T.m_bCAWaitingForZuluGoCode)
    {
        T.m_bCAWaitingForZuluGoCode = true;
        T.m_eBackupGoCode = T.m_eGoCode;
        T.m_eGoCode = GOCODE_Zulu;
    }
    T.PlayOrderTeamOnZulu();
    m_bZuluSet = true;
    L("zulu_set");
}

function BeginApproach()
{
    if (m_bZulu && m_iStep == S_MOVE)
    {
        if (m_bZuluGiven)
            L("zulu_go", "early=1");
        else
            SetZulu();
    }
    GoStep(S_APPROACH);
    // He stands beside the door from the check: no walk round by the door's node.
    if (!m_bWorkerThere && FromStack() && VSize(class'SmartTargetDoorKit'.static.Flat(m_Worker.Location - m_vWorkSpot)) < 60.0)
    {
        Hold(m_Worker);
        m_bWorkerThere = true;
    }
    if (!m_bWorkerThere)
        SendTo(m_Worker, m_vWorkSpot, "worker");
    if (m_Puller != None && !m_bPullerThere)
        SendTo(m_Puller, m_vPullSpot, "puller");
    if (m_Thrower != None && m_Thrower != m_Worker && !m_bThrowerThere)
        SendTo(m_Thrower, m_vThrowSpot, "thrower");
}

function bool InEntryState(R6Rainbow R)
{
    local R6RainbowAI AI;

    AI = R6RainbowAI(R.Controller);
    return AI != None && (AI.IsInState('LeadRoomEntry') || AI.IsInState('RoomEntry') || AI.IsInState('LockPickDoor') || AI.IsInState('PerformAction'));
}

function ApproachTick()
{
    if (InEntryState(m_Worker))
    {
        // The path crossed the door (stock room entry, native NeedToOpenDoor): kept out of it.
        L("warn", "worker_in_entry state=" $ m_Worker.Controller.GetStateName());
        Hold(m_Worker);
        m_bWorkerThere = true;
    }
    if (!m_bWorkerThere && Arrived(m_Worker, m_vWorkSpot))
        m_bWorkerThere = true;
    if (!m_bWorkerThere && m_iRetry == 0 && Now() - m_fStepAt > 3.0 && m_Worker.Controller.IsInState('HoldPosition') && VSize(m_Worker.Velocity) < 10.0)
    {
        m_iRetry = 1;
        SendTo(m_Worker, m_vWorkSpot, "worker_retry");
    }
    if (m_Puller != None && !m_bPullerThere && Arrived(m_Puller, m_vPullSpot))
        m_bPullerThere = true;
    if (m_Thrower != None && m_Thrower != m_Worker && !m_bThrowerThere && Arrived(m_Thrower, m_vThrowSpot))
        m_bThrowerThere = true;
    if (!(m_bWorkerThere && (m_Puller == None || m_bPullerThere) && (m_Thrower == None || m_Thrower == m_Worker || m_bThrowerThere)))
    {
        if (Now() - m_fStepAt <= 20.0)
            return;
        L("stall", "what=approach worker=" $ m_bWorkerThere @ "puller=" $ m_bPullerThere @ "thrower=" $ m_bThrowerThere
            @ "state=" $ m_Worker.Controller.GetStateName());
        if (FromStack() && !m_bWorkerThere)
        {
            Finish("failed:not_at_door");
            return;
        }
    }
    m_bWorkerThere = true;
    m_bPullerThere = true;
    m_bThrowerThere = true;
    L("in_position", "lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(D, m_Worker.Location)) @ "depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, m_Worker.Location))
        @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStepAt));
    if (IsCheck(m_iMethod))
    {
        BeginCheck();
        return;
    }
    if (IsShotgun(m_iMethod))
    {
        // He stops where he came in (within 56 uu of the spot): no walking on through the shells.
        Hold(m_Worker);
        CA.SwitchWhenFree(m_Worker, m_iWorkGroup);
    }
    if (m_iMethod == M_EASE_CLEAR && !OnHoldForZulu())
        GoStep(S_DOORWAY);
    else if (IsCrackMethod() && D.m_bIsDoorLocked && D.m_bIsDoorClosed)
        BeginPick();
    else if (IsBreach(m_iMethod) && m_bChargeOnDoor)
    {
        L("charge_on_door", "reused=1");
        GoStep(S_ZULU);
    }
    else if (IsBreach(m_iMethod))
        BeginPlace();
    else
        GoStep(S_ZULU);
}

//-----------------------------------------------------------------------------
// Ease Open & Clear looks for the player before the door moves: with him in the doorway nobody gets in.
//-----------------------------------------------------------------------------

// A Zulu order whose go code has not come yet (the stock wait is set once the team has moved).
function bool OnHoldForZulu()
{
    return T.m_bCAWaitingForZuluGoCode || (m_bZulu && m_iStep == S_MOVE && !m_bZuluGiven);
}

function AskOut()
{
    if (m_fAskedAt <= 0.0)
    {
        m_fAskedAt = Now();
        m_fAskNext = 0.0;
    }
    if (Now() < m_fAskNext)
        return;
    m_fAskNext = Now() + 4.0;
    CA.Caption(CA.TeamCaptionFor(T, CA.DoorwayText()));
    L("doorway", "player=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, CA.m_Player.Pawn.Location)) $ ","
        $ int(class'SmartTargetDoorKit'.static.Lateral(D, CA.m_Player.Pawn.Location))
        @ "deg=" $ Deg() @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fAskedAt));
}

function DoorwayTick()
{
    if (PlayerInDoorway())
    {
        if (Now() - m_fAskedAt < m_fDoorwaySecs)
            return;
        Finish("held:doorway");
        class'SmartTargetVoice'.static.CantDo(CA, T);
        // The team stands as it stood: the next tap is a second tap again.
        CA.NoteStacked(T, D);
        return;
    }
    if (m_fAskedAt > 0.0)
        L("doorway_free", "deg=" $ Deg() @ "waited=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fAskedAt));
    m_fAskedAt = 0.0;
    if (D.m_bIsDoorLocked && D.m_bIsDoorClosed)
        BeginPick();
    else
        GoStep(S_ZULU);
}

//-----------------------------------------------------------------------------
// The checks: the trap scan first (a crack would set a tripwire off), then SmartTargetCA says how he looks.
//-----------------------------------------------------------------------------

function BeginCheck()
{
    Hold(m_Worker);
    m_iTraps = class'SmartTargetDoorKit'.static.ScanTraps(D, CA.TrapClasses);
    if (CA.CheckAtDoor(T, D, m_iMethod == M_TRAP_CHECK, m_iTraps) != "crack")
    {
        CheckDone();
        return;
    }
    if (DoorIsOpen())
    {
        m_bDoorWasOpen = true;
        BeginPeek();
        return;
    }
    GoStep(S_ACT);
    BeginCrack();
}

// The end of a check: a trap the scan or the look found, or none.
function CheckDone()
{
    local vector v;

    if (m_iTraps <= 0)
    {
        Finish("checked");
        return;
    }
    Finish("trap");
    // Beside the frame he is in the way of the man who works the trap (Defuse Trap): one step back.
    if (WorkerOk())
    {
        v = BlastSafeSpot(0);
        SendTo(m_Worker, v, "step_back");
    }
}

// Peek's crack: the front man eases the door 25 deg from beside the latch jamb. A check of a door that stands ajar
// eases it no further shut, and sets it back to where it was.
function BeginCrack()
{
    m_fCrackDeg = 25.0;
    if (IsCheck(m_iMethod))
    {
        m_iCrackFrom = Deg();
        m_bCracked = true;
        m_fCrackDeg = FMax(m_fCrackDeg, float(m_iCrackFrom));
    }
    class'SmartTargetDoorKit'.static.Crack(D, m_fCrackDeg, 3.0, m_Worker);
    Status("OpeningDoor", 9);
}

//-----------------------------------------------------------------------------
// Lock pick (crack methods on a locked door): the stock LockPickDoor from the near node.
//-----------------------------------------------------------------------------

function BeginPick()
{
    local R6RainbowAI AI;

    GoStep(S_PICK);
    AI = R6RainbowAI(m_Worker.Controller);
    AI.ForceCurrentDoor(NearNode());
    AI.GotoLockPickState(D);
    Status("LockPicking", -1);
    L("pick", "begin=1");
}

function PickTick()
{
    if (!D.m_bIsDoorLocked)
    {
        L("pick", "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStepAt));
        Hold(m_Worker);
        m_bWorkerThere = false;
        BeginApproach();
        return;
    }
    if (Now() - m_fStepAt > 40.0)
        Finish("failed:pick");
}

//-----------------------------------------------------------------------------
// Breach charge: the stock PlaceBreachingCharge on the carrier (walk to the door node, place, fall back),
// held at its wait: the team's go code is not None while it runs (R6RainbowAI.PlaceBreachingCharge would
// otherwise detonate by itself and go on to Patrol). We take over at progress 2.
//-----------------------------------------------------------------------------

function BeginPlace()
{
    local R6RainbowAI AI;

    GoStep(S_PLACE);
    AI = R6RainbowAI(m_Worker.Controller);
    T.m_BreachingDoor = D;
    AI.m_iActionUseGadgetGroup = m_iWorkGroup;
    // The stock state detonates by itself once its setter has backed off with the go code None
    // (R6RainbowAI.PlaceBreachingCharge, MoveAwayFromDoor). We take him over as soon as the charge is on the door
    // (progress 1, the state's 2.5 s placing pause), before that point; the go code is never touched, so the HUD
    // never reads Zulu on a non-Zulu order.
    AI.ResetStateProgress();
    AI.GotoState('PlaceBreachingCharge');
    Status("SettingBreach", 20);
}

function PlaceTick()
{
    local R6RainbowAI AI;
    local R6BreachingChargeGadget W;

    if (!WorkerOk())
    {
        // The setter is down with his charge on the door: it goes off without him.
        L("place", "setter_down=1 charge_live=" $ ChargeLive());
        RestoreGoCode();
        GoStep(S_ZULU);
        return;
    }
    AI = R6RainbowAI(m_Worker.Controller);
    W = R6BreachingChargeGadget(m_WorkWeapon);
    if (AI.IsInState('DetonateBreachingCharge'))
    {
        // The stock state went on to detonate by itself after all: the breach happened; the setter is held.
        L("place", "stock_detonate=1");
        m_bDetonated = true;
        RestoreGoCode();
        GoStep(S_ACT);
        return;
    }
    if (AI.IsInState('PlaceBreachingCharge') && AI.m_iStateProgress >= 1 && W != None && W.m_bChargeInPosition)
    {
        Hold(m_Worker);
        CA.SwitchWhenFree(m_Worker, 1);
        ClearSetter();
        L("place", "fallback=0 lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(D, m_Worker.Location)) @ "depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, m_Worker.Location))
            @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStepAt));
        GoStep(S_ZULU);
        return;
    }
    // A bump (stock BumpBackUp) steps him aside and hands him back to the placement.
    if (AI.IsInState('BumpBackUp') && Now() - m_fStepAt < 30.0)
        return;
    if (!AI.IsInState('PlaceBreachingCharge') && Now() - m_fStepAt > 1.0)
    {
        RestoreGoCode();
        if (W != None && W.m_bChargeInPosition)
        {
            L("place", "fallback=0 left_state=" $ AI.GetStateName());
            GoStep(S_ZULU);
        }
        else
            Finish("failed:place_left_state_" $ AI.GetStateName());
        return;
    }
    if (AI.m_iStateProgress == 0 && Now() - m_fStepAt > 10.0)
    {
        // The walk to the door node loops when the node is taken (the stock state's arrival check):
        // the charge is set from where he stands.
        L("stall", "what=place dist=" $ int(VSize(m_Worker.Location - D.Location)));
        if (W == None || VSize(m_Worker.Location - D.Location) > 320.0)
        {
            Finish("failed:place_unreachable");
            return;
        }
        // Faced to the door first: which face of the charge points where follows the setter's facing.
        m_Worker.SetRotation(class'SmartTargetDoorKit'.static.YawOnly(rotator(D.m_vVisibleCenter - m_Worker.Location).Yaw));
        AI.Focus = D;
        W.NPCPlaceCharge(D);
        Hold(m_Worker);
        CA.SwitchWhenFree(m_Worker, 1);
        L("place", "fallback=1");
        ClearSetter();
        GoStep(S_ZULU);
        return;
    }
    if (Now() - m_fStepAt > 30.0)
        Finish("failed:place_timeout");
}

//-----------------------------------------------------------------------------
// Zulu
//-----------------------------------------------------------------------------

function ZuluTick()
{
    if (T.m_bCAWaitingForZuluGoCode)
    {
        if (!m_bZuluLogged)
        {
            m_bZuluLogged = true;
            L("zulu_wait");
            Status("Waiting", 1);
        }
        return;
    }
    if (m_bZuluLogged)
        L("zulu_go", "waited=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStepAt));
    BeginAct();
}

//-----------------------------------------------------------------------------
// The method's step
//-----------------------------------------------------------------------------

function BeginAct()
{
    local R6BreachingChargeGadget W;
    local R6RainbowAI AI;

    if (m_iMethod == M_EASE_CLEAR && PlayerInDoorway())
    {
        GoStep(S_DOORWAY);
        return;
    }
    GoStep(S_ACT);
    AI = None;
    if (m_Worker != None)
        AI = R6RainbowAI(m_Worker.Controller);
    // The open-door Peek & Clear: the front man is beside the latch jamb; he looks round the frame.
    if (m_iMethod == M_PEEK_CLEAR_OPEN)
    {
        m_bDoorWasOpen = true;
        BeginPeek();
        return;
    }
    // The door is already open (someone else opened it, or it was bumped): straight to the entry.
    // Ease Open & Clear eases a door that stands ajar on from where it is; it is open for it when the game says so.
    if (DoorIsOpen() && m_iMethod != M_ON_MY_GRENADE && m_iMethod != M_EASE_OPEN
        && (m_iMethod != M_EASE_CLEAR || D.m_bBroken || !D.m_bIsDoorClosed))
    {
        m_bDoorWasOpen = true;
        if (m_iMethod == M_PEEK || m_iMethod == M_PEEK_CLEAR)
        {
            L("peek_as_found", "deg=" $ Deg());
            BeginPeek();
        }
        else if (m_iMethod == M_BREACH)
            Finish("held:door_open");
        else
        {
            L("door_open", "how=already deg=" $ Deg());
            AfterOpen();
        }
        return;
    }
    if (IsBreach(m_iMethod))
    {
        W = R6BreachingChargeGadget(m_WorkWeapon);
        if (m_bDetonated)
            return;
        if (W == None || W.bDeleteMe || !W.m_bChargeInPosition)
        {
            Finish("failed:no_charge");
            return;
        }
        m_fBlastAt = Now();
        TryDetonate();
        return;
    }
    if (IsShotgun(m_iMethod))
    {
        m_iLockHP0 = D.m_iCurrentLockHP;
        // One shell at the latch on every door, locked or not, with any shotgun; the
        // next man pulls a door that opens toward the team. No hinges in the team order.
        m_iZoneAim = 1;
        L("zones", "toward=" $ m_bToward @ "gun=" $ WhoName(m_WorkWeapon) @ "gone=" $ ZonesGone());
        Status("ShootingLock", -1);
        return;
    }
    if (m_iMethod == M_PEEK || m_iMethod == M_PEEK_CLEAR)
    {
        BeginCrack();
        return;
    }
    if (m_iMethod == M_EASE_OPEN || m_iMethod == M_EASE_CLEAR)
    {
        m_fCrackDeg = float(D.m_iMaxOpeningDeg);
        class'SmartTargetDoorKit'.static.Crack(D, m_fCrackDeg, 3.0, m_Worker);
        Status("OpeningDoor", 9);
        return;
    }
    if (m_iMethod == M_ON_MY_GRENADE)
    {
        if (D.m_bIsDoorClosed && !D.m_bBroken && Deg() < 40)
        {
            m_fCrackDeg = 45.0;
            class'SmartTargetDoorKit'.static.Crack(D, m_fCrackDeg, 3.0, m_Worker);
            Status("OpeningDoor", 9);
        }
        else
            Arm();
    }
}

function bool DoorIsOpen()
{
    return D.m_bBroken || !D.m_bIsDoorClosed || Deg() >= 30;
}

// Friendlies (team members, the player, hostages) the charge could hurt, by the stock blast's zones
// (R6BreachingChargeUnit.HurtPawns) around the door's visible centre: on the charge's front face anywhere in the
// radius (kill within the kill radius, damage out to the radius), behind it within half the radius (stun). The
// radii are the stock unit's own defaults. Names, "" for none.
function string InBlast(optional out string sSeen)
{
    local R6BreachingChargeGadget W;
    local Actor Charge;
    local Pawn P;
    local vector C, vFace, vDir;
    local float fR, fDist;
    local bool bFace;
    local string sWho;

    W = R6BreachingChargeGadget(m_WorkWeapon);
    if (W != None)
        Charge = W.BulletActor;
    C = D.m_vVisibleCenter;
    fR = class'R6BreachingChargeUnit'.default.m_fExplosionRadius;
    if (Charge != None)
    {
        bFace = true;
        if (Charge.DrawScale3D.Y > 0.0)
            vFace = vector(Charge.Rotation) cross vect(0,0,-1);
        else
            vFace = vector(Charge.Rotation) cross vect(0,0,1);
    }
    m_BlastWho.Remove(0, m_BlastWho.Length);
    sSeen = "center=" $ int(C.X) $ "," $ int(C.Y) $ "," $ int(C.Z) @ "face=" $ int(bFace);
    foreach CA.m_Player.DynamicActors(class'Pawn', P)
    {
        if (!P.IsAlive() || (R6Rainbow(P) == None && R6Hostage(P) == None))
            continue;
        fDist = VSize(P.Location - C);
        if (fDist <= fR * 2.0)
            sSeen = sSeen @ P.Name $ ":" $ int(fDist) $ ":" $ int(CA.m_Player.FastTrace(C, P.Location)) $ int(CA.m_Player.FastTrace(C, P.Location + P.EyePosition()))
                $ ":" $ int(100.0 * (Normal(P.Location - C) dot vFace));
        if (fDist > fR)
            continue;
        // No line-of-sight pass: the stock blast traces from the visible centre with its own flags, and a trace
        // of ours from that point can read blocked where the stock one is not (logged in blast_check). Counted by
        // the radii alone, on the safe side.
        vDir = Normal(P.Location - C);
        if (bFace && (vDir dot vFace) < 0.0 && fDist >= fR * 0.5)
            continue;
        if (sWho != "")
            sWho = sWho $ ",";
        sWho = sWho $ P.Name;
        m_BlastWho[m_BlastWho.Length] = P;
    }
    return sWho;
}

function bool Sent(Pawn P)
{
    local int i;

    for (i = 0; i < m_BlastSent.Length; i++)
        if (m_BlastSent[i] == P)
            return true;
    return false;
}

// Our own team members in the blast walk out of it (once each, to a spot beyond the radius); returns how many
// were sent now. The player, hostages and others are waited for.
function int ClearBlast()
{
    local int i, n;
    local R6Rainbow R;
    local vector v;

    for (i = 0; i < m_BlastWho.Length; i++)
    {
        R = R6Rainbow(m_BlastWho[i]);
        if (R == None || R.m_bIsPlayer || R6RainbowAI(R.Controller) == None || Sent(R))
            continue;
        // The setter on his way out (ClearSetter) is not sent a second time while he walks.
        if (R == m_Worker && m_fSetterSentAt > 0.0 && Now() - m_fSetterSentAt < 3.0 && VSize(R.Velocity) > 10.0)
            continue;
        if (R == m_Worker && m_fSetterSentAt > 0.0 && Now() - m_fSetterSentAt < 0.5)
            continue;
        m_BlastSent[m_BlastSent.Length] = R;
        v = BlastSafeSpot(PickSafeSpot());
        SendTo(R, v, "clear_blast");
        n++;
    }
    return n;
}

// Detonates the charge when nobody of ours is in its blast. Team members in it are moved out first;
// for anyone we cannot move (the player) it holds, up to 20 s, then refuses.
function TryDetonate()
{
    local R6BreachingChargeGadget W;
    local R6RainbowAI AI;
    local string sWho, sSeen;

    sWho = InBlast(sSeen);
    if (sWho != "")
    {
        if (!m_bBlastHold)
            L("blast_check", sSeen);
        if (ClearBlast() > 0)
            L("clear_blast", "moving=" $ m_BlastSent.Length);
        if (!m_bBlastHold)
        {
            m_bBlastHold = true;
            m_fBlastAt = Now();
            L("hold", "what=clear_blast who=" $ sWho @ "radius=" $ int(class'R6BreachingChargeUnit'.default.m_fExplosionRadius));
            Status("Waiting", 1);
        }
        else if (Now() - m_fBlastAt > 20.0)
        {
            L("stall", "what=blast who=" $ sWho);
            Finish("held:blast_zone");
        }
        return;
    }
    m_bBlastHold = false;
    W = R6BreachingChargeGadget(m_WorkWeapon);
    W.NPCDetonateCharge();
    m_bDetonated = true;
    m_fStepAt = Now();
    if (m_Worker != None && m_Worker.IsAlive())
    {
        AI = R6RainbowAI(m_Worker.Controller);
        if (AI != None)
        {
            CA.SwitchWhenFree(AI.m_pawn, 1);
            AI.ResetGadgetGroup();
        }
    }
    if (T.m_BreachingDoor == D)
        T.m_BreachingDoor = None;
    L("blast_check", sSeen);
    L("detonate", "dist=" $ int(VSize(m_WorkWeapon.Location - D.Location)) @ "waited=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fBlastAt));
}

function ActTick()
{
    if (IsBreach(m_iMethod))
    {
        if (!m_bDetonated)
        {
            TryDetonate();
            return;
        }
        if (WorkerOk() && (m_Worker.Controller.IsInState('Patrol') || m_Worker.Controller.IsInState('DetonateBreachingCharge')))
            Hold(m_Worker);
        if (Now() - m_fStepAt < 1.0)
            return;
        if (D.m_bBroken || !D.m_bIsDoorClosed || Deg() > 30)
        {
            L("breached", "broken=" $ D.m_bBroken @ "deg=" $ Deg());
            if (m_iMethod == M_BREACH)
                Finish("breached");
            else if (ThrowBit(m_iMethod) != 0)
                BeginThrow();
            else
                BeginFlood();
        }
        else if (Now() - m_fStepAt > 3.0)
            Finish("failed:door_held");
        return;
    }
    if (IsShotgun(m_iMethod))
    {
        ShotTick();
        return;
    }
    if (m_iMethod == M_EASE_OPEN || m_iMethod == M_EASE_CLEAR)
    {
        if (Deg() >= int(m_fCrackDeg) - 5 || Now() - m_fStepAt > 8.0)
        {
            L("ease", "deg=" $ Deg() @ "max=" $ D.m_iMaxOpeningDeg @ "rate=" $ D.RotationRate.Yaw @ "default_rate=" $ D.default.RotationRate.Yaw
                @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStepAt));
            if (m_iMethod == M_EASE_CLEAR)
                AfterOpen();
            else
                Finish("opened");
        }
        return;
    }
    // A check's leaf met a pawn and was bumped wide: set back to the crack once.
    if (IsCheck(m_iMethod) && !m_bBumped && float(Deg()) > m_fCrackDeg + 5.0)
    {
        m_bBumped = true;
        log("[Cmd] warn door_bumped door=" $ D.Name @ "want=" $ int(m_fCrackDeg) @ "got=" $ Deg());
        class'SmartTargetDoorKit'.static.Crack(D, m_fCrackDeg, 1.0, None);
        m_fStepAt = Now();
        return;
    }
    // Peek, Peek & Clear, On My Grenade: the crack.
    if (float(Deg()) >= m_fCrackDeg - 1.0 || Now() - m_fStepAt > 4.0)
    {
        L("crack", "deg=" $ Deg() @ "want=" $ int(m_fCrackDeg) @ "rate=" $ D.RotationRate.Yaw @ "default_rate=" $ D.default.RotationRate.Yaw
            @ "gap_uu=" $ int(class'SmartTargetDoorKit'.static.GapWidth(D)) @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStepAt));
        if (m_iMethod == M_ON_MY_GRENADE)
            Arm();
        else
            BeginPeek();
    }
}

//-----------------------------------------------------------------------------
// Shotgun: the shooter aims at the lock (the band HitLock accepts: 118 uu along the leaf, 16 uu under
// the door's centre, on his face of the door) and fires single shots; the door's own R6TakeDamage takes the
// lock. Swinging away: the hits push it open. Swinging toward: the next man pulls it open.
//-----------------------------------------------------------------------------

// The shooter's spot, from this door's own geometry: the first of four, from the latch side round to
// the front of the lock, with a clear line at lock height to the lock's face (a door set deep in its wall hides
// the lock from the side). m_iShotSpot says which; none clear: the most frontal.
function vector ShotSpot(int iFrom)
{
    local int k;
    local vector v, vLock, vTo;

    vLock = LockSpot(D.Location - 100.0 * m_vN);
    for (k = iFrom; k < 4; k++)
    {
        v = ShotSpotAt(k);
        v.Z = vLock.Z;
        vTo = vLock + 4.0 * Normal(v - vLock);
        if (D.FastTrace(vTo, v))
        {
            m_iShotSpot = k;
            L("shot_spot", "k=" $ k @ "line=1 lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(D, v))
                @ "depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, v)));
            return ShotSpotAt(k);
        }
    }
    m_iShotSpot = 3;
    L("shot_spot", "k=3 line=0");
    return ShotSpotAt(3);
}

function vector ShotSpotAt(int k)
{
    switch (k)
    {
        case 0: return class'SmartTargetDoorKit'.static.Spot(D, m_vN, 1);
        case 1: return class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 170.0, -110.0);
        case 2: return class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 150.0, -115.0);
    }
    return class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 135.0, -125.0);
}

function vector LockSpot(vector vFrom)
{
    local vector vN;

    vN = Normal(class'SmartTargetDoorKit'.static.Flat(D.m_vNormal));
    if (((vFrom - D.Location) dot vN) < 0.0)
        vN = -vN;
    return D.Location - 118.0 * vector(D.Rotation) - vect(0,0,16) + 13.0 * vN;
}

// The aim point of a door zone: the zone's centre moved 13 uu toward the shooter's face (the lock aim's offset).
function vector ZoneAim(int iZone, vector vFrom)
{
    local vector vN;

    vN = class'SmartTargetDoorZone'.static.FrontNormal(D);
    if ((class'SmartTargetDoorZone'.static.Flat(vFrom - D.Location) dot vN) < 0.0)
        vN = -vN;
    return class'SmartTargetDoorZone'.static.Pos(D, iZone) + 13.0 * vN;
}

// The zones of D gone (the door zone rule's bits), 0 without the rule.
function int ZonesGone()
{
    local SmartTargetDoorZones M;

    M = class'SmartTargetDoorZones'.static.Get(CA);
    if (M == None)
        return 0;
    return M.Gone(D);
}

// A member holding a shotgun from an item slot (the breaching shotgun) puts it away and takes his primary weapon,
// or his secondary when the primary is empty. Every way out of the order calls it for the shooter.
function GunBack(R6Rainbow R, string sWhy)
{
    local R6RainbowAI AI;
    local int g;
    local R6EngineWeapon W;

    if (R == None || !R.IsAlive() || R == m_GunBackFor)
        return;
    // The weapon he is changing to, when a change is under way (cancelled while he draws it).
    W = R.EngineWeapon;
    if (R.m_bChangingWeapon && R.PendingWeapon != None)
        W = R.PendingWeapon;
    // The gun is already on its way out (the stock AI puts it away itself once the shell is fired, so at the flood his
    // change is to his primary): nothing to send, a second switch can restart the change. It still counts
    // as put away, once, for the line and for the later ways out.
    if (R.m_bChangingWeapon && W != None && W != R.EngineWeapon && R.EngineWeapon != None
        && int(R.EngineWeapon.m_eWeaponType) == 3 && R.EngineWeapon.m_InventoryGroup >= 3
        && !(int(W.m_eWeaponType) == 3 && W.m_InventoryGroup >= 3))
    {
        m_GunBackFor = R;
        // A backstop: queued behind the change under way; it does nothing when that weapon is already in his hands.
        CA.SwitchWhenFree(R, W.m_InventoryGroup);
        L("weapon_back", "who=" $ R.Name @ "to=" $ W.m_InventoryGroup @ "why=" $ sWhy @ "already=1");
        return;
    }
    if (W == None || int(W.m_eWeaponType) != 3 || W.m_InventoryGroup < 3)
        return;
    AI = R6RainbowAI(R.Controller);
    if (AI == None)
        return;
    g = 1;
    if (R.GetWeaponInGroup(1) == None || !R.GetWeaponInGroup(1).HasAmmo())
        g = 2;
    AI.ResetGadgetGroup();
    CA.SwitchWhenFree(R, g);
    m_GunBackFor = R;
    L("weapon_back", "who=" $ R.Name @ "to=" $ g @ "why=" $ sWhy);
}

// The last shell's effect once its pellets have landed (the hit points read at a shot are before it), once per
// shell. A pellet on the lock takes at least 400 (R6IORotatingDoor.R6TakeDamage), so the lock's drop counts them (at
// least: the lock stops at 0); a shell that reached the door at all shows in its hit points (`reached`; the AI's
// clip count is no witness: it did not drop for a shell that broke a lock, ECT test run 12-03).
function ShotResult(R6Rainbow P)
{
    if (m_iShots <= m_iResultN || D == None)
        return;
    m_iResultN = m_iShots;
    L("shot_result", "n=" $ m_iShots @ "lock_hp_before=" $ m_iLockAtShot @ "lock_hp_after=" $ D.m_iCurrentLockHP
        @ "lock_dmg=" $ (m_iLockAtShot - D.m_iCurrentLockHP) @ "lock_pellets_min=" $ ((m_iLockAtShot - D.m_iCurrentLockHP + 399) / 400)
        @ "door_dmg=" $ (m_iDoorAtShot - D.m_iCurrentHitPoints)
        @ "reached=" $ (m_iLockAtShot > D.m_iCurrentLockHP || m_iDoorAtShot > D.m_iCurrentHitPoints));
}

function ShotTick()
{
    local R6RainbowAI SAI;
    local R6Rainbow P;
    local vector vLock, vEye, vHit, vNorm;
    local rotator rAim;
    local int dyaw;
    local Actor aHit;

    if (m_fSub > 0.0)
    {
        PullTick();
        return;
    }
    if (!WorkerOk())
    {
        // The shooter is down once the lock is gone: the next man pulls.
        BeginPull();
        return;
    }
    P = m_Worker;
    SAI = R6RainbowAI(P.Controller);
    if (Now() - m_fStepAt > 25.0)
    {
        Finish("failed:timeout");
        return;
    }
    // An unlocked door has no lock hit points left (m_iCurrentLockHP 0): it still takes one shell, the
    // order's breach, before it counts as broken.
    // The door fell (latch and both hinges gone): the room is open.
    if (D.m_bBroken)
    {
        ShotResult(P);
        if (m_bTrigger)
            SAI.StopFiring();
        m_bTrigger = false;
        L("door_open", "how=fall shots=" $ m_iShots);
        AfterOpen();
        return;
    }
    if (!m_bLockBroken && D.m_iCurrentLockHP <= 0 && m_iShots > 0 && !m_bTrigger && Now() >= m_fNextShot - 0.3)
    {
        ShotResult(P);
        m_bLockBroken = true;
        // A door locked with no lock hit points left (some maps' doors, or one locked late) swings from the hits
        // but keeps its flag: it is unlocked as stock unlocks a lock shot to 0 (R6IORotatingDoor.R6TakeDamage).
        if (D.m_bIsDoorLocked)
            D.UnlockDoor();
        L("lock_broken", "lock_hp_before=" $ m_iLockHP0 @ "lock_hp=" $ D.m_iCurrentLockHP @ "locked=" $ D.m_bIsDoorLocked @ "shots=" $ m_iShots @ "deg=" $ Deg());
        if (m_bToward)
        {
            if (m_bTrigger)
                SAI.StopFiring();
            m_bTrigger = false;
            BeginPull();
            return;
        }
    }
    if (m_bLockBroken && (Deg() >= 30 || !D.m_bIsDoorClosed))
    {
        ShotResult(P);
        if (m_bTrigger)
            SAI.StopFiring();
        m_bTrigger = false;
        L("door_open", "how=push deg=" $ Deg() @ "shots=" $ m_iShots);
        AfterOpen();
        return;
    }
    if (m_bLockBroken && m_iShotsAfter >= 3)
    {
        // Swinging away, but the hits did not push it far: the next man pulls after all.
        if (m_bTrigger)
            SAI.StopFiring();
        m_bTrigger = false;
        BeginPull();
        return;
    }
    vLock = ZoneAim(m_iZoneAim, P.Location);
    rAim = rotator(vLock - P.GetFiringStartPoint());
    SAI.Focus = None;
    SAI.FocalPoint = vLock;
    P.m_rFiringRotation = rAim;
    P.m_u8DesiredPitch = (rAim.Pitch & 65535) / 256;
    P.m_u8DesiredYaw = 0;
    if (m_bTrigger)
    {
        SAI.StopFiring();
        m_bTrigger = false;
        return;
    }
    if (P.EngineWeapon == None || int(P.EngineWeapon.m_eWeaponType) != 3)
    {
        CA.SwitchWhenFree(P, m_iWorkGroup);
        return;
    }
    if (P.m_bWeaponIsSecured || P.m_bChangingWeapon || P.m_bWeaponTransition || P.m_bReloadingWeapon)
        return;
    dyaw = (P.Rotation.Yaw - rAim.Yaw) & 65535;
    if (dyaw > 32768)
        dyaw -= 65536;
    if ((dyaw > 3000 || dyaw < -3000) && m_iShots == 0 && Now() - m_fStepAt < 3.0)
        return;
    // Never a shell on the move (the first went the tick he came in, still walking).
    if (VSize(P.Velocity) > 10.0 && Now() - m_fStepAt < 4.0)
        return;
    if (Now() < m_fNextShot || P.EngineWeapon.IsInState('NormalFire'))
        return;
    if (P.EngineWeapon.NumberOfBulletsLeftInClip() <= 0)
    {
        if (!P.EngineWeapon.HasAmmo())
        {
            // A dry gun: the next carrier goes on; with none the next man pulls a door that is no longer locked, and
            // a lock the shells did not break holds (the pull and the flood would open it for free).
            L("dry", "who=" $ P.Name @ "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(m_iZoneAim) @ "locked=" $ D.m_bIsDoorLocked);
            GunBack(P, "dry");
            if (m_bTrigger)
                SAI.StopFiring();
            m_bTrigger = false;
            if (Carrier(T, G_SHOTGUN, m_iWorkGroup, P) != None)
                RePick();
            else if (!D.m_bIsDoorLocked)
                BeginPull();
            else
                Finish("failed:out_of_ammo");
            return;
        }
        SAI.RainbowReloadWeapon();
        return;
    }
    // 8 shells for the latch (play bug 9's limit).
    if (m_iShots >= 8)
    {
        Finish("failed:lock_held");
        return;
    }
    // Out of the zones' reach (220 uu flat, the door zone rule): no shell from there; back to his spot.
    if (VSize(class'SmartTargetDoorZone'.static.Flat(vLock - P.Location)) > 200.0)
    {
        if (m_fNoLineAt == 0.0)
        {
            m_fNoLineAt = Now();
            L("warn", "out_of_reach dist=" $ int(VSize(class'SmartTargetDoorZone'.static.Flat(vLock - P.Location))));
            SendTo(P, m_vWorkSpot, "worker_reaim");
        }
        else if (Now() - m_fNoLineAt > 8.0)
            Finish("failed:out_of_reach");
        return;
    }
    vEye = P.GetFiringStartPoint();
    aHit = P.Trace(vHit, vNorm, vEye + 2000.0 * vector(rAim), vEye, true);
    // No line to this door's lock (he drifted behind the jamb): no shell into the wall; he goes back
    // to his spot, and after 8 s without a line the order stops.
    if (aHit != D && Pawn(aHit) == None)
    {
        if (m_fNoLineAt == 0.0)
        {
            m_fNoLineAt = Now();
            L("warn", "no_line hit=" $ WhoName(aHit) @ "lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(D, P.Location))
                @ "depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, P.Location)));
            if (m_iShotSpot < 3)
                m_vWorkSpot = ShotSpot(m_iShotSpot + 1);
            SendTo(P, m_vWorkSpot, "worker_reaim");
        }
        else if (Now() - m_fNoLineAt > 8.0)
        {
            // No line, but the lock is gone (this order's shells, the player's own shot, or a door never locked):
            // the next man pulls.
            if (m_bLockBroken || !D.m_bIsDoorLocked)
            {
                L("zone_spot", "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(m_iZoneAim) @ "k=" $ m_iShotSpot @ "line=0 locked=" $ D.m_bIsDoorLocked);
                BeginPull();
            }
            else
                Finish("failed:no_line");
        }
        return;
    }
    if (m_fNoLineAt != 0.0)
    {
        m_fNoLineAt = 0.0;
        Hold(P);
    }
    if (Pawn(aHit) != None)
    {
        // Someone in the line of fire: hold the trigger.
        if (m_fBlockAt == 0.0)
        {
            m_fBlockAt = Now();
            L("warn", "line_blocked by=" $ aHit.Name);
        }
        if (Now() - m_fBlockAt > 4.0)
            Finish("failed:line_blocked");
        return;
    }
    m_fBlockAt = 0.0;
    // The last shell's effect, now that its pellets have landed (the hit points read at a shot are before it).
    ShotResult(P);
    P.EngineWeapon.SetRateOfFire(ROF_Single);
    SAI.StartFiring();
    m_bTrigger = true;
    m_iShots++;
    m_iLockAtShot = D.m_iCurrentLockHP;
    m_iDoorAtShot = D.m_iCurrentHitPoints;
    if (m_bLockBroken)
        m_iShotsAfter++;
    m_fNextShot = Now() + 0.7;
    L("zone_shot", "zone=" $ class'SmartTargetDoorZone'.static.ZoneWord(m_iZoneAim) @ "n=" $ m_iShots @ "gone=" $ ZonesGone());
    L("shoot", "n=" $ m_iShots @ "weapon=" $ P.EngineWeapon.Class.Name @ "hit=" $ WhoName(aHit) @ "on_lock_band=" $ D.HitLock(vHit)
        @ "lock_hp_before=" $ D.m_iCurrentLockHP @ "door_hp=" $ D.m_iCurrentHitPoints @ "deg=" $ Deg() @ "dist=" $ int(VSize(vLock - vEye))
        @ "lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(D, P.Location)) @ "depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, P.Location)));
}

function BeginPull()
{
    local R6Rainbow R;

    R = m_Puller;
    if (R == None || !R.IsAlive())
        R = m_Worker;
    if (R == None || !R.IsAlive())
        R = FrontMember();
    if (R == None)
    {
        Finish("failed:no_puller");
        return;
    }
    m_fSub = Now();
    GunBack(m_Worker, "pull");
    R.PlayDoorAnim(D);
    R.ServerPerformDoorAction(D, 1);
    Status("OpeningDoor", 9);
    L("pull", "who=" $ R.Name @ "deg=" $ Deg() @ "locked=" $ D.m_bIsDoorLocked);
}

function PullTick()
{
    if (Deg() >= 60 || !D.m_bIsDoorClosed || Now() - m_fSub > 4.0)
    {
        L("door_open", "how=pull deg=" $ Deg() @ "shots=" $ m_iShots);
        AfterOpen();
    }
}

function AfterOpen()
{
    if (ThrowBit(m_iMethod) != 0)
        BeginThrow();
    else
        BeginFlood();
}

//-----------------------------------------------------------------------------
// Peek: everyone looks at the gap; threats seen are handed to the member who sees them (the AI's own
// SeePlayer); the look ends when no threat has been seen for 0.75 s (at least 1.2 s), or after 6 s.
//-----------------------------------------------------------------------------

function BeginPeek()
{
    local int i;
    local R6Rainbow R;
    local R6RainbowAI AI;
    local vector M;

    GoStep(S_PEEK);
    Status("Peeking", -1);
    m_fClearSince = Now();
    m_fNextScan = 0.0;
    M = class'SmartTargetDoorKit'.static.GapMid(D, D.Location.Z + 40.0);
    // At an open door the look goes across the room through the doorway's middle.
    if (m_iMethod == M_PEEK_CLEAR_OPEN)
    {
        M = class'SmartTargetDoorKit'.static.SpotAt(D, m_vN, 64.0, 0.0);
        M.Z = D.Location.Z + 40.0;
    }
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        R = T.m_Team[i];
        if (R == None || R.m_bIsPlayer)
            continue;
        AI = R6RainbowAI(R.Controller);
        if (AI != None && AI.Enemy == None)
        {
            AI.Focus = None;
            AI.FocalPoint = M + 200.0 * m_vN;
        }
    }
}

function int SeenIndex(R6Terrorist X)
{
    local int i;

    for (i = 0; i < m_Seen.Length; i++)
        if (m_Seen[i] == X)
            return i;
    return -1;
}

function PeekTick()
{
    local R6Terrorist X;
    local R6Rainbow R;
    local R6RainbowAI AI;
    local int k, i, nKilled;
    local bool bHeld;
    local string sSide;

    if (Now() >= m_fNextScan)
    {
        m_fNextScan = Now() + 0.2;
        foreach CA.m_Player.DynamicActors(class'R6Terrorist', X)
        {
            if (!class'SmartTargetDoorKit'.static.IsThreat(D, m_vN, X))
                continue;
            R = class'SmartTargetDoorKit'.static.SeenBy(T, X);
            if (R == None)
                continue;
            k++;
            if (SeenIndex(X) < 0)
            {
                m_Seen[m_Seen.Length] = X;
                L("contact", "who=" $ X.Name @ "seen_by=" $ R.Name @ "dist=" $ int(VSize(X.Location - R.Location)));
            }
            bHeld = false;
            for (i = 0; i < T.m_iMemberCount; i++)
                if (T.m_Team[i] != None && R6RainbowAI(T.m_Team[i].Controller) != None && R6RainbowAI(T.m_Team[i].Controller).Enemy == X)
                    bHeld = true;
            AI = R6RainbowAI(R.Controller);
            if (!bHeld && AI != None)
                AI.SeePlayer(X);
        }
        m_iMaxContacts = Max(m_iMaxContacts, k);
        if (k > 0)
            m_fClearSince = -1.0;
        else if (m_fClearSince < 0.0)
            m_fClearSince = Now();
    }
    if ((Now() - m_fStepAt >= 1.2 && m_fClearSince >= 0.0 && Now() - m_fClearSince >= 0.75) || Now() - m_fStepAt >= 6.0)
    {
        m_iHostages = class'SmartTargetDoorKit'.static.ScanHostages(T, D, m_vN);
        m_iTraps = class'SmartTargetDoorKit'.static.ScanTraps(D, CA.TrapClasses);
        for (i = 0; i < m_Seen.Length; i++)
            if (m_Seen[i] != None && !m_Seen[i].IsAlive())
                nKilled++;
        m_iMaxContacts = Max(m_iMaxContacts, m_Seen.Length);
        sSide = "";
        if (m_iMethod == M_PEEK_CLEAR_OPEN)
        {
            // Which side of the frame he looked from (the latch side: beside the jamb, out of the leaf's arc).
            sSide = "hinge";
            if (class'SmartTargetDoorKit'.static.Lateral(D, m_Worker.Location) > 64.0)
                sSide = "latch";
            sSide = " side=" $ sSide @ "threats=" $ m_Seen.Length @ "shot=" $ nKilled;
        }
        L("peek", "contacts=" $ m_Seen.Length @ "hostages=" $ m_iHostages @ "traps=" $ m_iTraps @ "killed=" $ nKilled @ "deg=" $ Deg()
            @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStepAt) $ sSide);
        // A check that first sees the trap through the crack: the door is remembered, the team told and held.
        if (m_iTraps > 0 && IsCheck(m_iMethod))
        {
            CA.NoteTrap(D);
            CA.TrapHold(T, m_iTraps);
        }
        else if (m_iTraps > 0)
            CA.Caption(CA.TeamCaptionFor(T, "trap on the door"));
        else if (m_Seen.Length == 0)
            CA.Caption(CA.TeamCaptionFor(T, "door clear"));
        else
            CA.Caption(CA.TeamCaptionFor(T, m_Seen.Length @ "contacts behind the door"));
        if (IsCheck(m_iMethod))
            CA.CheckLine(T, D, "crack", m_Seen.Length, m_iTraps);
        if (IsCheck(m_iMethod) && m_bDoorWasOpen)
            CheckDone();
        else if (m_iMethod == M_PEEK && m_bDoorWasOpen)
            Finish("peeked");
        else if (m_iMethod == M_PEEK || IsCheck(m_iMethod))
        {
            GoStep(S_CLOSE);
            if (!IsCheck(m_iMethod))
                m_iCrackFrom = 0;
            class'SmartTargetDoorKit'.static.Crack(D, float(m_iCrackFrom), 1.0, FrontMember());
            Status("ClosingDoor", 10);
        }
        else
            BeginFlood();
    }
}

function CloseTick()
{
    if (Deg() <= m_iCrackFrom + 1 || Now() - m_fStepAt > 3.0)
    {
        m_bCracked = false;
        L("close", "deg=" $ Deg() @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fStepAt));
        if (IsCheck(m_iMethod))
        {
            log("[Cmd] stack_check_close door=" $ D.Name @ "deg=" $ Deg());
            CheckDone();
        }
        else
            Finish("peeked");
    }
}

//-----------------------------------------------------------------------------
// The grenade after the breach: thrown by its carrier from his spot through the opening.
//-----------------------------------------------------------------------------

function BeginThrow()
{
    local R6EngineWeapon W;
    local rotator rAim;
    local string sBlock;
    local float fSpeed, fAt;

    GoStep(S_THROW);
    // A thrower who died or whom the player took over is replaced by another carrier (audit I1).
    if (m_Thrower == None || !m_Thrower.IsAlive() || m_Thrower.m_bIsPlayer || R6RainbowAI(m_Thrower.Controller) == None)
        m_Thrower = Carrier(T, ThrowBit(m_iMethod), m_iThrowGroup);
    if (m_Thrower != None)
        W = m_Thrower.GetWeaponInGroup(m_iThrowGroup);
    if (m_Thrower == None || W == None || !W.HasAmmo())
    {
        L("throw", "failed=no_grenade grenade=" $ m_sGrenade);
        BeginFlood();
        return;
    }
    rAim = class'SmartTargetDoorKit'.static.AimThrow(m_Thrower, W, D, m_vN, 0, sBlock, fSpeed, fAt);
    if (sBlock == "no_ai")
    {
        L("throw", "failed=no_ai grenade=" $ m_sGrenade);
        BeginFlood();
        return;
    }
    if (sBlock != "" && Left(sBlock, 5) != "pawn:")
    {
        // Round the frame is blocked: straight in along the door's normal.
        L("throw_aim", "blocked_by=" $ sBlock @ "at_depth=" $ int(fAt) @ "next=straight");
        rAim = class'SmartTargetDoorKit'.static.AimThrow(m_Thrower, W, D, m_vN, 1, sBlock, fSpeed, fAt);
    }
    if (sBlock != "" && Left(sBlock, 5) != "pawn:")
    {
        // Never a grenade into our own wall: the team goes in without it.
        L("throw", "failed=arc_blocked blocked_by=" $ sBlock @ "at_depth=" $ int(fAt) @ "grenade=" $ m_sGrenade);
        BeginFlood();
        return;
    }
    if (Left(sBlock, 5) == "pawn:" && m_fPawnWaitAt == 0.0)
    {
        m_fPawnWaitAt = Now();
        L("throw_wait", "blocked_by=" $ sBlock);
        m_iStep = S_THROW;
        m_Grenade = None;
        m_fThrowAt = -1.0;
        return;
    }
    m_Grenade = class'SmartTargetDoorKit'.static.SpawnThrow(m_Thrower, W, rAim, fSpeed);
    if (m_Grenade == None)
    {
        L("throw", "failed=spawn grenade=" $ m_sGrenade);
        BeginFlood();
        return;
    }
    if (!W.HasAmmo())
        T.UpdateTeamGrenadeStatus();
    m_fThrowAt = Now();
    m_vGrenadeLast = m_Grenade.Location;
    m_fFuse = m_Grenade.m_fExplosionDelay;
    if (m_fFuse <= 0.0)
        m_fFuse = 2.0;
    if (m_sGrenade == "Gas")
        Status("Gas", 14);
    else
        Status("Flash", 14);
    L("throw", "grenade=" $ m_sGrenade @ "thrower=" $ m_Thrower.Name @ "arc=" $ sBlock @ "arc_at_depth=" $ int(fAt)
        @ "from_lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(D, m_Thrower.Location)) @ "from_depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, m_Thrower.Location))
        @ "fuse=" $ class'SmartTargetDoorKit'.static.Secs(m_fFuse));
}

function ThrowTick()
{

    if (m_fThrowAt < 0.0)
    {
        // Waiting for a pawn to clear the line (1.5 s), then thrown anyway.
        if (Now() - m_fPawnWaitAt >= 1.5)
            BeginThrow();
        return;
    }
    if (m_Grenade != None && !m_Grenade.bDeleteMe)
        m_vGrenadeLast = m_Grenade.Location;
    if (Now() - m_fThrowAt >= m_fFuse + 0.1 || m_Grenade == None || m_Grenade.bDeleteMe)
    {
        L("bang", "grenade=" $ m_sGrenade @ "in_room=" $ (class'SmartTargetDoorKit'.static.Depth(D, m_vN, m_vGrenadeLast) > 16.0)
            @ "at_depth=" $ int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, m_vGrenadeLast))
            @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fThrowAt));
        BeginFlood();
    }
}

//-----------------------------------------------------------------------------
// On My Grenade: the team waits at the door (cracked 45 deg when shut) for the player's grenade; on its bang
// the team floods.
//-----------------------------------------------------------------------------

function Pawn PlayerPawn()
{
    return CA.m_Player.Pawn;
}

function bool IsPlayerGrenade(R6Grenade G)
{
    return G != None && !G.bDeleteMe && G.Instigator == PlayerPawn() && InStr(string(G.Class.Name), "Breach") < 0;
}

function bool Known(R6Grenade G)
{
    local int i;

    for (i = 0; i < m_Known.Length; i++)
        if (m_Known[i] == G)
            return true;
    return false;
}

function Arm()
{
    local R6Grenade G;

    GoStep(S_GRENADE);
    m_Grenade = None;
    foreach CA.m_Player.DynamicActors(class'R6Grenade', G)
        if (IsPlayerGrenade(G))
            m_Known[m_Known.Length] = G;
    Status("Waiting", 1);
    L("armed", "deg=" $ Deg() @ "known=" $ m_Known.Length);
    CA.Caption(CA.TeamCaptionFor(T, "on your grenade"));
}

function GrenadeTick()
{
    local R6Grenade G;

    if (m_Grenade == None)
    {
        foreach CA.m_Player.DynamicActors(class'R6Grenade', G)
        {
            if (!IsPlayerGrenade(G) || Known(G))
                continue;
            m_Grenade = G;
            m_fThrowAt = Now();
            m_fFuse = G.m_fExplosionDelay;
            if (m_fFuse <= 0.0)
                m_fFuse = 2.0;
            L("player_grenade", "grenade=" $ G.Class.Name @ "fuse=" $ class'SmartTargetDoorKit'.static.Secs(m_fFuse));
            break;
        }
        if (m_Grenade == None && Now() - m_fStepAt > 60.0)
            Finish("held:no_grenade");
        return;
    }
    if (Now() - m_fThrowAt >= m_fFuse + 0.1 || m_Grenade.bDeleteMe)
    {
        L("bang", "grenade=" $ m_Grenade.Class.Name @ "secs=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fThrowAt));
        BeginFlood();
    }
}

//-----------------------------------------------------------------------------
// Flood: the door swung fully open (unless broken or open) and the team given the stock Clear; then
// watched until the team is in (or 15 s).
//-----------------------------------------------------------------------------

function BeginFlood()
{
    local R6CircumstantialActionQuery Q;
    local Actor Old;
    local R6Rainbow Front;

    GoStep(S_FLOOD);
    m_fFloodAt = Now();
    GunBack(m_Worker, "flood");
    m_fDoorwayAt = Now() + 1.5;
    Front = FrontMember();
    // An open door is not locked: the stock Clear would stop to pick it first.
    if (D.m_bIsDoorLocked && DoorIsOpen())
    {
        D.UnlockDoor();
        L("unlock", "open_door=1 deg=" $ Deg());
    }
    if (D.m_bIsDoorClosed && !D.m_bBroken)
        D.OpenDoor(Front, D.default.RotationRate.Yaw * 2);
    Q = CA.m_Player.m_CurrentCircumstantialAction;
    if (Q == None)
    {
        Finish("failed:no_query");
        return;
    }
    Old = Q.aQueryTarget;
    Q.aQueryTarget = D;
    T.TeamActionRequestFromRoseDesVents(Q, int(D.eDoorCircumstantialAction.CA_Clear), -1);
    Q.aQueryTarget = Old;
    L("flood", "deg=" $ Deg() @ "broken=" $ D.m_bBroken @ "order=Clear front=" $ WhoName(Front) @ TeamState());
}

// The player in the stock Clear's way.
function bool PlayerInDoorway()
{
    return class'SmartTargetDoorKit'.static.InDoorway(CA.m_Player.Pawn, D, m_vN);
}

function EntryTick()
{
    local int i, nIn, nAlive;
    local R6Rainbow R;

    for (i = 0; i < T.m_iMemberCount; i++)
    {
        R = T.m_Team[i];
        if (R == None || R.m_bIsPlayer || !R.IsAlive())
            continue;
        nAlive++;
        if (class'SmartTargetDoorKit'.static.Depth(D, m_vN, R.Location) > 48.0)
        {
            nIn++;
            if (m_fFirstInAt <= 0.0)
            {
                m_fFirstInAt = Now();
                m_sFirstIn = string(R.Name);
                L("entry", "first=" $ R.Name @ "after_flood=" $ class'SmartTargetDoorKit'.static.Secs(Now() - m_fFloodAt));
            }
        }
    }
    m_iMaxIn = Max(m_iMaxIn, nIn);
    // The player in the doorway (option 1): nobody through yet and he stands in the stock Clear's
    // way; the team says so while the stock Clear still waits (its team action; it gives up after about 10 s and
    // the team holds, then stepping aside no longer helps). The order goes on.
    if (m_iMaxIn == 0 && T.m_iTeamAction != 0 && Now() >= m_fDoorwayAt && PlayerInDoorway())
    {
        m_fDoorwayAt = Now() + 4.0;
        CA.DoorwayBlocked(T, D, int(class'SmartTargetDoorKit'.static.Depth(D, m_vN, CA.m_Player.Pawn.Location)),
            int(class'SmartTargetDoorKit'.static.Lateral(D, CA.m_Player.Pawn.Location)), Now() - m_fFloodAt);
    }
    if ((nAlive > 0 && nIn == nAlive) || Now() - m_fStepAt > 15.0)
    {
        if (m_iMaxIn > 0)
            Finish("entered");
        else
            Finish("flood_no_entry");
    }
}

//-----------------------------------------------------------------------------
// Self-test: rows for synthetic cases, logged once at install (game_breach.rs).
//-----------------------------------------------------------------------------

static function string GateCell(int m, int iGear, bool bOpen, bool bWindow)
{
    local string s;

    s = GateBits(m, iGear, bOpen, bWindow);
    if (s == "")
        s = "ok";
    return m $ "=" $ s;
}

static function string GateRange(int iFrom, int iTo, int iGear, bool bOpen, bool bWindow)
{
    local int m;
    local string s;

    for (m = iFrom; m <= iTo; m++)
    {
        if (s != "")
            s = s $ " ";
        s = s $ GateCell(m, iGear, bOpen, bWindow);
    }
    return s;
}

static function string SpotRow(int iKind, bool bToward)
{
    local float fLat, fDepth;

    class'SmartTargetDoorKit'.static.WorkSpotRel(iKind, bToward, fLat, fDepth);
    return int(fLat) @ int(fDepth);
}

static function SelfTest()
{
    local int m;
    local string s;

    for (m = 0; m < MethodCount(); m++)
    {
        if (s != "")
            s = s $ " ";
        s = s $ m $ "=" $ MethodKey(m) $ ":" $ MethodLabel(m);
    }
    log("[SmartTarget] breach-test methods:" @ s);
    log("[SmartTarget] breach-test gate gear=0 closed:" @ GateRange(0, 9, 0, false, false));
    log("[SmartTarget] breach-test gate gear=16 closed:" @ GateRange(0, 3, G_CHARGE, false, false));
    log("[SmartTarget] breach-test gate gear=36 closed:" @ GateRange(4, 5, G_SHOTGUN | G_FLASH, false, false));
    log("[SmartTarget] breach-test gate gear=511 open:" @ GateCell(0, 511, true, false) @ GateCell(4, 511, true, false)
        @ GateRange(6, 9, 511, true, false));
    log("[SmartTarget] breach-test gate window:" @ GateCell(0, 255, false, true) @ GateCell(9, 255, false, true));
    log("[SmartTarget] breach-test spot opener:" @ SpotRow(0, false));
    log("[SmartTarget] breach-test spot shooter:" @ SpotRow(1, false));
    log("[SmartTarget] breach-test spot thrower away:" @ SpotRow(2, false));
    log("[SmartTarget] breach-test spot thrower toward:" @ SpotRow(2, true));
    log("[SmartTarget] breach-test spot hold:" @ SpotRow(3, false));
    log("[SmartTarget] breach-test key BreachGasClear=" $ MethodByKey("BreachGasClear") @ "Nope=" $ MethodByKey("Nope"));
    log("[SmartTarget] breach-test gate peek-open: closed=" $ GateBits(M_PEEK_CLEAR_OPEN, 0, false, false)
        @ "open=" $ GateBits(M_PEEK_CLEAR_OPEN, 0, true, false) @ "window=" $ GateBits(M_PEEK_CLEAR_OPEN, 0, true, true));
    log("[SmartTarget] breach-test gate ease-clear: closed=" $ GateBits(M_EASE_CLEAR, 0, false, false)
        @ "open=" $ GateBits(M_EASE_CLEAR, 0, true, false) @ "window=" $ GateBits(M_EASE_CLEAR, 0, false, true));
}

defaultproperties
{
    m_fDoorwaySecs=15.0
}
