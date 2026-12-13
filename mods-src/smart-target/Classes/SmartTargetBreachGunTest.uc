//=============================================================================
// SmartTargetBreachGunTest: test scaffolding for the breaching shotgun's tests (game_breach_gun.rs). Nothing in a
// normal game calls it. Every line starts with "[GunTest]".
//   CmdBreachGunProbe_EX  logs every live Rainbow's weapons: class, group, attach point, state, shells; for a breaching
//                         shotgun also the pawn's sound table for its slot ("[GunTest] sounds ...")
//   CmdGearListProbe_EX   builds the stock gear room's equipment list and logs its gadget descriptions (name, icon)
//   CmdPawnKit_EX         logs every Rainbow's item strings and slot 3 / 4 classes
//   CmdGunRange_EX        logs a pellet's kill energy at 1 m and 8 m for the breaching shells and stock buckshot
//                         (R6Bullet.RangeConversion on the classes' own numbers)
//   CmdGunDummy_EX        the nearest live terrorist, 100 uu behind the test door on the far side from the player,
//                         held still; logs his health
//   CmdGunDummyProbe_EX   logs the dummy's health
//   CmdGunAimLeaf_EX      the player aimed at the test door's leaf, away from its zones (lateral 64, 40 over the centre)
//   CmdKitBreachGun_EX    the first AI member of the player's team gets the breaching shotgun in item slot 4
//   CmdKitBreachGun2_EX   the same for the second AI member
//   CmdKitBreachGunSelf_EX the breaching shotgun into the PLAYER's item slot 4 and in his hands (the test list has no gear room)
//   CmdGunOneShell_EX     every breaching shotgun of the player's team: 1 shell loaded, none spare
//   CmdGunOneShellSpare_EX  every breaching shotgun of the player's team: 1 shell loaded, 6 spare
//=============================================================================
class SmartTargetBreachGunTest extends Object abstract;

var string m_sDummy;

static function string W(R6EngineWeapon X)
{
    if (X == None)
        return "none";
    return string(X.Class.Name) @ "grp=" $ X.m_InventoryGroup @ "type=" $ int(X.m_eWeaponType) @ "hold=" $ X.m_HoldAttachPoint
        @ "state=" $ X.GetStateName() @ "clip=" $ X.NumberOfBulletsLeftInClip() @ "clips=" $ X.GetNbOfClips() @ "ammo=" $ X.HasAmmo()
        @ "hidden=" $ X.bHidden @ "fp=" $ FirstPerson(X);
}

// Whether the weapon has its first-person hands and weapon (a weapon given in the mission gets them only when the gear
// path's ReceivedWeapons part runs for it; fix pass 4: breaching shot gun is not pulling out).
static function string FirstPerson(R6EngineWeapon X)
{
    if (R6Weapons(X) == None)
        return "n/a";
    return (R6Weapons(X).m_FPHands != None) $ "/" $ (R6Weapons(X).m_FPWeapon != None);
}

static function Probe(SmartTargetCA CA)
{
    local R6Rainbow R;
    local int g;

    foreach CA.m_Player.DynamicActors(class'R6Rainbow', R)
    {
        if (!R.IsAlive())
            continue;
        log("[GunTest] probe" @ R.Name @ "player=" $ R.m_bIsPlayer @ "cur=" $ R.m_iCurrentWeapon @ "changing=" $ R.m_bChangingWeapon
            @ "reloading=" $ R.m_bReloadingWeapon @ "lock=" $ (R6PlayerController(R.Controller) != None && R6PlayerController(R.Controller).m_bLockWeaponActions)
            @ "engine_is_slot4=" $ (R.EngineWeapon != None && R.EngineWeapon == R.m_WeaponsCarried[3]) @ "engine=[" $ W(R.EngineWeapon) $ "]");
        for (g = 0; g < 4; g++)
        {
            if (R.m_WeaponsCarried[g] != None)
                log("[GunTest] probe" @ R.Name @ "slot" $ (g + 1) @ "[" $ W(R.m_WeaponsCarried[g]) $ "]");
            if (R.m_WeaponsCarried[g] != None && R.m_WeaponsCarried[g].IsA('SmartTargetBreachGun'))
                log("[GunTest] sounds" @ R.Name @ "slot" $ (g + 1) @ Sounds(R, g, R.m_WeaponsCarried[g].Class));
        }
    }
}

