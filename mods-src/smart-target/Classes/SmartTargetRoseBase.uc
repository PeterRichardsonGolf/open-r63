//=============================================================================
// SmartTargetRoseBase: the shared contract of the mod's roses (go codes, gun, player door).
//
// Built on the game's own rose interaction (R6InteractionRoseDesVents): same textures, font and
// team colour, centred, labels where the command rose puts them, four sectors per level.
//
//   Key down      opens the rose with nothing highlighted (the key is the alias in m_ActionKey).
//   Mouse         moves the highlight (the game's own picking); the centre means nothing.
//   Left click    on a normal entry fires it and closes; on a submenu entry opens the submenu
//                 and keeps the rose open, so Optics > Irons is open, click, move, click.
//   Right click   the same as left click (it is not a cancel).
//   Key up        fires the highlighted entry, or just closes when nothing is highlighted. On a
//                 submenu entry it opens the submenu and leaves the rose open.
//   Cancel        the alias "SmartRoseCancel" (a pad button's key) closes any of the mod's
//                 roses with no action.
//
// A subclass gives the entries (ItemText, HasSub, Fire) and its key alias.
//=============================================================================
class SmartTargetRoseBase extends R6InteractionRoseDesVents abstract;

var bool m_bReopen;
var int  m_iReopenSub;
var int  m_iContactStamp;   // pawn health when the rose opened
var float m_fNextContactScan;
var float m_fContactClosedAt;  // when contact last closed this rose
var bool  m_bOnlyHit;          // reopened under fire: only a hit closes it
// The player was aimed when the rose opened. Taken before the pack's input hook cancels aim
// (it does so on the next input frame while a menu is up), so aimed-only entries use it.
var bool  m_bOpenedAimed;

//-----------------------------------------------------------------------------
// The controller's lifetime
//-----------------------------------------------------------------------------

// m_Player is the controller this rose was made for. When the engine replaces it (a mission
// start or retry, a level change), ULevel::CleanupDestroyed frees the old controller outright,
// and nothing clears a reference held by an interaction: the game removes its own roses in
// R6PlayerController.ClearReferences, but these are ours. The pointer then dangles, and calling
// through it (the game's KeyEvent calls m_Player.GetKey) reads freed memory. So before any use,
// a rose whose controller is no longer the viewport's lets go of it. Only the pointers are
// compared; the old controller is never read.
function bool Orphaned()
{
    return m_Player != None && (ViewportOwner == None || m_Player != ViewportOwner.Actor);
}

// Lets go of a replaced controller: hidden, no state, inert until the installer replaces this
// rose (it removes roses whose m_Player is not the current controller). DisplayMenu is not
// called: it writes through m_Player.
function ForgetPlayer()
{
    m_Player = None;
    bVisible = false;
    m_bReopen = false;
    GotoState('');
}

// Key events of the game's own rose call m_Player.GetKey; a rose without its controller
// takes no keys.
function bool KeyEvent(EInputKey eKey, EInputAction eAction, FLOAT fDelta)
{
    if (Orphaned())
        ForgetPlayer();
    if (m_Player == None)
        return false;
    return Super.KeyEvent(eKey, eAction, fDelta);
}

// The player's team's grenades, as SmartTargetCmdEntries' GEAR_* bits (frag 1, gas 2, flash 4,
// smoke 8): the 8-way wheel's and the command list's grenade orders show the carried types only.
function int TeamGear()
{
    local int n;

    if (m_Player == None || m_Player.m_TeamManager == None)
        return 0;
    if (m_Player.m_TeamManager.HaveRainbowWithGrenadeType(GT_GrenadeFrag)) n = n | 1;
    if (m_Player.m_TeamManager.HaveRainbowWithGrenadeType(GT_GrenadeGas)) n = n | 2;
    if (m_Player.m_TeamManager.HaveRainbowWithGrenadeType(GT_GrenadeFlash)) n = n | 4;
    if (m_Player.m_TeamManager.HaveRainbowWithGrenadeType(GT_GrenadeSmoke)) n = n | 8;
    return n;
}

//-----------------------------------------------------------------------------
// For the subclass
//-----------------------------------------------------------------------------

function string ItemText(int iSub, int iItem)
{
    return "";
}

function bool HasSub(int iItem)     // does this main-level entry open a submenu
{
    return false;
}

function Fire(int iSub, int iItem)
{
}

