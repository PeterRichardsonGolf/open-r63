//=============================================================================
// SmartTargetBreachTest: test scaffolding for the breach orders' headless tests (game_breach.rs). Nothing
// in a normal game calls it.
//   CmdBreachSetup_EX   face the nearest closed door (CmdFaceDoor_EX), then stand aside, back from it on
//                       the hinge side, out of every worker's way; the console orders then use that door
//   CmdBreachSetupToward_EX  the same at the nearest closed door that swings toward the player's side
//   CmdBreachZulu_EX    the next console breach order goes on Zulu
//   CmdKitCharge_EX     the first AI member of the player's team gets a breaching charge
//   CmdKitFlash_EX      the second gets a flashbang;  CmdKitGas_EX: the second gets tear gas
//   CmdKitShotgun_EX    the first: press 1 puts his pistol out, press 2 swaps his primary for a pump shotgun (his
//                       pistol out again first when the stock AI re-armed him with the primary in between)
//   CmdPlayerThrow_EX   a flashbang from the player's eye through the test door's gap (On My Grenade)
//   CmdLockDoor_EX      locks the test door
//   CmdKitStrip_EX      takes every gadget (groups 3 and 4) and every shotgun from the player's team
//   CmdKitStripCharges_EX  takes only the breach charges from the player's team (grenades stay)
//   CmdPlayerOnNode_EX  puts the player on the test door's approach node (in the charge's walk and its blast)
//   CmdPlayerAside_EX   stands the player aside again (back from the door on the hinge side)
//   CmdBreachOpenDoor_EX / CmdBreachCloseDoor_EX  swing the test door to 60 deg / shut (someone else did it)
//   CmdBreachOpenWide_EX  swings the test door fully open (an open door, for Close)
//   CmdBreachFreeze_EX  arms: the next order's approach step never runs (its watchdog must end it)
//   CmdLockDoorHard_EX  locks the test door with a lock no shotgun takes (its door zone parts removed)
//   CmdKitAA12_EX       as CmdKitShotgun_EX with SupplyDrop's AA-12 (aa12_d, buckshot): press twice
//   CmdBreachCloseOrder_EX  the Close order at the test door (the door orders' shared path)
//   CmdBreachTrap_EX    a Terrorism door trap on the test door (when the mod is installed)
//   CmdBreachTeamUp_EX  the AI members put behind the player, on his side of the test door
//   CmdBreachStockClear_EX  the stock Clear at the test door (the door orders' shared path)
//   CmdBreachKillWorker_EX  arms: the running order's worker dies once its grenade step begins
//   CmdBreachKillFront_EX  the AI member nearest the test door dies now (a stacked team's front man)
//   CmdBreachZuluOnPlace_EX arms: the Zulu go code is given 2 s into the charge placement
//   CmdBreachGoWatch_EX arms: logs whether the team's go code reads Zulu during a non-Zulu charge placement
//   CmdBreachSetterStay_EX arms: once the charge is set, the setter is put 57 uu from it (in its blast)
//   CmdBreachProbe_EX   logs the status line drawn, the player's health and every AI member's state
//   CmdPossessOnDraw_EX / CmdPossessOnShot_EX / CmdPossessOnBack_EX  arm: the player takes over the running order's
//                       shotgun worker (the stock SwapPlayerControlWithTeamMate) as he changes to (or holds) the
//                       item-slot gun before his first shell, right after his first shell, or while he puts it away
//   CmdOverlapSwitch_EX three presses, the chain that empties the first AI member's hands: his item-slot gun drawn;
//                       his group set back to the primary's and the switch to the gun's group; the re-arm to his
//                       primary (see OverlapSwitch)
//   CmdPossessFirstAi_EX  the player takes over the first AI member
//   CmdPossessOnChain_EX  arm: the chain on the running order's worker once his gun is up, then the player takes over
//   CmdEmptyHands_EX    the player's hands emptied as an overlapped change's end empties them, then his own weapon
//                       key 2 (R6PlayerController.SwitchWeapon, the pack log's "Accessed None")
//=============================================================================
class SmartTargetBreachTest extends Object abstract;

var bool m_bKitPistolOut;   // CmdKitShotgun_EX: press 1 put the member's pistol out
var int m_iOverlap;         // CmdOverlapSwitch_EX: the step pressed last
var float m_fChainAt;       // CmdPossessOnChain_EX: when the chain's next step is due
var R6Rainbow m_ChainPawn;  // CmdPossessOnChain_EX: the worker the chain runs on

