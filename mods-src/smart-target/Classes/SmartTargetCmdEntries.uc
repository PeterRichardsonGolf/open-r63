//=============================================================================
// SmartTargetCmdEntries: what the 8-way door wheel offers, decided in one place
// Pure functions over the door's state and the team's gear bits.
//
//   Stock orders keep the stock rose's directions: up 0, right 2, down 4, left 6. Their labels are
//   the game's own (R6Menu.int, RDVOrder) and their ids the stock eDoorCircumstantialAction values.
//   New orders sit on the diagonals: Stack Up up-right (1), ROE up-left (7). Sectors 3 and 5 (Hot
//   Breach, On My Grenade) stay empty until phase 1b.
//   A grenade submenu lists the carried types only, in the stock order Frag, Gas, Flash, Smoke.
//=============================================================================
class SmartTargetCmdEntries extends Object abstract;

const GEAR_FRAG = 1;
const GEAR_GAS = 2;
const GEAR_FLASH = 4;
const GEAR_SMOKE = 8;
const GEAR_CHARGE = 16;
const GEAR_SHOTGUN = 32;
const GEAR_SNAKE = 64;
const GEAR_HBS = 128;

const SEC_STACK = 1;
const SEC_ROE = 7;

static function string Order(string sKey)
{
    return Localize("RDVOrder", sKey, "R6Menu");
}

static function string RoeLabel(string sMode)
{
    return "ROE:" @ sMode;
}

static function bool IsGrenadeSector(int i)
{
    return i == 4 || i == 6;
}

// The sector's label, "" when empty. Sector 7 returns "ROE": the caller shows RoeLabel(live mode).
static function string DoorSector(int i, bool bDoorOpen, int iGear)
{
    if (IsGrenadeSector(i) && DoorSubCount(i, bDoorOpen, iGear) == 0)
        return "";
    switch (i)
    {
        case 0: if (bDoorOpen) return Order("Order_Close"); return Order("Order_Open");
        case 1: return "Stack Up";
        case 2: if (bDoorOpen) return Order("Order_Clear"); return Order("Order_OpenClear");
        case 4: if (bDoorOpen) return Order("Order_Grenade"); return Order("Order_OpenGrenade");
        case 6: if (bDoorOpen) return Order("Order_GrenadeClear"); return Order("Order_OpenGrenadeClear");
        case 7: return "ROE";
    }
    return "";
}

// The carried grenade types, in stock order: the k-th one's stock sub-id (9..12), or -1.
static function int GrenadeSubId(int k, int iGear)
{
    local int Bit, Id, n;

    for (Id = 9; Id <= 12; Id++)
    {
        Bit = 1 << (Id - 9);
        if ((iGear & Bit) != 0)
        {
            if (n == k)
                return Id;
            n++;
        }
    }
    return -1;
}

static function int DoorSubCount(int i, bool bDoorOpen, int iGear)
{
    local int n;

    if (!IsGrenadeSector(i))
        return 0;
    while (GrenadeSubId(n, iGear) != -1)
        n++;
    return n;
}

static function string DoorSub(int i, int k, bool bDoorOpen, int iGear)
{
    switch (GrenadeSubId(k, iGear))
    {
        case 9: return Order("Order_FragGrenade");
        case 10: return Order("Order_GasGrenade");
        case 11: return Order("Order_FlashGrenade");
        case 12: return Order("Order_SmokeGrenade");
    }
    return "";
}

// The stock eDoorCircumstantialAction for a sector: closed 1/2/3/4, open 5/6/7/8 at sectors 0/2/4/6;
// -1 for our own entries (Stack Up, ROE) and empty sectors.
static function int DoorAction(int i, bool bDoorOpen)
{
    local int Base;

    if (i != 0 && i != 2 && i != 4 && i != 6)
        return -1;
    Base = 1;
    if (bDoorOpen)
        Base = 5;
    return Base + i / 2;
}

static function int DoorSubAction(int i, int k, bool bDoorOpen, int iGear)
{
    if (!IsGrenadeSector(i))
        return -1;
    return GrenadeSubId(k, iGear);
}

// Stack & Check's look at a door: the snake cam when the team has one, else the
// heartbeat sensor when a member carries one, else the front man eases the door a crack. A locked
// door is not checked: "none" (the wheel's entries handle it).
static function string CheckMethod(bool bSnake, bool bHbs, bool bLocked)
{
    if (bLocked)
        return "none";
    if (bSnake)
        return "snake";
    if (bHbs)
        return "hbs";
    return "crack";
}

//-----------------------------------------------------------------------------
// The self test (crates/rs3-launch/tests/game_smart_cmd_wheel.rs). No world state.
//-----------------------------------------------------------------------------

static function string Row(bool bDoorOpen, int iGear, int iFrom, int iTo)
{
    local int i;
    local string S, L;

    for (i = iFrom; i <= iTo; i++)
    {
        L = DoorSector(i, bDoorOpen, iGear);
        if (i == SEC_ROE && L != "")
            L = RoeLabel("Assault");
        if (DoorSubCount(i, bDoorOpen, iGear) >= 2)
            L = L $ ">";
        if (S != "")
            S = S $ " ";
        S = S $ i $ "=" $ L;
    }
    return S;
}

static function string Subs(int i, bool bDoorOpen, int iGear)
{
    local int k;
    local string S;

    for (k = 0; k < DoorSubCount(i, bDoorOpen, iGear); k++)
    {
        if (k > 0)
            S = S $ "|";
        S = S $ DoorSub(i, k, bDoorOpen, iGear);
    }
    return S;
}

static function SelfTest()
{
    local int All;

    All = GEAR_FRAG | GEAR_GAS | GEAR_FLASH | GEAR_SMOKE;
    log("[SmartTarget] wheel-test door closed all:" @ Row(false, All, 0, 7));
    log("[SmartTarget] wheel-test door open all:" @ Row(true, All, 0, 7));
    log("[SmartTarget] wheel-test door closed flash only:" @ Row(false, GEAR_FLASH, 4, 4) @ "subs=" $ Subs(4, false, GEAR_FLASH));
    log("[SmartTarget] wheel-test door closed none:" @ Row(false, 0, 4, 4) @ Row(false, 0, 6, 6));
    log("[SmartTarget] wheel-test door subs closed all 6:" @ Subs(6, false, All));
    log("[SmartTarget] wheel-test door action 2 closed:" @ DoorAction(2, false) @ DoorSubAction(2, 0, false, All));
    log("[SmartTarget] wheel-test door action 6 closed sub 0 flash only:" @ DoorAction(6, false) @ DoorSubAction(6, 0, false, GEAR_FLASH));
    log("[SmartTarget] wheel-test door action 4 open sub 1 all:" @ DoorAction(4, true) @ DoorSubAction(4, 1, true, All));
    log("[SmartTarget] wheel-test door action 1 closed:" @ DoorAction(1, false) @ DoorSubAction(1, 0, false, All));
    log("[SmartTarget] wheel-test check snake 1 hbs 1 locked 0:" @ CheckMethod(true, true, false));
    log("[SmartTarget] wheel-test check snake 0 hbs 1 locked 0:" @ CheckMethod(false, true, false));
    log("[SmartTarget] wheel-test check snake 0 hbs 0 locked 0:" @ CheckMethod(false, false, false));
    log("[SmartTarget] wheel-test check snake 0 hbs 0 locked 1:" @ CheckMethod(false, false, true));
}

defaultproperties
{
}
