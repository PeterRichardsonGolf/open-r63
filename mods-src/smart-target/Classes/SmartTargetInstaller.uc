//=============================================================================
// SmartTargetInstaller: waits for the local player's command rose, then puts the two
// smart-target interactions in place (see SmartTargetRoot for how it gets here).
//
//  1. SmartTargetCA replaces the game's R6InteractionCircumstantialAction (a subclass: same
//     rose, plus orders at any point under the crosshair).
//  2. SmartTargetGoRose is added once per player controller.
//=============================================================================
class SmartTargetInstaller extends Interaction;

// The rose-open signal for the launcher. This must stay the FIRST variable of the class: it is
// the dword at +0x38 of the object (after UInteraction's flags, ViewportOwner and Master), read
// from guest memory by class name. Bit mask of the roses that are open this frame:
//   1 go rose (multiplayer only: in single player its key opens the TEAM page), 2 team rose (the game's, opened by a held Action or SmartCmdWheel, or the 8-way
//   wheel), 4 gun rose, 8 gear rose, 16 player door rose, 4096 the LB cascade or the RB TEAM page
//   (the command list; the pad runs its menu mode on it). 0 when none is open. Two game-state bits ride along (not
//   roses): 32 a door the player can work is ahead, 64 the planning map is up. Order acks: 128,
//   256, 512 (see m_iAck). 1024 is no longer set. 8192: a Wire Defusal panel is up (the CE pack's
//   R6WireDefusal; the pad then sends only its defusal table, so a stray touch never cuts a wire).
var int m_iRoseOpen;

// Order ack: the bit rides in the mask for 0.15 s so the pad, which polls
// faster than the game frames, plays one pulse per order. 128 sent, 256 refused, 512 breach.
var int   m_iAck;
var float m_fAckUntil;

var float m_fNextCheck;
var bool  m_bLoggedCA;
var bool  m_bLoggedFailure;
var bool  m_bSelfTest;
var int   m_iDiag;

// A mission's camera shot (FilmHud): what the crosshair and the name under it go back to.
var bool      m_bFilm;
var bool      m_bFilmHideReticule;
var R6Reticule m_FilmReticule;
var bool      m_bFilmNames;

function UpdateMask()
{
    local int i, m;
    local Interaction It;
    local R6PlayerController PC;

    if (ViewportOwner == None)
        return;
    for (i = 0; i < ViewportOwner.LocalInteractions.Length; i++)
    {
        It = ViewportOwner.LocalInteractions[i];
        if (It == None)
            continue;
        // Read by class name: no compile dependency on the mod, which may not be installed.
        if (DefusePanelBit(It.Class.Name, It.GetPropertyText("Record")) != 0)
            m = m | 8192;
        if (!It.bVisible)
            continue;
        if (SmartTargetGoRose(It) != None)        m = m | 1;
        else if (SmartTargetCA(It) != None)       m = m | 2;
        else if (SmartTargetCmdWheel(It) != None) m = m | 2;      // the 8-way wheel is the team rose's place
        else if (SmartTargetGunRose(It) != None)  m = m | 4;
        else if (SmartTargetGearRose(It) != None) m = m | 8;
        else if (SmartTargetDoorRose(It) != None) m = m | 16;
        else if (SmartTargetCmdList(It) != None)  m = m | 4096;
    }

    // Door ahead: the pad's D-pad works it (the game's own gate for fluid door control).
    PC = R6PlayerController(ViewportOwner.Actor);
    if (m == 0 && PC != None && PC.m_pawn != None && PC.m_pawn.IsAlive()
        && !(PC.Level != None && PC.Level.m_bInGamePlanningActive)
        && PC.m_pawn.m_Door != None
        && PC.m_pawn.m_Door.m_RotatingDoor != None && !PC.m_pawn.m_Door.m_RotatingDoor.m_bIsDoorLocked
        && !PC.m_pawn.m_bChangingWeapon && !PC.m_pawn.m_bReloadingWeapon
        && !PC.m_bAMenuIsDisplayed)
        m = m | 32;
    // Map up: the in-game planning.
    if (PC != None && PC.Level != None && PC.Level.m_bInGamePlanningActive)
        m = m | 64;
    if (m_iAck != 0 && PC != None && PC.Level != None && PC.Level.TimeSeconds < m_fAckUntil)
        m = m | m_iAck;
    else
        m_iAck = 0;
    m_iRoseOpen = m;
}

// 8192 for a Wire Defusal panel (R6WireDefusal.WireDefusalPanel) working a bomb (its Record set), else 0.
static function int DefusePanelBit(name ClassName, string sRecord)
{
    if (ClassName != 'WireDefusalPanel' || sRecord == "" || sRecord ~= "None")
        return 0;
    return 8192;
}