static function R6Rainbow AiMember(SmartTargetCA CA, int k)
{
    local R6RainbowTeam T;
    local int i, n;

    T = CA.m_Player.m_TeamManager;
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None || T.m_Team[i].m_bIsPlayer || !T.m_Team[i].IsAlive())
            continue;
        if (n == k)
            return T.m_Team[i];
        n++;
    }
    if (k > 0)
        return AiMember(CA, k - 1);
    return None;
}

// iWant: -1 the nearest closed door; 1 the nearest that swings toward the side the player starts on.
static function Setup(SmartTargetCA CA, optional int iWant)
{
    local R6IORotatingDoor D, Best;
    local float f, fBest;
    local vector n, vAt, vSpot;
    local rotator R;
    local bool bOk;
    local int i;
    local R6Door Near;

    vAt = CA.m_Player.m_pawn.Location;
    fBest = 1000000.0;
    foreach CA.m_Player.DynamicActors(class'R6IORotatingDoor', D)
    {
        if (D.m_bTreatDoorAsWindow || !D.m_bIsDoorClosed || D.m_DoorActorA == None || D.m_DoorActorB == None)
            continue;
        if (iWant == 1 && !class'SmartTargetDoorKit'.static.SwingsToward(D, class'SmartTargetDoorKit'.static.IntoRoom(D, vAt)))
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
        log("[BreachTest] setup: no door");
        return;
    }
    // In front of it on the near side, looking through it (as CmdFaceDoor_EX does for the nearest door).
    Near = Best.m_DoorActorA;
    if (VSize(Best.m_DoorActorB.Location - vAt) < VSize(Best.m_DoorActorA.Location - vAt))
        Near = Best.m_DoorActorB;
    CA.m_Player.m_pawn.SetLocation(Near.Location);
    vAt = CA.m_Player.m_pawn.Location;
    CA.m_BreachTestDoor = Best;
    n = class'SmartTargetDoorKit'.static.IntoRoom(Best, vAt);
    for (i = 0; i < 3 && !bOk; i++)
    {
        if (i == 0) vSpot = class'SmartTargetDoorKit'.static.SpotAt(Best, n, -110.0, -150.0);
        else if (i == 1) vSpot = class'SmartTargetDoorKit'.static.SpotAt(Best, n, -60.0, -230.0);
        else vSpot = class'SmartTargetDoorKit'.static.SpotAt(Best, n, 64.0, -300.0);
        vSpot.Z = vAt.Z;
        if (CA.m_Player.FastTrace(vSpot, vAt))
            bOk = CA.m_Player.m_pawn.SetLocation(vSpot);
    }
    // On My Grenade needs a grenade on the player.
    if (!class'SmartTargetBreach'.static.HasGrenade(CA.m_Player.m_pawn))
    {
        if (CA.m_Player.m_pawn.m_WeaponsCarried[3] != None)
        {
            CA.m_Player.m_pawn.m_WeaponsCarried[3].Destroy();
            CA.m_Player.m_pawn.m_WeaponsCarried[3] = None;
        }
        CA.m_Player.m_pawn.ServerGivesWeaponToClient("R6Weapons.R6FlashBangGadget", 4);
    }
    R = rotator(class'SmartTargetDoorKit'.static.SpotAt(Best, n, 64.0, 0.0) - CA.m_Player.m_pawn.Location);
    R.Pitch = 0;
    CA.m_Player.SetRotation(R);
    CA.m_Player.ClientSetRotation(R);
    log("[BreachTest] setup door=" $ Best.Name @ "aside=" $ bOk @ "swing=" $ class'SmartTargetDoorKit'.static.SwingWord(class'SmartTargetDoorKit'.static.SwingsToward(Best, n))
        @ "locked=" $ Best.m_bIsDoorLocked @ "lat=" $ int(class'SmartTargetDoorKit'.static.Lateral(Best, CA.m_Player.m_pawn.Location))
        @ "depth=" $ int(class'SmartTargetDoorKit'.static.Depth(Best, n, CA.m_Player.m_pawn.Location)) @ "members=" $ CA.m_Player.m_TeamManager.m_iMemberCount
        @ "player_grenade=" $ class'SmartTargetBreach'.static.HasGrenade(CA.m_Player.m_pawn));
}

static function GiveGadget(SmartTargetCA CA, int k, string sClass)
{
    local R6Rainbow R;
    local int g;

    R = AiMember(CA, k);
    if (R == None)
    {
        log("[BreachTest] kit: no member" @ k);
        return;
    }
    for (g = 2; g < 4; g++)
    {
        if (R.m_WeaponsCarried[g] != None)
        {
            R.m_WeaponsCarried[g].Destroy();
            R.m_WeaponsCarried[g] = None;
        }
    }
    R.ServerGivesWeaponToClient(sClass, 4);
    CA.m_Player.m_TeamManager.UpdateTeamGrenadeStatus();
    for (g = 2; g < 4; g++)
        if (R.m_WeaponsCarried[g] != None)
            log("[BreachTest] kit given:" @ R.Name @ "group" @ (g + 1) @ R.m_WeaponsCarried[g].Class @ "ammo" @ R.m_WeaponsCarried[g].HasAmmo());
}

