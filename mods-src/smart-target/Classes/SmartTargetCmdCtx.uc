//=============================================================================
// SmartTargetCmdCtx: what the command cascade and the TEAM page (SmartTargetCmdList) are built for:
// the inputs SmartTargetCascadeRows and SmartTargetTeamRows read. They describe the target and the teams
// with no world reference, so the self-tests build synthetic ones.
//=============================================================================
class SmartTargetCmdCtx extends Object;

// Inputs.
var int    iKind;          // 0 nothing under the crosshair, 1 a door, 2 another target of the query
var bool   bDoorOpen;
var bool   bLocked;
var bool   bFloor;         // the query's target is the floor (a move point)
var int    iGear;          // the team's grenades, SmartTargetCmdEntries GEAR_* bits
var int    iBreach;        // the breach orders the door allows now: bit m for SmartTargetBreach method m
var string sTeam;          // "RED"
var string sWhat;          // the header's target word, e.g. "CLOSED DOOR", "MOVE POINT"
var string sRoe;           // the team's ROE now, e.g. "Assault"
var int    SlotId[4];      // the query's team slots (iTeamActionIDList)
var string SlotLabel[4];
var int    SlotOn[4];      // 1: the slot can be executed now
var int    SubId[16];      // iTeamSubActionsIDList
var string SubLabel[16];

// The command cascade's context (SmartTargetCascadeRows). No page or mode state lives here: small
// mode and the LB-team mode are parameters of the builders.
const CTX_NONE = 0;
const CTX_CLOSED_DOOR = 1;
const CTX_OPEN_DOOR = 2;
const CTX_WINDOW = 3;
const CTX_LADDER = 4;
const CTX_HOSTAGE = 5;
const CTX_TERRORIST = 6;
const CTX_SURRENDERED = 7;
const CTX_BOMB = 8;
const CTX_DEVICE = 9;
const CTX_FLOOR = 10;
const CTX_MEMBER = 11;
const CTX_DYNOPS = 12;
const CTX_CIVILIAN = 13;

var int    iCtx;
var bool   bTrap;          // a trap was found on this door (the trapped-door memory)
var bool   bDynOps;        // Dynamic Ops is running (its HUD is up): Comply and Restrain rows
var bool   bWontFollow;    // an ordinary civilian: the game drops every order given to him
var string sComplyWhy;     // why Comply cannot go out ("" when it can): no key bound, the rule off
var bool   bSelected;      // the aimed operative is in the player's selection
var int    iPlayerSlot;    // the team slot the player leads (0 red, 1 green, 2 gold)
var int    iMemberSlot;    // the aimed operative's team slot

// The TEAM page's inputs (SmartTargetTeamRows), by team slot (0 red, 1 green, 2 gold).
var int    TeamLive[3];    // living members
var int    TeamPlayer[3];  // 1: the player leads it
var int    TeamEscort[3];  // 1: it escorts a hostage
var int    TeamSearch[3];  // 1: it searches (SmartTargetSearch)
var int    TeamHold[3];    // 1: it holds its position
var int    TeamRoe[3];     // EMovementMode: 0 Assault, 1 Infiltrate, 2 Recon
var int    TeamSpeed[3];   // EMovementSpeed: 0 Blitz, 1 Normal, 2 Cautious
var int    TeamSnipHold[3];// 1: its snipers hold fire
var int    TeamSnipers[3]; // its living snipers
var int    iTicks;         // the ticked slots (bit per slot)
var int    iGroup;         // operators in the player's selection
var int    iGroupMask;     // their team slots
var int    iRadio;         // ECT's Radio Silence: 0 ECT not loaded, 1 off, 2 on
// The chip bar, from SmartTargetTeamRows.Chips: 0-2 the teams, 3 ALL, 4 SEL.
var string ChipText[5];
var int    ChipState[5];   // 0 unticked, 1 ticked, 2 greyed, 3 hidden
var string ChipWhy[5];

// Everything the TEAM page's lines and chips depend on: a change rebuilds the page.
function string TeamSignature()
{
    local int ti;
    local string s;

    for (ti = 0; ti < 3; ti++)
        s = s $ TeamLive[ti] $ TeamPlayer[ti] $ TeamEscort[ti] $ TeamSearch[ti] $ TeamHold[ti] $ TeamRoe[ti] $ TeamSpeed[ti]
            $ TeamSnipHold[ti] $ "." $ TeamSnipers[ti] $ "|";
    return s $ iPlayerSlot $ "|" $ iTicks $ "|" $ iGroup $ "|" $ iGroupMask $ "|" $ iRadio;
}

defaultproperties
{
}