function bool CanOpen()
{
    if (m_Player == None || m_Player.m_pawn == None || m_Player.Pawn == None || m_Player.m_TeamManager == None)
        return false;
    if (!m_Player.Pawn.IsAlive() || m_Player.bOnlySpectator || m_Player.Level.m_bInGamePlanningActive)
        return false;
    if (m_Player.m_bAMenuIsDisplayed)
        return false;
    return true;
}

//-----------------------------------------------------------------------------
// The contract
//-----------------------------------------------------------------------------

function bool ItemExists(int iSub, int iItem)
{
    if (iItem < 0 || iItem > 3)
        return false;
    return ItemText(iSub, iItem) != "";
}

function bool MenuItemEnabled(int iItem)
{
    return ItemExists(m_iCurrentSubMnuChoice, iItem);
}

// The wheel rule (controls redesign): a wheel offers only what is valid right now. A submenu with
// no entry to show is not a submenu: its main entry never opens it.
function bool SubHasEntries(int iItem)
{
    local int i;

    for (i = 0; i < 4; i++)
    {
        if (ItemText(iItem, i) != "")
            return true;
    }
    return false;
}

// Is there anything on the main level.
function bool AnyEntry()
{
    local int i;

    for (i = 0; i < 4; i++)
    {
        if (ItemText(-1, i) != "")
            return true;
    }
    return false;
}

function bool ItemHasSubMenu(int iItem)
{
    return m_iCurrentSubMnuChoice == -1 && HasSub(iItem) && SubHasEntries(iItem);
}

function bool CurrentItemHasSubMenu()
{
    return ItemHasSubMenu(m_iCurrentMnuChoice);
}

function GotoSubMenu()
{
    m_iCurrentSubMnuChoice = m_iCurrentMnuChoice;
    m_iCurrentMnuChoice = -1;
}

function bool IsValidMenuChoice(int iChoice)
{
    return ItemExists(m_iCurrentSubMnuChoice, iChoice);
}

function SetMenuChoice(int iChoice)
{
    if (iChoice < 0 || iChoice > 3)
        m_iCurrentMnuChoice = -1;
    else if (ItemExists(m_iCurrentSubMnuChoice, iChoice))
        m_iCurrentMnuChoice = iChoice;
    else
        m_iCurrentMnuChoice = -1;   // a hidden entry is no choice: it never fires its neighbour
}

// One mouse-wheel notch: step to the next entry that exists, skipping hidden ones, wrapping at
// both ends (iDir 1 is wheel up, -1 wheel down; with no choice up enters at the first entry and
// down at the last, as the stock rose does).
function WheelStep(int iDir)
{
    local int i, n;

    i = m_iCurrentMnuChoice;
    if (i == -1)
    {
        if (iDir > 0)
            i = -1;
        else
            i = 4;
    }
    for (n = 0; n < 4; n++)
    {
        i += iDir;
        if (i > 3)
            i = 0;
        if (i < 0)
            i = 3;
        if (ItemExists(m_iCurrentSubMnuChoice, i))
        {
            m_iCurrentMnuChoice = i;
            return;
        }
    }
}

function ItemClicked(int iItem)
{
    Fire(m_iCurrentSubMnuChoice, iItem);
}

function ItemRightClicked(int iItem)
{
    Fire(m_iCurrentSubMnuChoice, iItem);
}

// The game calls this when the key goes up while the rose is open.
function NoItemSelected()
{
    if (m_iCurrentMnuChoice == -1)
        return;

    if (ItemHasSubMenu(m_iCurrentMnuChoice))
    {
        m_bReopen = true;
        m_iReopenSub = m_iCurrentMnuChoice;
    }
    else
        Fire(m_iCurrentSubMnuChoice, m_iCurrentMnuChoice);
}

function ActionKeyPressed()
{
    m_bIgnoreNextActionKeyRelease = false;
    if (!bVisible && CanOpen())
        DisplayMenu(true);
}

function ActionKeyReleased()
{
}

// The game's open puts the highlight on the top entry; here nothing is highlighted until the
// mouse moves, so a quick tap does nothing.
function DisplayMenu(bool bDisplay, optional bool bOpen)
{
    if (bDisplay && m_Player != None)
        // m_bSniperMode: an optics-mod sight or a scope; m_bHelmetCameraOn: the zoom of a gun
        // without either (what the pack's R6InputHook reads as aimed).
        m_bOpenedAimed = m_Player.m_bSniperMode || m_Player.m_bHelmetCameraOn;
    Super.DisplayMenu(bDisplay, bOpen);
    if (bDisplay)
    {
        m_iCurrentMnuChoice = -1;
        m_iContactStamp = class'SmartTargetContact'.static.Stamp(m_Player);
        m_bOnlyHit = class'SmartTargetContact'.static.InGrace(m_Player, m_fContactClosedAt);
        m_fNextContactScan = 0.0;
        Opened();
        // Nothing valid to offer (an aimed pistol): the wheel closes at once rather than draw
        // an empty circle.
        if (!AnyEntry())
        {
            log("[SmartTarget] rose closed: no valid entry" @ Class);
            DisplayMenu(false);
        }
    }
}