static function Strip(SmartTargetCA CA, optional bool bChargesOnly)
{
    local R6RainbowTeam T;
    local int i, g, n;

    T = CA.m_Player.m_TeamManager;
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] == None || T.m_Team[i].m_bIsPlayer)
            continue;
        for (g = 2; g < 4; g++)
        {
            if (T.m_Team[i].m_WeaponsCarried[g] != None
                && (!bChargesOnly || T.m_Team[i].m_WeaponsCarried[g].IsA('R6BreachingChargeGadget')))
            {
                log("[BreachTest] strip:" @ T.m_Team[i].Name @ "group" @ (g + 1) @ T.m_Team[i].m_WeaponsCarried[g].Class);
                T.m_Team[i].m_WeaponsCarried[g].Destroy();
                T.m_Team[i].m_WeaponsCarried[g] = None;
                n++;
            }
        }
    }
    T.UpdateTeamGrenadeStatus();
    log("[BreachTest] stripped" @ n);
}

static function KitShotgun(SmartTargetCA CA, optional string sClass)
{
    local R6Rainbow P;
    local R6RainbowAI AI;
    local R6AbstractWeapon Old;

    P = AiMember(CA, 0);
    if (P == None)
        return;
    AI = R6RainbowAI(P.Controller);
    if (P.m_WeaponsCarried[0] != None && int(P.m_WeaponsCarried[0].m_eWeaponType) == 3)
    {
        log("[BreachTest] kit shotgun: already" @ P.m_WeaponsCarried[0].Class);
        return;
    }
    if (P.m_iCurrentWeapon != 2)
    {
        AI.SwitchWeapon(2);
        log("[BreachTest] kit shotgun: pistol out" @ P.Name);
        // Press 2: the stock AI puts the primary back in hand whenever FollowLeader starts over (its Begin calls
        // EnsureRainbowIsArmed), e.g. after a bump on the walk to the player. SwitchWeapon sets the hand at once,
        // so the swap goes on with the pistol out again.
        if (!default.m_bKitPistolOut || P.m_iCurrentWeapon != 2)
        {
            default.m_bKitPistolOut = true;
            return;
        }
        log("[BreachTest] kit shotgun: re-armed by the AI, pistol out again" @ P.Name);
    }
    default.m_bKitPistolOut = false;
    Old = R6AbstractWeapon(P.m_WeaponsCarried[0]);
    P.m_WeaponsCarried[0] = None;
    if (Old != None)
        Old.Destroy();
    if (sClass == "")
        sClass = "R63rdWeapons.BuckShotgunM1";
    P.ServerGivesWeaponToClient(sClass, 1, "", "");
    AI.SwitchWeapon(1);
    log("[BreachTest] kit shotgun: given" @ P.Name @ P.m_WeaponsCarried[0]);
}

static function PlayerThrow(SmartTargetCA CA)
{
    local class<R6Grenade> C;
    local R6Grenade G;
    local R6IORotatingDoor D;
    local vector vEye, M, n;

    D = CA.BreachDoor();
    if (D == None)
        return;
    C = class<R6Grenade>(DynamicLoadObject("R6Weapons.R6FlashBang", class'Class'));
    vEye = CA.m_Player.m_pawn.Location + CA.m_Player.m_pawn.EyePosition();
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, vEye);
    M = class'SmartTargetDoorKit'.static.GapMid(D, vEye.Z) + 300.0 * n;
    G = CA.m_Player.Spawn(C, CA.m_Player.m_pawn, , vEye + 30.0 * Normal(M - vEye), rotator(M - vEye));
    if (G != None)
    {
        G.Instigator = CA.m_Player.m_pawn;
        G.SetSpeed(900.0);
    }
    log("[BreachTest] player throw" @ G);
}

static function LockDoor(SmartTargetCA CA)
{
    local R6IORotatingDoor D;

    D = CA.BreachDoor();
    if (D == None)
        return;
    D.m_bIsDoorLocked = true;
    D.m_fUnlockBaseTime = 6.0;
    // A map's locked door starts with its full lock (ResetOriginalData); this one is locked late.
    // A door whose lock has no hit points (some maps' doors) gets the class default, so the shots have a lock to take.
    D.m_iCurrentLockHP = Max(D.m_iLockHP, D.default.m_iLockHP);
    D.SetDoorState(D.m_bIsDoorClosed);
    log("[BreachTest] locked" @ D.Name @ "lock_hp" @ D.m_iCurrentLockHP @ "lock_max" @ D.m_iLockHP @ "class_default" @ D.default.m_iLockHP);
}

