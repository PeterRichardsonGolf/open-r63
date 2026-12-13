//=============================================================================
// SmartTargetBreachGun: the breaching shotgun, a gear item carried in item slot 3 or 4.
// The stock M1 pump shotgun (its first-person model, hands, animations and sounds) with the item slots' attach
// points instead of the primary's, not drawn on the body while not in hand, 6 shells loaded and 6 spare (a pump gun counts its spare ammo in shells), 6 more
// for the same item in both slots, and frangible shells (SmartTargetAmmoBreach). It stays a shotgun (weapon type 3)
// for the door zone rule. With our mod absent a plan that names it drops it with the stock warning.
//=============================================================================
class SmartTargetBreachGun extends BuckShotgunM1;

// As R6Gadget.SetHoldAttachPoint: group 3 on TagItemBack1, group 4 on TagItemBack2 (the stock shotgun keeps TagBack,
// the primary's own place).
function SetHoldAttachPoint()
{
    if (m_InventoryGroup == 4)
        m_HoldAttachPoint = 'TagItemBack2';
    else
        m_HoldAttachPoint = 'TagItemBack1';
}

// As R6Gadget.GiveMoreAmmo: the same item in both slots gives more shells.
function GiveMoreAmmo()
{
    AddExtraClip();
}

defaultproperties
{
    // R6Rainbow.ReceivedWeapons copies m_HoldAttachPoint2 into m_HoldAttachPoint for group 4 (None on a stock shotgun).
    m_HoldAttachPoint="TagItemBack1"
    m_HoldAttachPoint2="TagItemBack2"
    m_NameID="BreachingShotgun"
    m_iClipCapacity=6
    m_iNbOfClips=6
    m_iNbOfExtraClips=6
    m_pBulletClass=Class'SmartTarget.SmartTargetAmmoBreach'
    // Not drawn on the body while not in hand, as the stock
    // heartbeat sensor and demolitions gadgets (R6Pawn hides it when given, R6Rainbow on a switch away; the draw
    // shows it).
    m_bHiddenWhenNotInUse=true
}
