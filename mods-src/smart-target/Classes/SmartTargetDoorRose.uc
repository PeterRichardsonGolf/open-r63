//=============================================================================
// SmartTargetDoorRose: the player's own door actions, as a rose.
//
// SmartTargetCA opens it when Action is held at an unlocked door in reach. It is the game's
// rose look (R6InteractionRoseDesVents) in the same colours as the other roses. The Action
// key is still down when it opens: moving the mouse picks an entry, releasing fires it, and
// releasing with nothing highlighted closes it.
//
//   top:   Open, or Close when the door is open (the game's own player action)
//   right: Ease Open, or Ease Close (the game's GraduallyOpenDoor / GraduallyCloseDoor
//          steps, the same as turning the mouse wheel at the door)
//
// Lock-picking stays the game's own hold on a locked door (a progress bar). Snake cam in the
// Supply Drops pack starts by itself when crouched at the bottom of a door; it has no trigger
// to call, so it is not an entry. Breach charges are placed with the demolition gadget, not
// as a door action.
//=============================================================================
class SmartTargetDoorRose extends SmartTargetRoseBase;

var R6IORotatingDoor m_Door;
var int  m_iEaseSteps;
var bool m_bEaseOpen;
var float m_fEaseAcc;     // seconds banked towards the next step
var float m_fEaseRate;    // steps per second (12 steps in all: 0.2 s, as 12 frames at 60 fps)

function string ItemText(int iSub, int iItem)
{
    local bool bClosed;

    if (iSub != -1)
        return "";
    bClosed = (m_Door == None) || m_Door.m_bIsDoorClosed;
    switch (iItem)
    {
        case 0:
            if (bClosed) return "Open"; else return "Close";
        case 1:
            if (bClosed) return "Ease Open"; else return "Ease Close";
    }
    return "";
}

// Opened by SmartTargetCA when Action is held at a door, not by its own key.
function ActionKeyPressed()
{
}

// The Action key went up: fire the highlighted entry, or just close (SmartTargetCA forwards the
// release because it takes the key first).
function ReleaseFire()
{
    NoItemSelected();
    DisplayMenu(false);
}

function OpenAt(R6IORotatingDoor D)
{
    if (D == None || m_Player == None || bVisible)
        return;
    m_Door = D;
    DisplayMenu(true);
}

function Fire(int iSub, int iItem)
{
    local SmartTargetCA CA;

    if (m_Player == None || m_Door == None || iSub != -1)
        return;

    if (iItem == 0)
    {
        CA = SmartTargetCA(m_Player.m_InteractionCA);
        if (CA != None)
            CA.PlayerDoorAction();
    }
    else if (iItem == 1)
    {
        m_bEaseOpen = m_Door.m_bIsDoorClosed;
        m_iEaseSteps = 12;
        m_fEaseAcc = 1.0 / m_fEaseRate;
    }
}

// The ease steps run over time, as a wheel scroll would: m_fEaseRate steps per second whatever
// the frame rate. A slow frame owes its missed steps, three at most per tick (a hitch must not
// burst the door), and the rest of that debt is dropped.
function Tick(float Delta)
{
    local int m_iEaseCatchUp;

    Super.Tick(Delta);
    if (m_iEaseSteps > 0 && m_Player != None)
    {
        m_fEaseAcc += Delta;
        while (m_iEaseSteps > 0 && m_iEaseCatchUp < 3 && m_fEaseAcc * m_fEaseRate >= 0.99)
        {
            m_iEaseSteps--;
            m_iEaseCatchUp++;
            m_fEaseAcc -= 1.0 / m_fEaseRate;
            if (m_bEaseOpen)
                m_Player.GraduallyOpenDoor();
            else
                m_Player.GraduallyCloseDoor();
        }
        if (m_fEaseAcc * m_fEaseRate > 1.0)
            m_fEaseAcc = 1.0 / m_fEaseRate;
    }
}

defaultproperties
{
    m_ActionKey="Action"
    m_fEaseRate=60.0
    bRequiresTick=True
    bActive=True
}