static function vector AsideSpot(SmartTargetCA CA, R6IORotatingDoor D, float fLat, float fDepth)
{
    local vector n, v;

    n = class'SmartTargetDoorKit'.static.IntoRoom(D, CA.m_Player.m_pawn.Location);
    v = class'SmartTargetDoorKit'.static.SpotAt(D, n, fLat, fDepth);
    v.Z = CA.m_Player.m_pawn.Location.Z;
    return v;
}

static function PlayerOnNode(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local R6Door Near;
    local vector vAt;

    D = CA.BreachDoor();
    if (D == None)
        return;
    vAt = CA.m_Player.m_pawn.Location;
    Near = D.m_DoorActorA;
    if (VSize(D.m_DoorActorB.Location - vAt) < VSize(D.m_DoorActorA.Location - vAt))
        Near = D.m_DoorActorB;
    CA.m_Player.m_pawn.SetLocation(Near.Location);
    log("[BreachTest] player on node" @ Near.Name @ "dist_to_center=" $ int(VSize(CA.m_Player.m_pawn.Location - D.m_vVisibleCenter)));
}

static function PlayerAside(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local bool bOk;

    D = CA.BreachDoor();
    if (D == None)
        return;
    bOk = CA.m_Player.m_pawn.SetLocation(AsideSpot(CA, D, -110.0, -150.0));
    if (!bOk)
        bOk = CA.m_Player.m_pawn.SetLocation(AsideSpot(CA, D, -60.0, -230.0));
    log("[BreachTest] player aside=" $ bOk @ "dist_to_center=" $ int(VSize(CA.m_Player.m_pawn.Location - D.m_vVisibleCenter)));
}

static function SwingDoor(SmartTargetCA CA, float fDeg)
{
    local R6IORotatingDoor D;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    class'SmartTargetDoorKit'.static.Crack(D, fDeg, 1.0, None);
    log("[BreachTest] door" @ D.Name @ "to" @ int(fDeg) @ "deg");
}

// While armed (CA.BreachTick calls it): the worker of the player's team's order dies as its grenade step
// begins, or the Zulu go code is given 2 s into the charge placement.
static function Tick(SmartTargetCA CA)
{
    local SmartTargetBreach B;
    local R6Rainbow R;

    B = CA.m_Breach[CA.TeamSlot(CA.m_Player.m_TeamManager)];
    // The chain's later steps go on whether the order still runs or not.
    if (CA.m_iBreachTestPossess == 4 && default.m_ChainPawn != None)
    {
        Chain(CA, B, default.m_ChainPawn);
        return;
    }
    if (B == None || !B.Active())
        return;
    if (CA.m_iBreachTestKill == 1 && B.m_iStep == 8 && B.m_Worker != None && B.m_Worker.IsAlive())
    {
        CA.m_iBreachTestKill = 0;
        R = B.m_Worker;
        R.ServerForceKillResult(4);
        R.R6TakeDamage(8000, 8000, R, R.Location, vect(0,0,0), 0);
        R.ServerForceKillResult(0);
        log("[BreachTest] killed worker" @ R.Name @ "alive=" $ R.IsAlive());
    }
    if (CA.m_iBreachTestGo != 0 && B.m_iStep == 4)
    {
        if (CA.m_iBreachTestGo == 1)
        {
            CA.m_iBreachTestGo = 2;
            log("[BreachTest] gocode watch on zulu_order=" $ B.m_bZulu);
        }
        if (CA.m_iBreachTestGo == 2 && !B.m_bZulu && B.T.m_eGoCode == GOCODE_Zulu)
        {
            CA.m_iBreachTestGo = 3;
            log("[BreachTest] gocode Zulu during a non-Zulu placement");
        }
    }
    if (CA.m_iBreachTestPossess != 0 && B.m_Worker != None && B.m_Worker.IsAlive() && !B.m_Worker.m_bIsPlayer)
        PossessWorker(CA, B);
    if (CA.m_iBreachTestStay == 1 && B.m_iStep == 5 && B.m_Worker != None && B.m_Worker.IsAlive())
    {
        CA.m_iBreachTestStay = 0;
        StaySetter(B);
    }
    if (CA.m_iBreachTestZulu == 1 && B.m_iStep == 4 && CA.m_Player.Level.TimeSeconds - B.m_fStepAt > 2.0)
    {
        CA.m_iBreachTestZulu = 0;
        log("[BreachTest] zulu during placement");
        CA.m_Player.GoCodeZulu();
    }
}