static function DefuseSelfTest()
{
    log("[SmartTarget] defuse-test panel with record:" @ DefusePanelBit('WireDefusalPanel', "WireBombRecord0"));
    log("[SmartTarget] defuse-test panel without record:" @ DefusePanelBit('WireDefusalPanel', "None"));
    log("[SmartTarget] defuse-test panel empty record:" @ DefusePanelBit('WireDefusalPanel', ""));
    log("[SmartTarget] defuse-test other interaction:" @ DefusePanelBit('SmartTargetCmdList', "WireBombRecord0"));
    log("[SmartTarget] defuse-test legend:" @ class'SmartTargetCA'.static.DefuseLegend());
}

function Ack(int iBit)
{
    local R6PlayerController PC;

    PC = R6PlayerController(ViewportOwner.Actor);
    if (PC == None || PC.Level == None)
        return;
    m_iAck = iBit;
    m_fAckUntil = PC.Level.TimeSeconds + 0.15;
}

// Community Edition's mission editor plays camera shots through a CECamera view target. Its script
// hides the gun but not the crosshair or the name under it, which the weapon draws in any
// first-person view. Both are hidden for the length of the shot, then put back.
function FilmHud()
{
    local R6PlayerController PC;
    local R6Weapons W;
    local bool bFilm;

    if (ViewportOwner != None)
        PC = R6PlayerController(ViewportOwner.Actor);
    if (PC == None)
    {
        m_bFilm = false;
        m_FilmReticule = None;
        return;
    }
    // By class name: no compile dependency on the mod, which may not be installed.
    bFilm = PC.ViewTarget != None && PC.ViewTarget.IsA('CECamera');
    if (bFilm)
    {
        // A weapon still being raised shows the crosshair during the shot: that is what to go back to.
        if (!m_bFilm || !PC.m_bHideReticule)
            m_bFilmHideReticule = PC.m_bHideReticule;
        PC.m_bHideReticule = true;
        if (PC.Pawn != None)
            W = R6Weapons(PC.Pawn.EngineWeapon);
        if (W != None && W.m_ReticuleInstance != None && W.m_ReticuleInstance != m_FilmReticule)
        {
            RestoreNames();
            m_FilmReticule = W.m_ReticuleInstance;
            m_bFilmNames = m_FilmReticule.m_bShowNames;
            m_FilmReticule.m_bShowNames = false;
        }
        if (!m_bFilm)
            log("[SmartTarget] camera shot: crosshair hidden");
    }
    else if (m_bFilm)
    {
        PC.m_bHideReticule = m_bFilmHideReticule;
        RestoreNames();
        log("[SmartTarget] camera shot over: crosshair hidden=" $ PC.m_bHideReticule);
    }
    m_bFilm = bFilm;
}

function RestoreNames()
{
    if (m_FilmReticule != None && !m_FilmReticule.bDeleteMe)
        m_FilmReticule.m_bShowNames = m_bFilmNames;
    m_FilmReticule = None;
}

// The level goes, and its actors with it; this object and the menu may stay.
event NotifyLevelChange()
{
    local SmartTargetIrons Irons;

    if (ViewportOwner == None || ViewportOwner.Actor == None)
        return;
    foreach ViewportOwner.Actor.DynamicActors(class'SmartTargetIrons', Irons)
        Irons.PutBack();
}

function Tick(float Delta)
{
    local SmartTargetCA CA;

    UpdateMask();
    FilmHud();
    // The CA's deferred work (Dynamic Ops' Comply, sent once the menus are down): the CA is not ticked.
    if (ViewportOwner != None && R6PlayerController(ViewportOwner.Actor) != None)
    {
        CA = SmartTargetCA(R6PlayerController(ViewportOwner.Actor).m_InteractionCA);
        if (CA != None)
            CA.DeferredTick();
    }
    m_fNextCheck -= Delta;
    if (m_fNextCheck > 0.0)
        return;
    m_fNextCheck = 0.5;
    InstallHooks();
}

