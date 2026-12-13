//=============================================================================
// SmartTargetGunRose: weapon controls on a rose. Key alias "SmartGunRose". See
// SmartTargetRoseBase for the input contract. Fixed slots: each slot keeps one meaning on every
// gun, and an entry the gun cannot use is left empty, never replaced.
//
// What each entry does follows the Community Edition guide's own keys (the CE guide):
//
//     top: Optics > with the optics mod's sight on the gun
//            top     (empty)         Backup Red Dot is not offered: canted sights (the pack's
//                                    modweapon 1 / 0) are off, too buggy.
//            right   (empty)         Backup Irons is not offered: Modern Handling's point aim
//                                    (its own key, below) does that job.
//            bottom  Zoom Level /    rose opened aimed: Alt tapped ("ALT while ADS will cycle
//                    Cycle Reticle / reticule for some optics"); the label follows the sight
//                    Thermal         (AltTapLabel). Sent once the sight is back in position.
//            left    Switch Sight /  Alt held past the sight's AltHoldDelay ("Holding ALT will
//                    Flip Magnifier  switch between the sights"), with two or more sights; on
//                                    a legacy sight an Alt tap while aimed only. Point aim is
//                                    turned off first (the optics mod refuses the switch then).
//   right: Fire Mode           "B": ChangeRateOfFire, with two or more fire modes
//  bottom: Inspect             Modern Handling's "hold I" (see SendInspect). It starts nothing
//                              while aimed or busy, so it is not offered then.
//    left: Laser / Flashlight  Laser: a gun with its own laser (a bUsingLaser property): the
//                              gun's AltFire, which the gun only honours when not aimed, so the
//                              aim flag is dropped for that one call. Flashlight: a light gadget
//                              is the selected gadget (GAD_Light): the pawn's ToggleGadget. With
//                              both, "Laser / Light >" opens a submenu: Laser left, Flashlight
//                              right.
// Point aim is not on the rose: the alias "SmartPointAim" (its own key) toggles Modern
// Handling's point-aim pose (KeyEvent below).
// Inspect is sent after the rose closes (Modern Handling ignores keys under a menu).
// SecondaryFire is "Button bAltFire | AltFire", a press and a release: both are sent.
// While reloading or changing weapon, no pick fires (Fire).
//=============================================================================
class SmartTargetGunRose extends SmartTargetRoseBase;

var int m_iAltRelease;      // ticks to wait before an Alt tap's deadline is honoured (the press registers)
var float m_fAltTapAt;      // an Alt tap is let go at this time (a deadline, not a tick count)
var float m_fAltReleaseAt;  // a held Alt (Switch Sight) is let go at this time
var float m_fInspectUntil;  // when the pack's I key is let go again
var bool m_bInspectDown;
// Inspect and cant are Modern Handling's own key handling, which ignores keys while any menu is
// displayed (this rose included): they are queued and sent on the first tick after it closes.
var bool m_bInspectQueued;
var bool m_bSwitchQueued;
// An aimed-only pick (sight action, legacy sight switch): sent once the sight reports it is in
// position (bInZoom and bInPos) after the pad gives aim back, or dropped after 1.5 s.
var string m_sAimedPick;
var float  m_fAimedUntil;

// What the gun in hand has. Entries for things it does not have are not shown.
function R6Weapons Gun()
{
    if (m_Player == None || m_Player.m_pawn == None)
        return None;
    return R6Weapons(m_Player.m_pawn.EngineWeapon);
}

// The optics mod's sight gadget (OpticsBase): the reticle works on it.
function bool HasOptics()
{
    local R6Weapons W;

    W = Gun();
    return W != None && W.m_SelectedWeaponGadget != None && W.m_SelectedWeaponGadget.IsA('OpticsBase');
}

function bool HasRateOfFire()
{
    local R6Weapons W;

    W = Gun();
    if (W == None)
        return false;
    return W.m_stWeaponCaps.bSingle + W.m_stWeaponCaps.bThreeRound + W.m_stWeaponCaps.bFullAuto >= 2;
}

// A gun with its own laser: the pack's laser guns carry a bUsingLaser property and toggle it in
// their AltFire (not aimed). Vanilla guns and the other pack guns have no such property.
function bool HasLaser()
{
    local R6Weapons W;

    W = Gun();
    return W != None && W.GetPropertyText("bUsingLaser") != "";
}

