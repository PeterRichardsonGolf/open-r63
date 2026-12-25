//=============================================================================
// SmartTargetAck: how an on-screen acknowledgement line rings the pad.
// The line the player reads is classified once, here, so the text and the pulse cannot drift.
//   sent     an order went out (move, stack, hold, cover, tag, fall in)
//   breach   an order that opens a door onto the room
//   refused  the order did not go out (nothing to act on, selection in the way)
//   none     not an order: selection changes
//=============================================================================
class SmartTargetAck extends Object abstract;

const BIT_SENT = 128;
const BIT_REFUSED = 256;
const BIT_BREACH = 512;

// The orders that open a door onto the room, in the game's own order wording (Open & Clear, the grenade and
// breach orders, Clear at an open door) and the older smart-command wording ("Open and ...").
static function bool OpensRoom(string S)
{
    return Left(S, 8) == "Open and" || Left(S, 12) == "Open & Clear" || Left(S, 21) == "Open, Grenade & Clear"
        || Left(S, 15) == "Grenade & Clear" || Left(S, 6) == "Breach" || Left(S, 7) == "Shotgun"
        || Left(S, 12) == "Peek & Clear" || Left(S, 17) == "Ease Open & Clear" || Left(S, 13) == "On My Grenade" || S == "Clear";
}

static function string KindOf(string S)
{
    if (Left(S, 3) == "No " || Left(S, 4) == "Not " || Left(S, 9) == "Civilian:")
        return "refused";
    if (OpensRoom(S))
        return "breach";
    if (Left(S, 5) == "Clear")
        return "refused";
    if (Left(S, 8) == "Selected" || Left(S, 10) == "Deselected" || Left(S, 9) == "Selection" || (Left(S, 5) == "Team " && InStr(S, "selected") >= 0))
        return "none";
    return "sent";
}

static function int BitOf(string sKind)
{
    if (sKind == "sent")
        return BIT_SENT;
    if (sKind == "refused")
        return BIT_REFUSED;
    if (sKind == "breach")
        return BIT_BREACH;
    return 0;
}

// The hand signal a team mate plays for an order (R6Rainbow.eComAnimation): 1 follow me, 2 cover,
// 3 go, 4 regroup, 5 hold. 0: none (a refusal, a selection, a tag).
static function int SignalOf(string S)
{
    if (KindOf(S) == "refused" || KindOf(S) == "none")
        return 0;
    if (OpensRoom(S) || Left(S, 4) == "Move" || Left(S, 8) ~= "Stack up" || Left(S, 13) == "Stack & Check" || Left(S, 9) == "Team Move")
        return 3;
    if (Left(S, 5) == "Cover")
        return 2;
    if (Left(S, 4) == "Hold" || Left(S, 10) == "Team holds")
        return 5;
    if (Left(S, 6) == "Follow" || Left(S, 12) == "Team follows")
        return 1;
    if (Left(S, 7) == "Fall in")
        return 4;
    return 0;
}

// Self-test rows (game_breach.rs): the order wording's pulse kind and hand signal.
static function SelfTest()
{
    log("[SmartTarget] ack-test Open & Clear:" @ KindOf("Open & Clear") @ SignalOf("Open & Clear"));
    log("[SmartTarget] ack-test Breach Charge & Clear:" @ KindOf("Breach Charge & Clear") @ SignalOf("Breach Charge & Clear"));
    log("[SmartTarget] ack-test Clear:" @ KindOf("Clear") @ SignalOf("Clear"));
    log("[SmartTarget] ack-test Stack Up:" @ KindOf("Stack Up") @ SignalOf("Stack Up"));
    log("[SmartTarget] ack-test Stack & Check:" @ KindOf("Stack & Check") @ SignalOf("Stack & Check"));
    log("[SmartTarget] ack-test Stack & Check for Traps:" @ KindOf("Stack & Check for Traps") @ SignalOf("Stack & Check for Traps"));
    log("[SmartTarget] ack-test Ease Open & Clear:" @ KindOf("Ease Open & Clear") @ SignalOf("Ease Open & Clear"));
    log("[SmartTarget] ack-test Not Breach Charge & Clear:" @ KindOf("Not Breach Charge & Clear") @ SignalOf("Not Breach Charge & Clear"));
    log("[SmartTarget] ack-test Clear selection:" @ KindOf("Clear selection") @ SignalOf("Clear selection"));
    log("[SmartTarget] ack-test Civilian:" @ KindOf(class'SmartTargetCascadeRows'.static.WontFollow()) @ SignalOf(class'SmartTargetCascadeRows'.static.WontFollow()));
}

static function string SignalName(int iSignal)
{
    switch (iSignal)
    {
        case 1: return "COM_FollowMe";
        case 2: return "COM_Cover";
        case 3: return "COM_Go";
        case 4: return "COM_Regroup";
        case 5: return "COM_Hold";
    }
    return "";
}
