//=============================================================================
// SmartTargetGearRose: the operator's equipment on a rose. Key alias "SmartGearRose". See
// SmartTargetRoseBase for the input contract.
//
//                 top: "Primary: <short name>"
//   left: "Night Vision: On/Off"            right: "Equipment >"
//               bottom: "Secondary: <short name>"
//
//   Equipment > submenu:  left gadget one,  right gadget two (each the item's name)
//
// The layout of the rose UX standard. Each weapon and gadget is labelled with
// the item the operator really carries (a weapon's short name, a gadget's name, as the game's own
// inventory menu shows them); an empty slot, or one with no ammunition left, is not shown and
// cannot be picked. Picking a weapon is the same as its key (SwitchWeapon 1 and 2; gadgets are 3
// and 4). The right slot is the submenu only when both gadgets are usable; with exactly one it is
// that gadget directly, with none it is hidden.
//
// Night Vision is a direct toggle on the left: the pawn's own ToggleNightVision exec, what the
// key calls, labelled with its state. The game ignores that exec while the heartbeat sensor is in
// use (Level.m_bHeartBeatOn), so the entry is hidden then. Any pawn can toggle it otherwise.
//=============================================================================
class SmartTargetGearRose extends SmartTargetRoseBase;

// The pawn carries a usable item in the weapon slot (not empty, ammunition left).
function bool SlotOk(int iSlot)
{
    local R6EngineWeapon W;

    if (m_Player == None || m_Player.m_pawn == None)
        return false;
    W = m_Player.m_pawn.m_WeaponsCarried[iSlot];
    return W != None && W.HasAmmo();
}

// The game's ToggleNightVision does nothing while the heartbeat sensor is up.
function bool NightVisionOk()
{
    return m_Player != None && m_Player.m_pawn != None && !m_Player.Level.m_bHeartBeatOn;
}

function string NightVisionText()
{
    if (m_Player.m_pawn.m_bActivateNightVision)
        return "Night Vision: On";
    return "Night Vision: Off";
}

function string GadgetText(int iSlot)
{
    return Localize(m_Player.m_pawn.m_WeaponsCarried[iSlot].m_NameID, "ID_NAME", "R6Gadgets");
}

function ToggleNV()
{
    if (NightVisionOk())
        m_Player.m_pawn.ToggleNightVision();
}

// Only the right slot opens a submenu, and only with both gadgets usable.
function bool HasSub(int iItem)
{
    return iItem == 1 && SlotOk(2) && SlotOk(3);
}

function string ItemText(int iSub, int iItem)
{
    if (m_Player == None || m_Player.m_pawn == None)
        return "";
    if (iSub == 1)
    {
        // The Equipment submenu: gadget one on the left, gadget two on the right.
        if (!HasSub(1))
            return "";
        if (iItem == 3)
            return GadgetText(2);
        if (iItem == 1)
            return GadgetText(3);
        return "";
    }
    if (iSub != -1)
        return "";
    if (iItem == 0)
    {
        if (SlotOk(0))
            return "Primary: " $ m_Player.m_pawn.m_WeaponsCarried[0].m_WeaponShortName;
        return "";
    }
    if (iItem == 2)
    {
        if (SlotOk(1))
            return "Secondary: " $ m_Player.m_pawn.m_WeaponsCarried[1].m_WeaponShortName;
        return "";
    }
    if (iItem == 3)
    {
        if (NightVisionOk())
            return NightVisionText();
        return "";
    }
    if (iItem == 1)
    {
        if (HasSub(1))
            return "Equipment >";
        if (SlotOk(2))
            return GadgetText(2);
        if (SlotOk(3))
            return GadgetText(3);
    }
    return "";
}

function Fire(int iSub, int iItem)
{
    if (m_Player == None)
        return;
    if (iSub == 1)
    {
        if (!HasSub(1))
            return;
        if (iItem == 3)
            m_Player.SwitchWeapon(3);
        else if (iItem == 1)
            m_Player.SwitchWeapon(4);
        return;
    }
    if (iSub != -1)
        return;
    if (iItem == 0 && SlotOk(0))
        m_Player.SwitchWeapon(1);
    else if (iItem == 2 && SlotOk(1))
        m_Player.SwitchWeapon(2);
    else if (iItem == 3)
        ToggleNV();
    else if (iItem == 1 && !HasSub(1))
    {
        // The right slot is the one usable gadget (ItemText hides it otherwise).
        if (SlotOk(2))
            m_Player.SwitchWeapon(3);
        else if (SlotOk(3))
            m_Player.SwitchWeapon(4);
    }
}

// The labels, once per open, for the game log (docs/devenv.md).
function Opened()
{
    log("[SmartTarget] gear rose labels:"
        @ ItemText(-1, 0) @ "|" @ ItemText(-1, 1) @ "|" @ ItemText(-1, 2) @ "|" @ ItemText(-1, 3)
        @ "||" @ ItemText(1, 3) @ "|" @ ItemText(1, 1));
}

defaultproperties
{
    m_ActionKey="SmartGearRose"
}