// The armed moment of CmdPossessOn*_EX: the player takes over the worker (missing a weapon
// after switching operators).
static function PossessWorker(SmartTargetCA CA, SmartTargetBreach B)
{
    local R6Rainbow R;
    local R6RainbowTeam T;
    local bool bGo;
    local int i, k;

    R = B.m_Worker;
    switch (CA.m_iBreachTestPossess)
    {
        // The first tick he is changing to the item-slot gun, or holds it, before his first shell.
        case 1: bGo = B.m_iShots == 0 && ((R.PendingWeapon != None && R.PendingWeapon.m_InventoryGroup >= 3)
            || (R.EngineWeapon != None && R.EngineWeapon.m_InventoryGroup >= 3)); break;
        case 2: bGo = B.m_iShots >= 1; break;
        case 3: bGo = B.m_iShots >= 1 && R.m_bChangingWeapon && R.PendingWeapon != None && R.PendingWeapon.m_InventoryGroup < 3; break;
        case 4: Chain(CA, B, R); return;
    }
    if (!bGo)
        return;
    T = CA.m_Player.m_TeamManager;
    k = -1;
    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] == R)
            k = i;
    log("[BreachTest] possess mode=" $ CA.m_iBreachTestPossess @ "who=" $ R.Name @ "index=" $ k @ "shots=" $ B.m_iShots @ "cur=" $ R.m_iCurrentWeapon
        @ "changing=" $ R.m_bChangingWeapon @ "transition=" $ R.m_bWeaponTransition @ "engine=" $ R.EngineWeapon @ "pending=" $ R.PendingWeapon);
    CA.m_iBreachTestPossess = 0;
    if (k > 0)
        T.SwapPlayerControlWithTeamMate(k);
}

static function string WeaponState(R6Rainbow R)
{
    return "who=" $ R.Name @ "cur=" $ R.m_iCurrentWeapon @ "changing=" $ R.m_bChangingWeapon @ "transition=" $ R.m_bWeaponTransition
        @ "engine=" $ R.EngineWeapon @ "pending=" $ R.PendingWeapon;
}

// The chain that empties a member's hands (play bug 2026-12-05), one press per step on the first AI member:
// 1) he changes to his item-slot gun; 2) his group goes back to his primary's while the gun stays in his hands (the
// state the pack AI's re-arm left the shooter in: ECT run, "possess mode=2 ... cur=1 ... engine=SmartTargetBreachGun"),
// and the order's switch to the gun's group comes (R6RainbowAI.SwitchWeapon: the gun is already in hand, so no pending
// weapon, and the change's end empties his hands); 3) the pack AI's re-arm to the primary (EnsureRainbowIsArmed): with
// empty hands that change never ends.
// CmdPossessOnChain_EX: on the running order's worker once his gun is up: step 2, his hands emptied as the end of an
// overlapped change empties them (see OverlapSwitch: in a live scene the next switch usually lands before that end);
// step 3, 1.5 s later, the pack AI's re-arm to the primary through the stock R6RainbowAI.SwitchWeapon, which with
// empty hands starts a change that never ends; 1.5 s later the player takes him over.
static function Chain(SmartTargetCA CA, SmartTargetBreach B, R6Rainbow R)
{
    local R6RainbowAI AI;
    local float fNow;
    local int g;

    AI = R6RainbowAI(R.Controller);
    fNow = CA.m_Player.Level.TimeSeconds;
    if (default.m_fChainAt == 0.0)
    {
        if (R.m_bChangingWeapon || R.EngineWeapon == None || R.EngineWeapon.m_InventoryGroup < 3)
            return;
        g = R.EngineWeapon.m_InventoryGroup;
        default.m_ChainPawn = R;
        log("[BreachTest] chain step=2 before" @ WeaponState(R));
        // The end of a change that had nothing pending (R6Rainbow.ChangingWeaponEnd: EngineWeapon = PendingWeapon,
        // PendingWeapon = none), as the overlap leaves it: his hands are empty.
        R.PendingWeapon = None;
        R.EngineWeapon = None;
        R.m_bChangingWeapon = false;
        log("[BreachTest] chain step=2 after" @ WeaponState(R));
        default.m_fChainAt = fNow + 1.5;
        return;
    }
    if (default.m_fChainAt > 0.0 && fNow >= default.m_fChainAt && default.m_iOverlap == 0)
    {
        default.m_iOverlap = 3;
        log("[BreachTest] chain step=3 before" @ WeaponState(R));
        AI.SwitchWeapon(1);
        log("[BreachTest] chain step=3 after" @ WeaponState(R));
        default.m_fChainAt = fNow + 1.5;
        return;
    }
    if (default.m_iOverlap == 3 && fNow >= default.m_fChainAt)
    {
        CA.m_iBreachTestPossess = 0;
        default.m_ChainPawn = None;
        PossessFirstAi(CA);
    }
}

