//=============================================================================
// SmartTargetComplyProbe: a test-only stand-in for Dynamic Ops' DynamicHUD (game_smart_comply.rs). It
// takes no key while a menu is displayed, as DynamicHUD does, and logs every press and release of V or of
// its own Compliance key: `[ComplyTest] key=<k> action=<press|release> menu=<b>`. CmdComplyProbe_EX installs
// it; nothing in a normal game does.
// It also stands in for DynamicSettings (the Comply order reads the Compliance key from ComplySettingsClass):
// ComplianceKey is the key it waits on, bRuleOn the Compliance rule (Dynamic Ops' Rules[10]); a key other
// than its own is never taken, and with the rule off it takes none (DynamicHUD.KeyEvent's gates).
//=============================================================================
class SmartTargetComplyProbe extends Interaction
    config;

var config EInputKey ComplianceKey;
var config bool bRuleOn;

function bool KeyEvent(EInputKey eKey, EInputAction eAction, FLOAT fDelta)
{
    local bool bMenu;
    local string sKey, sAction;

    if (eKey != ComplianceKey && eKey != IK_V)
        return false;
    bMenu = ViewportOwner != None && R6PlayerController(ViewportOwner.Actor) != None
        && R6PlayerController(ViewportOwner.Actor).m_bAMenuIsDisplayed;
    if (eAction != IST_Press && eAction != IST_Release)
        return eKey == ComplianceKey && bRuleOn && !bMenu;
    sKey = string(GetEnum(enum'EInputKey', eKey));
    if (Left(sKey, 3) == "IK_")
        sKey = Mid(sKey, 3);
    sAction = "release";
    if (eAction == IST_Press)
        sAction = "press";
    log("[ComplyTest] key=" $ sKey @ "action=" $ sAction @ "menu=" $ bMenu);
    return eKey == ComplianceKey && bRuleOn && !bMenu;
}

defaultproperties
{
    bActive=true
    bVisible=false
    ComplianceKey=IK_V
    bRuleOn=true
}