// What the pawn's sound table (its controller's R6PawnReplicationInfo, filled per slot by the stock AssignSound) holds for
// slot g against the weapon class's own sounds: the fire sound the game plays for that slot, and whether all thirteen
// per-slot sounds AssignSound copies match the class.
static function string Sounds(R6Rainbow R, int g, class<R6EngineWeapon> C)
{
    local R6PawnReplicationInfo P;
    local bool b;

    if (R.Controller == None || R.Controller.m_PawnRepInfo == None)
        return "pri=None";
    P = R.Controller.m_PawnRepInfo;
    b = P.m_TriggerSnd[g] == C.default.m_TriggerSnd && P.m_SingleFireStereoSnd[g] == C.default.m_SingleFireStereoSnd
        && P.m_SingleFireEndStereoSnd[g] == C.default.m_SingleFireEndStereoSnd && P.m_BurstFireStereoSnd[g] == C.default.m_BurstFireStereoSnd
        && P.m_FullAutoStereoSnd[g] == C.default.m_FullAutoStereoSnd && P.m_FullAutoEndStereoSnd[g] == C.default.m_FullAutoEndStereoSnd
        && P.m_ReloadSnd[g] == C.default.m_ReloadSnd && P.m_ReloadEmptySnd[g] == C.default.m_ReloadEmptySnd
        && P.m_EmptyMagSnd[g] == C.default.m_EmptyMagSnd && P.m_ShellSingleFireSnd[g] == C.default.m_ShellSingleFireSnd
        && P.m_ShellBurstFireSnd[g] == C.default.m_ShellBurstFireSnd && P.m_ShellFullAutoSnd[g] == C.default.m_ShellFullAutoSnd
        && P.m_ShellEndFullAutoSnd[g] == C.default.m_ShellEndFullAutoSnd;
    return "fire=" $ P.m_SingleFireStereoSnd[g] @ "want=" $ C.default.m_SingleFireStereoSnd @ "reload=" $ P.m_ReloadSnd[g]
        @ "all_match=" $ b;
}

static function PawnKit(SmartTargetCA CA)
{
    local R6Rainbow R;

    foreach CA.m_Player.DynamicActors(class'R6Rainbow', R)
        log("[GunTest] kit" @ R.Name @ "player=" $ R.m_bIsPlayer @ "item1=" $ R.m_szPrimaryItem @ "item2=" $ R.m_szSecondaryItem
            @ "slot3=" $ R.m_WeaponsCarried[2] @ "slot4=" $ R.m_WeaponsCarried[3]);
}

static function GearList(SmartTargetCA CA)
{
    local WindowConsole C;
    local R6MenuEquipmentDetailControl D;
    local class<R6GadgetDescription> G;
    local int i;

    C = WindowConsole(CA.ViewportOwner.Console);
    if (C == None || C.Root == None)
    {
        log("[GunTest] gear list: no root");
        return;
    }
    D = R6MenuEquipmentDetailControl(C.Root.CreateWindow(class'R6MenuEquipmentDetailControl', 430, 60, 189, 339, C.Root));
    if (D == None)
    {
        log("[GunTest] gear list: no control");
        return;
    }
    log("[GunTest] gear list gadgets=" $ D.m_AGadgets.Length);
    for (i = 0; i < D.m_AGadgets.Length; i++)
    {
        G = class<R6GadgetDescription>(D.m_AGadgets[i]);
        log("[GunTest] gear gadget" @ i @ G @ "name=" $ Localize(G.default.m_NameID, "ID_NAME", "R6Gadgets") @ "own_name=" $ Localize(G.default.m_NameID, "ID_NAME", "SmartTarget", true)
            @ "class=" $ G.default.m_ClassName @ "icon=" $ G.default.m_2DMenuTexture @ "region=" $ G.default.m_2dMenuRegion.X $ "," $ G.default.m_2dMenuRegion.Y
            $ "," $ G.default.m_2dMenuRegion.W $ "," $ G.default.m_2dMenuRegion.H);
    }
    D.HideWindow();
}

static function float Energy(class<R6Bullet> B, float fMetres)
{
    return FMax(float(B.default.m_iEnergy) - (fMetres * fMetres * B.default.m_fRangeConversionConst + B.default.m_fRangeConversionConst), 15.0);
}

static function Range()
{
    local class<R6Bullet> Stock, Ours;

    Stock = class<R6Bullet>(DynamicLoadObject("R6Weapons.ammo12gaugeBuck", class'Class'));
    Ours = class'SmartTargetAmmoBreach';
    log("[GunTest] range stock_1m=" $ int(Energy(Stock, 1.0)) @ "stock_8m=" $ int(Energy(Stock, 8.0)) @ "ours_1m=" $ int(Energy(Ours, 1.0))
        @ "ours_8m=" $ int(Energy(Ours, 8.0)) @ "stock_pen=" $ Stock.default.m_iPenetrationFactor @ "ours_pen=" $ Ours.default.m_iPenetrationFactor
        @ "gun_bullet=" $ class'SmartTargetBreachGun'.default.m_pBulletClass);
}