static function EmptyHands(SmartTargetCA CA)
{
    local R6Rainbow R;

    R = CA.m_Player.m_pawn;
    if (R == None)
        return;
    log("[BreachTest] empty hands before" @ WeaponState(R));
    R.PendingWeapon = None;
    R.EngineWeapon = None;
    CA.m_Player.SwitchWeapon(2);
    log("[BreachTest] empty hands after" @ WeaponState(R));
}

static function OverlapSwitch(SmartTargetCA CA)
{
    local R6Rainbow R;
    local R6RainbowAI AI;
    local int g;

    R = AiMember(CA, 0);
    if (R == None)
        return;
    AI = R6RainbowAI(R.Controller);
    g = 4;
    if (R.GetWeaponInGroup(4) == None || int(R.GetWeaponInGroup(4).m_eWeaponType) != 3)
        g = 3;
    default.m_iOverlap = default.m_iOverlap + 1;
    log("[BreachTest] overlap step=" $ default.m_iOverlap @ "before" @ WeaponState(R));
    switch (default.m_iOverlap)
    {
        case 1: AI.SwitchWeapon(g); break;
        case 2: R.m_iCurrentWeapon = 1; AI.SwitchWeapon(g); break;
        default: AI.SwitchWeapon(1);
    }
    log("[BreachTest] overlap step=" $ default.m_iOverlap @ "after" @ WeaponState(R));
}

static function PossessFirstAi(SmartTargetCA CA)
{
    local R6Rainbow R;
    local R6RainbowTeam T;
    local int i, k;

    R = AiMember(CA, 0);
    if (R == None)
        return;
    T = CA.m_Player.m_TeamManager;
    k = -1;
    for (i = 0; i < T.m_iMemberCount; i++)
        if (T.m_Team[i] == R)
            k = i;
    log("[BreachTest] possess first_ai index=" $ k @ WeaponState(R));
    if (k > 0)
        T.SwapPlayerControlWithTeamMate(k);
}

static function StaySetter(SmartTargetBreach B)
{
    local vector v;
    local bool bOk;

    v = class'SmartTargetDoorKit'.static.SpotAt(B.D, B.m_vN, 84.0, -50.0);
    v.Z = B.m_Worker.Location.Z;
    bOk = B.m_Worker.SetLocation(v);
    log("[BreachTest] setter kept at the charge" @ B.m_Worker.Name @ "ok=" $ bOk @ "dist=" $ int(VSize(B.m_Worker.Location - B.D.m_vVisibleCenter)));
}

// The caption on the screen now ("" for none), whatever the log said before it.
static function string HudShown(SmartTargetCA CA)
{
    if (CA.m_Player.Level.TimeSeconds < CA.m_fHudUntil)
        return CA.m_sHud;
    return "";
}

static function Probe(SmartTargetCA CA)
{
    local int ti, i;
    local R6RainbowTeam T;
    local R6Rainbow R;
    local SmartTargetBreach B;

    log("[BreachTest] probe status=\"" $ CA.StatusText() $ "\" team=" $ CA.m_Player.m_TeamManager.m_iRainbowTeamName
        @ "player_health=" $ int(CA.m_Player.m_pawn.m_eHealth) @ "player_alive=" $ CA.m_Player.m_pawn.IsAlive()
        @ "run=" $ CA.m_Player.bRun @ "run_to_target=" $ CA.m_Player.GetPropertyText("bRunToTarget")
        @ "team_state=" $ int(CA.m_Player.m_TeamManager.m_eTeamState) @ "go_code=" $ int(CA.m_Player.m_TeamManager.m_eGoCode)
        @ "door_deg=" $ class'SmartTargetDoorKit'.static.OpeningDeg(CA.m_BreachTestDoor)
        @ "hud=\"" $ HudShown(CA) $ "\"");
    for (ti = 0; ti < 3; ti++)
    {
        T = R6RainbowTeam(R6AbstractGameInfo(CA.m_Player.Level.Game).GetRainbowTeam(ti));
        B = CA.m_Breach[ti];
        if (B != None)
            log("[BreachTest] probe runner slot=" $ ti @ "active=" $ B.Active() @ "step=" $ B.m_iStep @ "team_state=" $ int(B.T.m_eTeamState));
        if (T == None)
            continue;
        for (i = 0; i < T.m_iMemberCount; i++)
        {
            R = T.m_Team[i];
            if (R == None || R.m_bIsPlayer || R6RainbowAI(R.Controller) == None)
                continue;
            log("[BreachTest] probe member=" $ R.Name @ "team=" $ ti @ "state=" $ R.Controller.GetStateName() @ "weapon=" $ R.m_iCurrentWeapon
                @ "gadget_group=" $ R6RainbowAI(R.Controller).m_iActionUseGadgetGroup @ "alive=" $ R.IsAlive());
        }
    }
}

