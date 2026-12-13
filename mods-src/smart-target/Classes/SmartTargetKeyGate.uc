//=============================================================================
// SmartTargetKeyGate: while the command list is up, Escape and Backspace are the list's on every install
// path. The console is a global interaction and hands each key press to the in-game root window before any
// local interaction (the list) sees it; the stock root opens the pause menu on Escape. SmartTargetRoot guards
// that, but a mission that comes in through OpenRVS (SmartTargetActor) keeps the pack's own root. This global
// interaction sits first among the globals (the installer puts it there), so it sees the key before the
// console and hands it to the list, which consumes it. With the list down it passes every key on.
// Shift (the list's Fast toggle, the pad's L3) goes the same way: on the overhaul path something ahead of the
// list takes it (ECT test run, 12-03: "list fast on" never logged), so the gate hands it over first.
// F1-F4 (the TEAM page's chips) go the same way while the TEAM page is up: on the stock path something ahead
// of the list takes F1 (its bind is ShowCompleteHud; no "team tick chip=0").
// The mouse buttons too, on either page: on the overhaul path a right click never reached the TEAM page
// (no "team queued" after it).
// The digits too: the console hands a key to the in-game root window before the list sees it,
// and the root opens the operative selector's window on its key, stock 7, while it is held (1.60
// R6MenuInGameRootWindow.ProcessKeyDown), so a 7 on a page brought a game window up over it. A digit's release
// still goes on (the list lets every digit release go).
// A game window menu (the Windows cursor shows) or the planning map over a page: the gate passes every key on,
// so the menu or the map gets its own keys and clicks; the page closes itself (SmartTargetCmdList.MenuOver).
//=============================================================================
class SmartTargetKeyGate extends Interaction;

var Player m_Viewport;   // the player whose list this guards (set by the installer)

function bool KeyEvent(out EInputKey Key, out EInputAction Action, FLOAT Delta)
{
    local int i;
    local SmartTargetCmdList L;

    if (m_Viewport == None)
        return false;
    if (m_Viewport.bShowWindowsMouse || (m_Viewport.Actor != None && m_Viewport.Actor.Level.m_bInGamePlanningActive))
        return false;
    if (Key != IK_Escape && Key != IK_Backspace && Key != IK_Shift && Key != IK_LeftMouse && Key != IK_RightMouse
        && Key != IK_F1 && Key != IK_F2 && Key != IK_F3 && Key != IK_F4 && (int(Key) < 48 || int(Key) > 57))
        return false;
    for (i = 0; i < m_Viewport.LocalInteractions.Length; i++)
    {
        L = SmartTargetCmdList(m_Viewport.LocalInteractions[i]);
        if (L != None && L.bVisible)
        {
            // F1-F4 are the TEAM page's only; on the LB cascade they stay the game's.
            if ((Key == IK_F1 || Key == IK_F2 || Key == IK_F3 || Key == IK_F4) && !L.m_bTeamPage)
                return false;
            return L.KeyEvent(Key, Action, Delta);
        }
    }
    return false;
}

defaultproperties
{
    bActive=True
}