// A light gadget is the selected gadget (vanilla tactical light, the pack's Flashlight gadgets).
// m_szTacticalLightClass only says a gun could take one (the pistols do), not that it has.
function bool HasLight()
{
    local R6Weapons W;

    W = Gun();
    return W != None && W.m_SelectedWeaponGadget != None && W.m_SelectedWeaponGadget.m_eGadgetType == GAD_Light;
}

// Laser: the gun's AltFire toggles it, but only when the player is not aimed (the gun's own
// guard), so the aim flag is cleared for that one call and put back.
function ToggleLaser()
{
    local R6Weapons W;
    local bool bSniper;

    W = Gun();
    if (W == None)
        return;
    bSniper = m_Player.m_bSniperMode;
    m_Player.m_bSniperMode = false;
    W.AltFire(0.0);
    m_Player.m_bSniperMode = bSniper;
}

// Flashlight: what a vanilla gun's AltFire does (R6Weapons.ClientAltFire).
function ToggleLight()
{
    m_Player.m_pawn.ToggleGadget();
}

// Reloading or changing weapon: Modern Handling starts nothing then, and no pick fires.
function bool Busy()
{
    return m_Player.m_pawn != None && (m_Player.m_pawn.m_bReloadingWeapon || m_Player.m_pawn.m_bChangingWeapon);
}

// Modern Handling's "hold I" is on in its ini, and the rose was not opened aimed or busy (it
// would not start).
function bool CanInspect()
{
    local Interaction R;
    local Object Mgr;

    R = HandlingRender();
    if (R == None || m_bOpenedAimed || Busy())
        return false;
    Mgr = HandlingManager(R);
    return Mgr != None && Mgr.GetPropertyText("bWeaponInspect") != "False";
}

// The point-aim pose is held now (Modern Handling's bCantRequested).
function bool PointAimOn()
{
    local Interaction R;
    local Object Mgr;

    R = HandlingRender();
    if (R == None)
        return false;
    Mgr = HandlingManager(R);
    return Mgr != None && Mgr.GetPropertyText("bCantRequested") == "True";
}

// Switch Sight / Flip Magnifier after the rose closes. The optics mod refuses the switch while
// the point-aim pose is on, so that is turned off first.
function QueueSwitchSight()
{
    m_bSwitchQueued = true;
}

function Interaction HandlingRender()
{
    local int i;
    local Interaction It;

    for (i = 0; i < m_Player.Player.LocalInteractions.Length; i++)
    {
        It = m_Player.Player.LocalInteractions[i];
        if (It != None && string(It.Class.Name) == "R6HandlingRender")
            return It;
    }
    return None;
}

function Object HandlingManager(Interaction Render)
{
    local string S;
    local int p;

    S = Render.GetPropertyText("Manager");
    p = InStr(S, "'");
    if (p >= 0)
    {
        S = Mid(S, p + 1);
        S = Left(S, Len(S) - 1);
    }
    if (S == "" || S == "None")
        return None;
    return DynamicLoadObject(S, class'Object', true);
}

function Object Gadget()
{
    local R6Weapons W;

    W = Gun();
    if (W == None)
        return None;
    return W.m_SelectedWeaponGadget;
}

function string GunClass()
{
    local R6Weapons W;

    W = Gun();
    if (W == None)
        return "";
    return string(W.Class);
}

function int Sights(Object G)
{
    if (G == None)
        return 0;
    return int(G.GetPropertyText("iNumberOfSights"));
}

function string InZoomText()
{
    if (Gadget() == None)
        return "";
    return Gadget().GetPropertyText("bInZoom");
}

// The two-sight (magnifier) optics: OpticsHybrid, OpticsHybridtan, OpticsHAMR(a), LegacyHybrid
// and LegacyECOS all start with two sights.
function bool IsHybrid(Object G)
{
    return G.IsA('OpticsHybrid') || G.IsA('OpticsHybridtan') || G.IsA('OpticsHAMR') || G.IsA('OpticsHAMRa') || G.IsA('LegacyHybrid') || G.IsA('LegacyECOS');
}