// A lock no shotgun takes (test scaffolding): the shotgun order runs out of shells. The door's zone
// parts are removed (with them, one shell on the latch takes any lock).
static function LockDoorHard(SmartTargetCA CA)
{
    local R6IORotatingDoor D;

    D = CA.BreachDoor();
    if (D == None)
        return;
    D.m_bIsDoorLocked = true;
    D.m_iCurrentLockHP = 1000000;
    D.SetDoorState(D.m_bIsDoorClosed);
    // The door zone rule takes any lock with one latch hit: this door gets no zone parts, so nothing breaks the lock.
    if (class'SmartTargetDoorZones'.static.Get(CA) != None)
        class'SmartTargetDoorZones'.static.Get(CA).RemoveParts(D);
    log("[BreachTest] hard lock" @ D.Name);
}

// A mod's door trap on the test door (Terrorism's TerrorismDoorTrap, when its package is installed): the trap
// scan's subject. Outside a Terrorism game the trap's own timer destroys it at once (ECT test run 12-03: gone before
// the check), so its timer is stopped here: it sits on the door and never goes off.
static function TrapDoor(SmartTargetCA CA)
{
    local class<Actor> C;
    local Actor A;
    local R6IORotatingDoor D;

    D = CA.BreachDoor();
    C = class<Actor>(DynamicLoadObject("R6Terrorism.TerrorismDoorTrap", class'Class', true));
    if (D == None || C == None)
    {
        log("[BreachTest] trap none door=" $ D @ "class=" $ C);
        return;
    }
    A = CA.m_Player.Spawn(C, , , D.Location - 64.0 * vector(D.Rotation));
    if (A != None)
        A.SetTimer(0.0, false);
    log("[BreachTest] trap" @ A @ "door=" $ D.Name);
}

// The AI members put behind the player, on his side of the test door (a team whose way up leads through the door
// would open it, and a long wait for it leaves the player to the terrorists under ECT).
static function TeamUp(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local R6Rainbow R;
    local vector n, v;
    local int k, nPut;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, CA.m_Player.m_pawn.Location);
    for (k = 0; k < 3; k++)
    {
        R = AiMember(CA, k);
        if (R == None)
            continue;
        v = class'SmartTargetDoorKit'.static.SpotAt(D, n, 64.0 + 50.0 * (k % 2), -370.0 - 60.0 * k);
        v.Z = CA.m_Player.m_pawn.Location.Z;
        if (CA.m_Player.FastTrace(v, CA.m_Player.m_pawn.Location) && R.SetLocation(v))
            nPut++;
    }
    log("[BreachTest] team up" @ nPut @ "door=" $ D.Name);
}

// A stock door order (Clear) at the test door, through the door orders' shared path: a later order than a Close.
static function StockClear(SmartTargetCA CA)
{
    if (CA.m_BreachTestDoor == None || CA.m_Player.m_CurrentCircumstantialAction == None)
        return;
    log("[BreachTest] stock clear" @ CA.m_BreachTestDoor.Name @ "deg=" $ class'SmartTargetDoorKit'.static.OpeningDeg(CA.m_BreachTestDoor));
    CA.DoorStockOrder(CA.m_Player.m_CurrentCircumstantialAction, CA.m_BreachTestDoor, 6, -1, false, "Clear");
}

// The Close order at the test door, through the door orders' shared path (the list's and the wheel's).
static function CloseOrder(SmartTargetCA CA)
{
    if (CA.m_BreachTestDoor == None || CA.m_Player.m_CurrentCircumstantialAction == None)
        return;
    log("[BreachTest] close order" @ CA.m_BreachTestDoor.Name @ "deg=" $ class'SmartTargetDoorKit'.static.OpeningDeg(CA.m_BreachTestDoor));
    CA.DoorStockOrder(CA.m_Player.m_CurrentCircumstantialAction, CA.m_BreachTestDoor, 5, -1, false, "Close");
}