static function R6Terrorist Dummy(SmartTargetCA CA)
{
    local R6Terrorist T;

    foreach CA.m_Player.DynamicActors(class'R6Terrorist', T)
        if (string(T.Name) == default.m_sDummy)
            return T;
    return None;
}

static function PlaceDummy(SmartTargetCA CA)
{
    local R6Terrorist T, Best;
    local R6IORotatingDoor D;
    local vector n, v;
    local float f, fBest;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    fBest = 1000000.0;
    foreach CA.m_Player.DynamicActors(class'R6Terrorist', T)
    {
        if (!T.IsAlive())
            continue;
        f = VSize(T.Location - D.Location);
        if (f < fBest)
        {
            fBest = f;
            Best = T;
        }
    }
    if (Best == None)
        return;
    n = class'SmartTargetDoorKit'.static.IntoRoom(D, CA.m_Player.m_pawn.Location);
    v = D.Location + 64.0 * class'SmartTargetDoorKit'.static.LatchDir(D) + 100.0 * n;
    v.Z = D.Location.Z - 114.0 + Best.CollisionHeight + 4.0;
    default.m_sDummy = string(Best.Name);
    log("[GunTest] dummy" @ Best.Name @ "placed=" $ Best.SetLocation(v) @ "health=" $ int(Best.m_eHealth) @ "alive=" $ Best.IsAlive());
    if (Best.Controller != None)
        Best.Controller.GotoState('');
}

static function DummyProbe(SmartTargetCA CA)
{
    local R6Terrorist T;

    T = Dummy(CA);
    if (T != None)
        log("[GunTest] dummy_probe" @ T.Name @ "health=" $ int(T.m_eHealth) @ "alive=" $ T.IsAlive());
}

static function AimLeaf(SmartTargetCA CA)
{
    local R6IORotatingDoor D;
    local vector Z;
    local rotator R;

    D = CA.m_BreachTestDoor;
    if (D == None)
        return;
    Z = D.Location + 64.0 * class'SmartTargetDoorZone'.static.LeafDir(D) + vect(0,0,40);
    R = rotator(Z - (CA.m_Player.m_pawn.Location + CA.m_Player.m_pawn.EyePosition()));
    CA.m_Player.SetRotation(R);
    CA.m_Player.ClientSetRotation(R);
    CA.m_Player.m_pawn.SetRotation(R);
    if (CA.m_Player.m_pawn.EngineWeapon != None)
        CA.m_Player.m_pawn.EngineWeapon.FullCurrentClip();
    log("[GunTest] aim leaf door=" $ D.Name @ "set=" $ R);
}

// The pawn's sound table for item slot 4 (index 3) set to the breaching shotgun's sounds, the stock way: at mission start
// R6PlayerController.ServerReadyToLoadWeaponSound fills each slot of every Rainbow's R6PawnReplicationInfo through
// ClientSetWeaponSound (AssignSound). A weapon given later keeps the replaced item's sounds, so the shotgun fired with the
// grenade's explosion (our Bank cards: the smoke grenade's hiss on every shot; Island: a frag's).
static function KitSounds(SmartTargetCA CA, R6Rainbow R)
{
    if (CA.m_Player == None || R.Controller == None || R.Controller.m_PawnRepInfo == None || R.m_WeaponsCarried[3] == None)
        return;
    CA.m_Player.ClientSetWeaponSound(R.Controller.m_PawnRepInfo, R.m_WeaponsCarried[3].Class, 3);
}

static function KitAI(SmartTargetCA CA, int k)
{
    local R6Rainbow R;

    R = class'SmartTargetBreachTest'.static.AiMember(CA, k);
    if (R == None)
        return;
    if (R.m_WeaponsCarried[3] != None)
    {
        R.m_WeaponsCarried[3].Destroy();
        R.m_WeaponsCarried[3] = None;
    }
    R.ServerGivesWeaponToClient("SmartTarget.SmartTargetBreachGun", 4);
    KitSounds(CA, R);
    CA.m_Player.m_TeamManager.UpdateTeamGrenadeStatus();
    log("[GunTest] kit ai" @ R.Name @ "slot4=[" $ W(R.m_WeaponsCarried[3]) $ "]");
}