// What a tap of Alt does while aimed on this sight ("ALT while ADS will cycle reticule for some
// optics"). Modern sights: OpticsScope with zoom levels toggles magnification, on the main sight
// only (iCurrentSight 0); OpticsRomeo cycles its reticle. Legacy sights: Holo, OKP and Reflex
// cycle the reticle, the THORs toggle thermal, the ACOG family and Elcan do nothing, and the
// hybrids/ECOS switch sight (that is the Switch Sight entry). "" for the rest.
function string AltTapLabel()
{
    local Object G;

    G = Gadget();
    if (G == None || !G.IsA('OpticsBase'))
        return "";
    if (G.IsA('LegacyHolo'))
    {
        if (G.IsA('LegacyTHOR'))
            return "Thermal";
        if (G.IsA('LegacyACOG') || G.IsA('LegacyElcan') || G.IsA('LegacyHybrid'))
            return "";
        return "Cycle Reticle";
    }
    if (G.GetPropertyText("bHasZoomLevels") == "True")
    {
        if (G.GetPropertyText("iCurrentSight") == "0")
            return "Zoom Level";
        return "";
    }
    if (G.GetPropertyText("RetNumber") != "")
        return "Cycle Reticle";
    return "";
}

// The left slot opens a submenu with both a laser and a light.
function bool LaserLightSub()
{
    return HasLaser() && HasLight();
}

// The sight's switch input works in the aim state the rose was opened in: an Alt tap while
// aimed on the legacy sights (LegacyHybrid, LegacyECOS), an Alt hold elsewhere.
function string SwitchLabel()
{
    local Object G;

    G = Gadget();
    if (G == None || Sights(G) < 2)
        return "";
    if (G.IsA('LegacyHolo') && !m_bOpenedAimed)
        return "";
    if (IsHybrid(G) && Sights(G) == 2)
        return "Flip Magnifier";
    return "Switch Sight";
}

function string ItemText(int iSub, int iItem)
{
    if (iSub == -1)
    {
        switch (iItem)
        {
            case 0: if (HasOptics() && SubHasEntries(0)) return "Optics"; break;
            case 1: if (HasRateOfFire()) return "Fire Mode"; break;
            case 2: if (CanInspect()) return "Inspect"; break;
            case 3:
                if (LaserLightSub()) return "Laser / Light";
                if (HasLaser()) return "Laser";
                if (HasLight()) return "Flashlight";
                break;
        }
    }
    else if (iSub == 0 && HasOptics())
    {
        switch (iItem)
        {
            case 2: if (m_bOpenedAimed) return AltTapLabel(); break;
            case 3: return SwitchLabel();
        }
    }
    else if (iSub == 3 && LaserLightSub())
    {
        switch (iItem)
        {
            case 3: return "Laser";
            case 1: return "Flashlight";
        }
    }
    return "";
}

// One line per open for the family tests (tests/headless/gun-rose): the aim state at open, the
// main slots, the Optics submenu and the Laser/Light submenu (left, right).
function Opened()
{
    local Object G;
    local string S;

    G = Gadget();
    S = "None";
    if (G != None)
        S = string(G.Class);
    log("[SmartTarget] gun rose open:" @ GunClass() @ S);
    log("[SmartTarget] gun rose labels:" @ m_bOpenedAimed
        @ "|" @ ItemText(-1, 0) @ "|" @ ItemText(-1, 1) @ "|" @ ItemText(-1, 2) @ "|" @ ItemText(-1, 3)
        @ "||" @ ItemText(0, 0) @ "|" @ ItemText(0, 1) @ "|" @ ItemText(0, 2) @ "|" @ ItemText(0, 3)
        @ "||" @ ItemText(3, 3) @ "|" @ ItemText(3, 1));
}

function bool HasSub(int iItem)
{
    return (iItem == 0 && HasOptics()) || (iItem == 3 && LaserLightSub());
}

// Alt: press now, release by a time deadline (Tick below). The optics add each tick's Delta
// to AltPress while bAltFire is set and call a hold at AltHoldDelay (0.2 s in the pack's
// optics, 0.8 s on LegacyHolo): a tick count would cross it at a low frame rate or in a
// hitch. The deadline is well under 0.2 s, and the release waits one tick so the press registers.
function AltPressRelease()
{
    m_Player.bAltFire = 1;
    m_Player.AltFire();
    m_iAltRelease = 1;
    m_fAltTapAt = m_Player.Level.TimeSeconds + 0.08;
}