static function KillFront(SmartTargetCA CA)
{
    local R6Rainbow R, Best;
    local int k;

    if (CA.m_BreachTestDoor == None)
        return;
    for (k = 0; k < 3; k++)
    {
        R = AiMember(CA, k);
        if (R != None && (Best == None || VSize(R.Location - CA.m_BreachTestDoor.Location) < VSize(Best.Location - CA.m_BreachTestDoor.Location)))
            Best = R;
    }
    if (Best == None)
        return;
    Best.ServerForceKillResult(4);
    Best.R6TakeDamage(8000, 8000, Best, Best.Location, vect(0,0,0), 0);
    Best.ServerForceKillResult(0);
    log("[BreachTest] killed front" @ Best.Name @ "alive=" $ Best.IsAlive());
}

static function bool Run(SmartTargetCA CA, string N)
{
    if (N ~= "CmdBreachSetup_EX") Setup(CA, -1);
    else if (N ~= "CmdBreachSetupToward_EX") Setup(CA, 1);
    else if (N ~= "CmdBreachZulu_EX") { CA.m_bBreachZuluNext = true; log("[BreachTest] next order on Zulu"); }
    else if (N ~= "CmdKitCharge_EX") GiveGadget(CA, 0, "R6Weapons.R6BreachingChargeGadget");
    else if (N ~= "CmdKitFlash_EX") GiveGadget(CA, 1, "R6Weapons.R6FlashBangGadget");
    else if (N ~= "CmdKitGas_EX") GiveGadget(CA, 1, "R6Weapons.R6TearGasGrenadeGadget");
    else if (N ~= "CmdKitShotgun_EX") KitShotgun(CA);
    else if (N ~= "CmdPlayerThrow_EX") PlayerThrow(CA);
    else if (N ~= "CmdLockDoor_EX") LockDoor(CA);
    else if (N ~= "CmdKitStrip_EX") Strip(CA);
    else if (N ~= "CmdKitStripCharges_EX") Strip(CA, true);
    else if (N ~= "CmdPlayerOnNode_EX") PlayerOnNode(CA);
    else if (N ~= "CmdPlayerAside_EX") PlayerAside(CA);
    else if (N ~= "CmdBreachOpenDoor_EX") SwingDoor(CA, 60.0);
    else if (N ~= "CmdBreachOpenWide_EX") SwingDoor(CA, 170.0);
    else if (N ~= "CmdBreachFreeze_EX") { CA.m_iBreachTestFreeze = 1; log("[BreachTest] approach frozen"); }
    else if (N ~= "CmdLockDoorHard_EX") LockDoorHard(CA);
    else if (N ~= "CmdKitAA12_EX") KitShotgun(CA, "aa12_d.aBuckAA12");
    else if (N ~= "CmdBreachCloseOrder_EX") CloseOrder(CA);
    else if (N ~= "CmdBreachTrap_EX") TrapDoor(CA);
    else if (N ~= "CmdBreachTeamUp_EX") TeamUp(CA);
    else if (N ~= "CmdBreachStockClear_EX") StockClear(CA);
    else if (N ~= "CmdBreachCloseDoor_EX") SwingDoor(CA, 0.0);
    else if (N ~= "CmdBreachKillWorker_EX") { CA.m_iBreachTestKill = 1; log("[BreachTest] kill armed"); }
    else if (N ~= "CmdBreachKillFront_EX") KillFront(CA);
    else if (N ~= "CmdBreachZuluOnPlace_EX") { CA.m_iBreachTestZulu = 1; log("[BreachTest] zulu on place armed"); }
    else if (N ~= "CmdBreachProbe_EX") Probe(CA);
    else if (N ~= "CmdOverlapSwitch_EX") OverlapSwitch(CA);
    else if (N ~= "CmdPossessFirstAi_EX") PossessFirstAi(CA);
    else if (N ~= "CmdEmptyHands_EX") EmptyHands(CA);
    else if (N ~= "CmdPossessOnChain_EX") { CA.m_iBreachTestPossess = 4; log("[BreachTest] possess armed on chain"); }
    else if (N ~= "CmdPossessOnDraw_EX") { CA.m_iBreachTestPossess = 1; log("[BreachTest] possess armed on draw"); }
    else if (N ~= "CmdPossessOnShot_EX") { CA.m_iBreachTestPossess = 2; log("[BreachTest] possess armed on shot"); }
    else if (N ~= "CmdPossessOnBack_EX") { CA.m_iBreachTestPossess = 3; log("[BreachTest] possess armed on back"); }
    else if (N ~= "CmdBreachGoWatch_EX") { CA.m_iBreachTestGo = 1; log("[BreachTest] gocode watch armed"); }
    else if (N ~= "CmdBreachSetterStay_EX") { CA.m_iBreachTestStay = 1; log("[BreachTest] setter stay armed"); }
    else
        return false;
    return true;
}

defaultproperties
{
}