function InstallHooks()
{
    local R6PlayerController PC;
    local Interaction OldCA, NewI;

    if (ViewportOwner == None)
        return;

    PC = R6PlayerController(ViewportOwner.Actor);
    if (PC == None || PC.m_InteractionMaster == None || PC.m_InteractionCA == None)
    {
        if (m_iDiag < 3)
        {
            m_iDiag++;
            log("[SmartTarget] waiting for a player: pc=" $ PC);
        }
        return;
    }

    // 1. The command rose.
    if (SmartTargetCA(PC.m_InteractionCA) == None && !PC.m_InteractionCA.bVisible)
    {
        OldCA = PC.m_InteractionCA;
        NewI = PC.m_InteractionMaster.AddInteraction("SmartTarget.SmartTargetCA", PC.Player);
        if (SmartTargetCA(NewI) != None)
        {
            PC.m_InteractionMaster.RemoveInteraction(OldCA);
            PC.m_InteractionCA = R6InteractionCircumstantialAction(NewI);
            if (!m_bLoggedCA)
                log("[SmartTarget] order-anywhere installed, replaced" @ OldCA.Class);
            m_bLoggedCA = true;
        }
        else if (!m_bLoggedFailure)
        {
            log("[SmartTarget] could not add SmartTargetCA; the vanilla rose stays");
            m_bLoggedFailure = true;
        }
    }

    // 2. The roses, one of each per player controller (a new mission has a new controller).
    InstallOne(PC, "SmartTarget.SmartTargetGoRose");
    InstallOne(PC, "SmartTarget.SmartTargetGunRose");
    InstallOne(PC, "SmartTarget.SmartTargetGearRose");
    InstallOne(PC, "SmartTarget.SmartTargetDoorRose");
    InstallOne(PC, "SmartTarget.SmartTargetCmdWheel");
    InstallOne(PC, "SmartTarget.SmartTargetCmdList");
    InstallKeyGate(PC);
    SpyVoices(PC);
    if (!m_bSelfTest)
    {
        m_bSelfTest = true;
        class'SmartTargetDecide'.static.SelfTest();
        class'SmartTargetWheelRules'.static.SelfTest();
        class'SmartTargetWheelLayout'.static.SelfTest();
        class'SmartTargetCmdEntries'.static.SelfTest();
        class'SmartTargetBreach'.static.SelfTest();
        class'SmartTargetDoorZones'.static.SelfTest();
        class'SmartTargetAck'.static.SelfTest();
        DefuseSelfTest();
        class'SmartTargetCascadeLayout'.static.SelfTest();
        class'SmartTargetCascadeRows'.static.SelfTest();
        class'SmartTargetTeamRows'.static.SelfTest();
    }
}

// The voice guards (see SmartTargetVoiceGuard): the player's team's voice managers are wrapped once.
function SpyVoices(R6PlayerController PC)
{
    local SmartTargetCA CA;
    local SmartTargetVoiceGuard G;
    local SmartTargetPlayerVoiceGuard PG;
    local R6RainbowTeam T;

    CA = SmartTargetCA(PC.m_InteractionCA);
    T = PC.m_TeamManager;
    if (CA == None || T == None)
        return;
    if (T.m_MemberVoicesMgr != None && SmartTargetVoiceGuard(T.m_MemberVoicesMgr) == None)
    {
        G = new(None) class'SmartTargetVoiceGuard';
        G.m_Orig = T.m_MemberVoicesMgr;
        G.m_CA = CA;
        T.m_MemberVoicesMgr = G;
        log("[SmartTarget] voice guard on the player's team");
    }
    if (T.m_PlayerVoicesMgr != None && SmartTargetPlayerVoiceGuard(T.m_PlayerVoicesMgr) == None)
    {
        PG = new(None) class'SmartTargetPlayerVoiceGuard';
        PG.m_Orig = T.m_PlayerVoicesMgr;
        PG.m_CA = CA;
        T.m_PlayerVoicesMgr = PG;
    }
}

// The command list's key gate (SmartTargetKeyGate), first among the global interactions so it sees a key before
// the console hands it to the in-game root. Once per controller; put back first if something moved it.
function InstallKeyGate(R6PlayerController PC)
{
    local int i, iAt;
    local SmartTargetKeyGate G;

    if (Master == None)
        return;
    iAt = -1;
    for (i = 0; i < Master.GlobalInteractions.Length; i++)
    {
        if (SmartTargetKeyGate(Master.GlobalInteractions[i]) != None)
        {
            G = SmartTargetKeyGate(Master.GlobalInteractions[i]);
            iAt = i;
            break;
        }
    }
    if (G == None)
    {
        G = SmartTargetKeyGate(Master.AddInteraction("SmartTarget.SmartTargetKeyGate"));
        if (G == None)
            return;
        iAt = Master.GlobalInteractions.Length - 1;
        log("[SmartTarget] key gate added");
    }
    G.m_Viewport = PC.Player;
    if (iAt > 0)
    {
        Master.GlobalInteractions.Remove(iAt, 1);
        Master.GlobalInteractions.Insert(0, 1);
        Master.GlobalInteractions[0] = G;
        log("[SmartTarget] key gate first of" @ Master.GlobalInteractions.Length @ "global interactions");
    }
}

function InstallOne(R6PlayerController PC, string ClassName)
{
    local int i;
    local Interaction NewI;
    local SmartTargetRoseBase Rose;
    local class<Interaction> C;

    C = class<Interaction>(DynamicLoadObject(ClassName, class'Class'));
    for (i = PC.Player.LocalInteractions.Length - 1; i >= 0; i--)
    {
        Rose = SmartTargetRoseBase(PC.Player.LocalInteractions[i]);
        if (Rose != None && Rose.Class == C)
        {
            if (Rose.m_Player == PC)
                return;
            PC.m_InteractionMaster.RemoveInteraction(Rose);
        }
    }

    NewI = PC.m_InteractionMaster.AddInteraction(ClassName, PC.Player);
    if (NewI != None)
        log("[SmartTarget] installed" @ ClassName);
    else if (!m_bLoggedFailure)
    {
        log("[SmartTarget] could not add" @ ClassName);
        m_bLoggedFailure = true;
    }
}

defaultproperties
{
    bRequiresTick=True
}