// Alt held past the optics mod's hold delay: its sight switch. Only the held state is set: the
// optics read bAltFire each tick (OpticsBase.Tick times it against AltHoldDelay). The gun's
// AltFire is never called here, as the pack's laser guns toggle their laser in it whenever the
// player is not aimed, so a flip from the hip would flip the laser too.
function AltHold()
{
    local float D;

    D = float(Gadget().GetPropertyText("AltHoldDelay"));
    if (D <= 0.0)
        D = 0.5;
    m_Player.bAltFire = 1;
    m_iAltRelease = 0;
    m_fAltTapAt = 0.0;
    m_fAltReleaseAt = m_Player.Level.TimeSeconds + D + 0.15;
}

// Point aim on or off, from the alias SmartPointAim (its own key, KeyEvent below). Modern
// Handling's own toggle (R6ModernHandlingActor.ToggleWeaponCant) flips bCantRequested and its
// per-frame sample (SampleManualCant -> UpdatePointAim) applies it. Its key path cannot be used:
// R6HandlingRender compares "IK_" $ Caps(WeaponCantKey) with the key's enum name, and the pack
// ships WeaponCantKey=/ , which no key name ("IK_Slash") matches. The same gates as its toggle:
// the feature on (bWeaponCant) and the player in play (no menu up).
function TogglePointAim()
{
    local Interaction R;
    local Object Mgr;

    R = HandlingRender();
    if (R == None)
        return;
    Mgr = HandlingManager(R);
    if (Mgr == None || Mgr.GetPropertyText("bWeaponCant") != "True")
        return;
    if (Mgr.GetPropertyText("bCantRequested") == "True")
        Mgr.SetPropertyText("bCantRequested", "False");
    else
        Mgr.SetPropertyText("bCantRequested", "True");
    log("[SmartTarget] point aim now" @ Mgr.GetPropertyText("bCantRequested"));
}

// Weapon Inspect in the pack is "hold I": Modern Handling's input interaction starts it once I
// has been held for InspectHoldSeconds (0.5 to 2 s, clamped), and letting go afterwards does not
// cancel it. Send I down, then I up after 2.2 s (Tick).
function SendInspect()
{
    local int i;
    local Interaction It;
    local EInputKey k;
    local EInputAction a;

    for (i = 0; i < m_Player.Player.LocalInteractions.Length; i++)
    {
        It = m_Player.Player.LocalInteractions[i];
        if (It != None && string(It.Class.Name) == "R6HandlingRender")
        {
            // Modern Handling starts nothing while the player is "busy": firing, zoomed or
            // aiming, reloading, changing weapon or posture.
            log("[SmartTarget] gun rose: inspect, fire" @ m_Player.bFire @ "zooming" @ m_Player.bZooming
                @ "fov" @ m_Player.DesiredFOV @ "/" @ m_Player.DefaultFOV
                @ "reloading" @ m_Player.m_pawn.m_bReloadingWeapon @ "changing" @ m_Player.m_pawn.m_bChangingWeapon
                @ "posture" @ m_Player.m_pawn.m_bPostureTransition);
            k = IK_I;
            a = IST_Press;
            It.KeyEvent(k, a, 0.0);
            m_bInspectDown = true;
            m_fInspectUntil = m_Player.Level.TimeSeconds + 2.2;
            return;
        }
    }
}

function InspectWeapon()
{
    m_bInspectQueued = true;
}

// An aimed-only pick waits for the sight: see Tick.
function QueueAimed(string S)
{
    m_sAimedPick = S;
    m_fAimedUntil = m_Player.Level.TimeSeconds + 1.5;
}