// Called once per open, after the entries are set up (the gun rose logs its labels here).
function Opened()
{
}

// Under fire: close with no action (a hit, a bullet nearby, a terrorist firing close).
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
        log("[SmartTarget] rose closed by contact:" @ R @ Class);
        m_fContactClosedAt = m_Player.Level.TimeSeconds;
        DisplayMenu(false);
    }
}

// A hidden interaction gets no PostRender, so the reopen after a key-up on a submenu entry
// happens here. Subclasses that tick call Super.Tick.
function Tick(float Delta)
{
    if (Orphaned())
        ForgetPlayer();
    if (m_bReopen)
    {
        m_bReopen = false;
        if (CanOpen())
        {
            DisplayMenu(true);
            if (bVisible && SubHasEntries(m_iReopenSub))
            {
                m_iCurrentSubMnuChoice = m_iReopenSub;
                m_iCurrentMnuChoice = -1;
            }
            else if (bVisible)
            {
                log("[SmartTarget] rose closed: empty sub-wheel" @ Class);
                DisplayMenu(false);
            }
        }
    }
}

// Cancel: the alias SmartRoseCancel closes the rose with no action. So does IK_F24, which the engine sends when the
// window loses the focus or the pad is gone (rs3-pad keys.rs, MENU_CANCEL).
state MenuDisplayed
{
    function bool KeyEvent(EInputKey eKey, EInputAction eAction, FLOAT fDelta)
    {
        if (Orphaned())
            ForgetPlayer();
        if (m_Player == None)
            return false;
        if (eKey == IK_F24 || eKey == m_Player.GetKey("SmartRoseCancel"))
        {
            if (eAction == IST_Press)
                DisplayMenu(false);
            return true;
        }
        // The wheel steps over hidden entries (the stock step stops on one).
        if (eAction == IST_Press && (eKey == IK_MouseWheelUp || eKey == IK_MouseWheelDown))
        {
            if (eKey == IK_MouseWheelUp)
                WheelStep(1);
            else
                WheelStep(-1);
            return true;
        }
        return Super.KeyEvent(eKey, eAction, fDelta);
    }
}

//-----------------------------------------------------------------------------
// Drawing: the game's rose, then the labels where the command rose puts them.
//-----------------------------------------------------------------------------

// Round on a wide screen (see SmartTargetLayout).
function DrawRoseDesVents(Canvas C, int iMnuChoice)
{
    class'SmartTargetLayout'.static.DrawRose(C, self, iMnuChoice);
}

function PostRender(Canvas C)
{
    local int i;
    local float X, Y, W, H;

    if (Orphaned())
        ForgetPlayer();
    CheckContact();
    if (!bVisible || m_Player == None || m_Player.m_TeamManager == None)
        return;
    if (m_Player.m_pawn == None || m_Player.bOnlySpectator)
        return;

    // The game's rose is drawn in m_Color; the command rose has the team colour there.
    m_Color = m_Player.m_TeamManager.GetTeamColor();

    C.UseVirtualSize(true);
    DrawRoseDesVents(C, m_iCurrentMnuChoice);

    C.OrgX = 0;
    C.OrgY = 0;
    C.UseVirtualSize(false);

    // Labels: the highlighted one white, the rest grey, translucent (the HUD's own colours).
    for (i = 0; i < 4; i++)
    {
        if (MenuItemEnabled(i) && m_iCurrentMnuChoice == i)
            C.DrawColor = m_Player.m_TeamManager.Colors.HUDWhite;
        else
            C.DrawColor = m_Player.m_TeamManager.Colors.HUDGrey;
        C.Style = 3;
        class'SmartTargetLayout'.static.LabelBox(C, i, X, Y, W, H);
        DrawTextCenteredInBox(C, ItemText(m_iCurrentSubMnuChoice, i), X, Y, W, H);
    }

    C.OrgX = 0;
    C.OrgY = 0;
}

defaultproperties
{
    bRequiresTick=True
    bActive=True
}