// The breaching shotgun into the PLAYER's item slot 4 and in his hands (the test list has no gear room): the zone rule and
// the indicator want a shotgun in hand.
static function KitSelf(SmartTargetCA CA)
{
    local R6Rainbow R;
    local R6EngineWeapon X;

    R = R6Rainbow(CA.m_Player.Pawn);
    if (R == None)
        return;
    CA.m_bTestKit = true;
    X = R.m_WeaponsCarried[3];
    // Fix pass 6 (shotgun not coming out of stowage on the tests that keep the mission): run again, the kit
    // destroyed the breaching shotgun of the last test IN HIS HANDS and switched to a new one. A destroyed weapon has no
    // first-person hands, so its DiscardWeapon state never ends (R6Weapons.DiscardWeapon waits for the hands'
    // FirstPersonAnimOver) and the weapon lock stays on. A breaching shotgun already in slot 4 is kept (the ammo aid fills
    // it) and only brought up; any other weapon in his hands is never destroyed.
    if (X != None && !X.bDeleteMe && X.IsA('SmartTargetBreachGun'))
    {
        if (R.EngineWeapon != X)
            CA.m_Player.SwitchWeapon(4);
        log("[GunTest] kit self" @ R.Name @ "slot4=[" $ W(X) $ "] kept=True in_hand=" $ (R.EngineWeapon == X));
        return;
    }
    if (X != None && X == R.EngineWeapon)
    {
        log("[GunTest] kit self" @ R.Name @ "refused: slot 4 holds" @ X.Class.Name @ "in his hands");
        // On screen too: the tester sees why the breaching shotgun did not come (fix round 1).
        CA.m_Player.ClientMessage("Test kit: no breaching shotgun given, slot 4 holds" @ X.Class.Name @ "in your hands; switch weapon and rerun the step");
        return;
    }
    if (R.m_WeaponsCarried[3] != None)
    {
        R.m_WeaponsCarried[3].Destroy();
        R.m_WeaponsCarried[3] = None;
    }
    R.ServerGivesWeaponToClient("SmartTarget.SmartTargetBreachGun", 4);
    // The part of R6Rainbow.ReceivedWeapons that runs for each weapon at mission start (the gear path), for this one: its
    // attach point, its initialization and, for the player, the first-person hands and weapon. Without it nothing is in
    // his hands (breaching shot gun is not pulling out) and R6Weapons.PawnIsMoving reads a None m_FPHands.
    X = R.m_WeaponsCarried[3];
    if (X != None)
    {
        X.m_HoldAttachPoint = X.m_HoldAttachPoint2;
        R.AttachWeapon(X, X.m_HoldAttachPoint);
        X.WeaponInitialization(R);
        if (R.IsLocallyControlled() && R.m_bIsPlayer)
            X.LoadFirstPersonWeapon(R);
    }
    KitSounds(CA, R);
    CA.m_Player.m_TeamManager.UpdateTeamGrenadeStatus();
    CA.m_Player.SwitchWeapon(4);
    log("[GunTest] kit self" @ R.Name @ "slot4=[" $ W(R.m_WeaponsCarried[3]) $ "]");
}

static function Shells(SmartTargetCA CA, int iSpare)
{
    local R6RainbowTeam T;
    local int i, g;
    local R6EngineWeapon X;

    T = CA.m_Player.m_TeamManager;
    for (i = 0; i < T.m_iMemberCount; i++)
        for (g = 2; g < 4; g++)
        {
            if (T.m_Team[i] == None)
                continue;
            X = T.m_Team[i].m_WeaponsCarried[g];
            if (X != None && X.IsA('SmartTargetBreachGun'))
            {
                X.m_iNbBulletsInWeapon = 1;
                R6Weapons(X).m_iCurrentNbOfClips = iSpare;
                log("[GunTest] shells" @ T.m_Team[i].Name @ "[" $ W(X) $ "]");
            }
        }
}

static function bool Run(SmartTargetCA CA, string N)
{
    if (N ~= "CmdBreachGunProbe_EX") Probe(CA);
    else if (N ~= "CmdGearListProbe_EX") GearList(CA);
    else if (N ~= "CmdPawnKit_EX") PawnKit(CA);
    else if (N ~= "CmdGunRange_EX") Range();
    else if (N ~= "CmdGunDummy_EX") PlaceDummy(CA);
    else if (N ~= "CmdGunDummyProbe_EX") DummyProbe(CA);
    else if (N ~= "CmdGunAimLeaf_EX") AimLeaf(CA);
    else if (N ~= "CmdKitBreachGun_EX") KitAI(CA, 0);
    else if (N ~= "CmdKitBreachGun2_EX") KitAI(CA, 1);
    else if (N ~= "CmdKitBreachGunSelf_EX") KitSelf(CA);
    else if (N ~= "CmdGunOneShell_EX") Shells(CA, 0);
    else if (N ~= "CmdGunOneShellSpare_EX") Shells(CA, 6);
    else
        return false;
    return true;
}

defaultproperties
{
}