function Fire(int iSub, int iItem)
{
    local string S;

    if (m_Player == None)
        return;
    S = ItemText(iSub, iItem);
    if (Busy())
    {
        log("[SmartTarget] gun rose:" @ S @ "not sent: reloading or changing weapon");
        return;
    }
    log("[SmartTarget] gun rose:" @ S @ "on" @ GunClass() @ "gadget" @ Gadget() @ "aimed" @ m_bOpenedAimed
        @ "sniper" @ m_Player.m_bSniperMode @ "zooming" @ m_Player.bZooming @ "helmet" @ m_Player.m_bHelmetCameraOn
        @ "bInZoom" @ InZoomText());
    switch (S)
    {
        case "Inspect":        InspectWeapon(); break;
        case "Fire Mode":      m_Player.ChangeRateOfFire(); break;
        case "Laser":          ToggleLaser(); break;
        case "Flashlight":     ToggleLight(); break;
        case "Thermal":
        case "Zoom Level":
        case "Cycle Reticle":  QueueAimed(S); break;
        case "Switch Sight":
        case "Flip Magnifier":
            // A legacy sight switches on an Alt tap while aimed: that waits for the sight too.
            if (Gadget().IsA('LegacyHolo'))
                QueueAimed(S);
            else
                QueueSwitchSight();
            break;
    }
}

function ReleaseInspect()
{
    local int i;
    local Interaction It;
    local EInputKey k;
    local EInputAction a;

    m_bInspectDown = false;
    for (i = 0; i < m_Player.Player.LocalInteractions.Length; i++)
    {
        It = m_Player.Player.LocalInteractions[i];
        if (It != None && string(It.Class.Name) == "R6HandlingRender")
        {
            k = IK_I;
            a = IST_Release;
            It.KeyEvent(k, a, 0.0);
            return;
        }
    }
}

function Tick(float Delta)
{
    Super.Tick(Delta);
    if (m_bSwitchQueued && !bVisible && m_Player != None && !m_Player.m_bAMenuIsDisplayed)
    {
        m_bSwitchQueued = false;
        if (PointAimOn())
            TogglePointAim();
        if (Gadget() != None && Gadget().IsA('LegacyHolo'))
            AltPressRelease();
        else
            AltHold();
    }
    if (m_bInspectQueued && !bVisible && m_Player != None && !m_Player.m_bAMenuIsDisplayed)
    {
        SendInspect();
        m_bInspectQueued = false;
    }
    if (m_sAimedPick != "" && !bVisible && m_Player != None)
        AimedPickTick();
    if (m_bInspectDown && m_Player != None && m_Player.Level.TimeSeconds >= m_fInspectUntil)
        ReleaseInspect();
    if (m_fAltReleaseAt > 0.0 && m_Player != None && m_Player.Level.TimeSeconds >= m_fAltReleaseAt)
    {
        m_fAltReleaseAt = 0.0;
        m_Player.bAltFire = 0;
    }
    if (m_fAltTapAt > 0.0 && m_Player != None)
    {
        if (m_iAltRelease > 0)
            m_iAltRelease--;
        else if (m_Player.Level.TimeSeconds >= m_fAltTapAt)
        {
            m_fAltTapAt = 0.0;
            m_Player.bAltFire = 0;
        }
    }
}

// The aimed-only pick goes out once the sight is zoomed in and in position (the pad's aim
// restore brings that about after the rose closes), or is dropped after 1.5 s with a log line
// (LT let go during the rose, for example).
function AimedPickTick()
{
    local Object G;

    G = Gadget();
    if (G != None && G.GetPropertyText("bInZoom") == "True" && G.GetPropertyText("bInPos") == "True")
    {
        log("[SmartTarget] gun rose:" @ m_sAimedPick @ "sent, the sight is in position");
        AltPressRelease();
        m_sAimedPick = "";
    }
    else if (m_Player.Level.TimeSeconds >= m_fAimedUntil)
    {
        log("[SmartTarget] gun rose:" @ m_sAimedPick @ "dropped: the sight was not back in position within 1.5 s");
        m_sAimedPick = "";
    }
}

// The point-aim key (alias SmartPointAim) with no rose open. Point aim applies only while
// aimed; a press from the hip arms it for the next aim.
function bool KeyEvent(EInputKey eKey, EInputAction eAction, FLOAT fDelta)
{
    if (eAction == IST_Press && m_Player != None && !bVisible && !m_Player.m_bAMenuIsDisplayed
        && eKey == m_Player.GetKey("SmartPointAim"))
    {
        TogglePointAim();
        return true;
    }
    return Super.KeyEvent(eKey, eAction, fDelta);
}

defaultproperties
{
    m_ActionKey="SmartGunRose"
}
