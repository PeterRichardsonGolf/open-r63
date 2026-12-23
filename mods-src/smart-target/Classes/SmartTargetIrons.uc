//=============================================================================
// SmartTargetIrons: Community Edition 2.6's backup iron sights.
//
//  - Some guns have a tall optic where the pack puts the irons. Those of the table below get them on a
//    45 degree rail at the right side, with the eye point of the canted aim that belongs to it.
//  - On every gun with irons the hands stay still while it is canted, as with the pack's backup red dot.
//  - A pistol gets no irons: the gear screen does not offer them, and an earlier choice puts none on.
//
// The pack's files stay as they are and it is no compile dependency: its own variables are read and
// written as text. In another mod profile (no OpticsBackupSettings, new in 2.6) this actor goes away.
//
// The front sight is taken from the optic: the weapon classes of the listed guns put their own numbers
// back on every tick for as long as the optic has a front sight, and start the aim move again with it.
//=============================================================================
class SmartTargetIrons extends Actor;

struct Fit
{
    var string Gun;                   // start of the weapon's class path, "R6AKM."
    var vector Front, Rear, Eye;      // from the sight bone; the eye point of the canted aim
    var vector RailAt, RailScale;
};
var Fit Fits[2];
var rotator RailTurn;

// One per weapon slot. Optic: the one whose irons are done, whatever was done with them.
// Front and Rail: only on a listed gun.
struct Slot
{
    var Actor Optic, Front, Rail;
    var string sFront;                // the front sight as the optic names it
    var Actor Flip;                   // a flip magnifier, and its mesh for the irons
    var StaticMesh InLine;
};
var Slot Slots[2];

var PlayerController m_PC;           // the planning screen has one of another class than a mission

// The gear screen's sight panel for a pistol: its hidden row while it is open. Also the sidearm the panel was
// last opened for.
var UWindowWindow m_Row;
var float m_RowStep;
var string m_sGun;
var bool m_bPistol;

function PostBeginPlay()
{
    Super.PostBeginPlay();
    // A dedicated server has no player whose view this is about.
    if (Level.NetMode == NM_DedicatedServer || DynamicLoadObject("optics20_d.OpticsBackupSettings", class'Class', true) == None)
    {
        Destroy();
        return;
    }
    log("[SmartTarget] irons: backup sights watched");
}

event Tick(float Delta)
{
    local PlayerController P;
    local R6Pawn Pawn;
    local int i;

    if (m_PC == None || m_PC.bDeleteMe || Viewport(m_PC.Player) == None)
    {
        m_PC = None;
        foreach DynamicActors(class'PlayerController', P)
            if (Viewport(P.Player) != None)
            {
                m_PC = P;
                // An actor ticks after its owner: a sight chosen in this frame is seen in this frame.
                SetOwner(P);
                break;
            }
        if (m_PC == None)
            return;
    }
    FitPanel();
    Pawn = R6Pawn(m_PC.Pawn);
    for (i = 0; i < 2; i++)
    {
        if (Pawn == None)
            Drop(i);
        else
            Watch(i, R6Weapons(Pawn.m_WeaponsCarried[i]));
    }
}

//----------------------------------------------------------------------------- the guns

function Watch(int i, R6Weapons W)
{
    local Actor G;
    local int f;

    if (W != None && !W.bDeleteMe && W.m_FPWeapon != None)
        G = W.m_SelectedWeaponGadget;
    if (G == None || G.bDeleteMe)
    {
        Drop(i);
        return;
    }
    if (Slots[i].Optic != None && Slots[i].Optic != G)
        Drop(i);
    // Only irons have a rear sight: the backup red dot is a front piece alone.
    if (InStr(G.GetPropertyText("SightRear"), "'") < 0)
    {
        Drop(i);
        return;
    }
    if (W.m_eWeaponType == WT_Pistol)
    {
        TakeOff(W, G);
        return;
    }
    if (Slots[i].Optic == None)
    {
        Slots[i].Optic = G;
        f = FitOf(W);
        if (f >= 0)
            TakeOver(i, W, G, f);
        LastSight(i, G);
        log("[SmartTarget] irons:" @ W.Class @ "side rail" @ (Slots[i].Rail != None) @ "eyes" @ G.GetPropertyText("vZoomedPos"));
    }
    IdleHands(W, G);
    // The pack folds the magnifier away at the start of the move from it to the irons, and gives it the irons' mesh
    // at the end: without this it flips away and back.
    if (Slots[i].InLine != None && G.GetPropertyText("iCurrentSight") == "2" && Slots[i].Flip != None
        && !Slots[i].Flip.bDeleteMe && Slots[i].Flip.StaticMesh != Slots[i].InLine)
        Slots[i].Flip.SetStaticMesh(Slots[i].InLine);
}

// Lets go of a slot. An optic that still has its rear sight (the player went on as another man) gets its front
// sight back; with the rear one gone the pack has taken the gun's parts away, so the front one goes too.
function Drop(int i)
{
    if (Slots[i].Optic == None)
        return;
    if (Slots[i].Front != None && !Slots[i].Front.bDeleteMe)
    {
        if (!Slots[i].Optic.bDeleteMe && InStr(Slots[i].Optic.GetPropertyText("SightRear"), "'") >= 0)
            Slots[i].Optic.SetPropertyText("SightFront", Slots[i].sFront);
        else
            Slots[i].Front.Destroy();
    }
    if (Slots[i].Rail != None && !Slots[i].Rail.bDeleteMe)
        Slots[i].Rail.Destroy();
    Slots[i].Optic = None;
    Slots[i].Front = None;
    Slots[i].Rail = None;
    Slots[i].Flip = None;
    Slots[i].InLine = None;
}

// A pistol's irons off again, in the frame after the pack put them on. The sight is the last one, and with
// one sight left the pack neither switches nor cants; it reads no entry past the number of sights.
function TakeOff(R6Weapons W, Actor G)
{
    local Actor Front, Rear;

    Front = Named(G, "SightFront");
    Rear = Named(G, "SightRear");
    G.SetPropertyText("SightFront", "None");
    G.SetPropertyText("SightRear", "None");
    if (Front != None)
        Front.Destroy();
    if (Rear != None)
        Rear.Destroy();
    G.SetPropertyText("iNumberOfSights", string(Max(1, int(G.GetPropertyText("iNumberOfSights")) - 1)));
    G.SetPropertyText("bCanUseCantedSights", "False");
    log("[SmartTarget] irons:" @ W.Class @ "none on a pistol");
}

function TakeOver(int i, R6Weapons W, Actor G, int f)
{
    local class<Actor> RailClass;
    local Actor Front, Rear, Rail;

    Front = Named(G, "SightFront");
    Rear = Named(G, "SightRear");
    if (Front == None || Rear == None || !WriteEye(G, Fits[f].Eye))
        return;
    Slots[i].sFront = G.GetPropertyText("SightFront");
    G.SetPropertyText("SightFront", "None");
    Slots[i].Front = Front;
    Front.SetRelativeLocation(Fits[f].Front);
    Rear.SetRelativeLocation(Fits[f].Rear);
    RailClass = class<Actor>(DynamicLoadObject("optics20_d.OpticsRiserModel", class'Class', true));
    if (RailClass != None)
        Rail = Spawn(RailClass, G);
    if (Rail == None)
        return;
    Rail.RemoteRole = ROLE_None;
    Rail.SetDrawScale3D(Fits[f].RailScale);
    W.m_FPWeapon.AttachToBone(Rail, Rear.AttachmentBone);
    Rail.SetRelativeLocation(Fits[f].RailAt);
    Rail.SetRelativeRotation(RailTurn);
    Slots[i].Rail = Rail;
}

// The irons' eye point, the last sight's. False if the optic has not one eye point per sight.
function bool WriteEye(Actor G, vector Eye)
{
    local string s, sEyes;
    local int i, n;

    n = int(G.GetPropertyText("iNumberOfSights"));
    s = Mid(G.GetPropertyText("vZoomedPos"), 1);
    sEyes = "(";
    for (i = 0; i < n - 1; i++)
    {
        if (InStr(s, ")") < 1)
            return false;
        sEyes = sEyes $ Left(s, InStr(s, ")") + 1) $ ",";
        s = Mid(s, InStr(s, ")") + 2);
    }
    if (n < 2)
        return false;
    G.SetPropertyText("vZoomedPos", sEyes $ "(X=" $ Eye.X $ ",Y=" $ Eye.Y $ ",Z=" $ Eye.Z $ "))");
    return true;
}

// The entries of the last sight, the irons. Still hands: the pack writes that entry for its red dot only. The
// roll: the pack appends it, which is one too early for an optic with two sights of its own and one entry (the
// EXPS with a magnifier), so that the magnifier is canted and the irons are not. The mesh: see below.
function LastSight(int iSlot, Actor G)
{
    local string sFix, sRoll, sFixes, sRolls, sMeshes, sUp;
    local int i, n;

    n = int(G.GetPropertyText("iNumberOfSights"));
    sFix = G.GetPropertyText("bNeedsAnimFix");
    sRoll = G.GetPropertyText("iCantedGoal");
    sFixes = "(";
    sRolls = "(";
    for (i = 0; i < n - 1; i++)
    {
        sFixes = sFixes $ NumberAt(sFix, i) $ ",";
        sRolls = sRolls $ "0,";
    }
    G.SetPropertyText("bNeedsAnimFix", sFixes $ "1)");
    G.SetPropertyText("iCantedGoal", sRolls $ NumberAt(sRoll, Commas(sRoll)) $ ")");
    // The magnifier folds away to the right, which is in front of the irons once the gun is canted. So it stays
    // in line, with its lens in: the mesh to look through is an empty tube from the side.
    if (n == 3 && (G.IsA('OpticsHybrid') || G.IsA('OpticsHybridtan')))
    {
        sMeshes = G.GetPropertyText("zoomedMesh");
        sUp = EntryAt(sMeshes, 1);
        i = InStr(sUp, "_zoom");
        if (i >= 0)
        {
            sFix = Left(sUp, i) $ Mid(sUp, i + 5);
            G.SetPropertyText("zoomedMesh", "(" $ EntryAt(sMeshes, 0) $ "," $ sUp $ "," $ sFix $ ")");
            sFix = Mid(sFix, InStr(sFix, "'") + 1);
            Slots[iSlot].InLine = StaticMesh(DynamicLoadObject(Left(sFix, InStr(sFix, "'")), class'StaticMesh', true));
            Slots[iSlot].Flip = Named(G, "m_FPMiniScopeModel");
        }
    }
}

function int Commas(string s)
{
    local int n;

    while (InStr(s, ",") >= 0)
    {
        s = Mid(s, InStr(s, ",") + 1);
        n++;
    }
    return n;
}

// The pack gives the hands their idle movement back only when the aim ends on a sight with a still-hands entry;
// going back to the main sight first would leave them still for good.
function IdleHands(R6Weapons W, Actor G)
{
    local R6AbstractFirstPersonHands H;

    H = R6AbstractFirstPersonHands(W.m_FPHands);
    if (H == None || H.m_WaitAnim1 != 'Wait_c' || G.GetPropertyText("bInZoom") ~= "True")
        return;
    H.m_WaitAnim1 = H.Default.m_WaitAnim1;
    H.m_WaitAnim2 = H.Default.m_WaitAnim2;
}

function int FitOf(R6Weapons W)
{
    local int i;

    for (i = 0; i < ArrayCount(Fits); i++)
        if (InStr(Caps(string(W.Class)), Caps(Fits[i].Gun)) == 0)
            return i;
    return -1;
}

// The actor an object property names ("Package.Class'Level.Name'").
function Actor Named(Actor From, string sProperty)
{
    local string s;
    local Actor A;

    s = From.GetPropertyText(sProperty);
    if (InStr(s, "'") < 0)
        return None;
    s = Mid(s, InStr(s, "'") + 1);
    s = Left(s, Len(s) - 1);
    foreach DynamicActors(class'Actor', A)
        if (string(A) ~= s)
            return A;
    return None;
}

// The i-th number of "(1,0,1)"; 0 past the end.
function int NumberAt(string s, int i)
{
    return int(EntryAt(s, i));
}

// Entry i of an array as text, "(a,b,c)"; nothing past its end.
function string EntryAt(string s, int i)
{
    s = Mid(s, 1, Len(s) - 2);
    while (i > 0)
    {
        if (InStr(s, ",") < 0)
            return "";
        s = Mid(s, InStr(s, ",") + 1);
        i--;
    }
    if (InStr(s, ",") >= 0)
        s = Left(s, InStr(s, ","));
    return s;
}

//----------------------------------------------------------------------------- the gear screen

// The pack's sight panel (CantedPanel: OFF, IRON SIGHTS, RMR) is the gear screen's modal window while it is
// open. For a pistol its middle row is hidden and the last one moves up. When it closes it is put back as it
// was: the same panel serves every sidearm, and a hidden window is in no list it could be found in again.
function FitPanel()
{
    local WindowConsole C;
    local R6MenuRootWindow Root;
    local R6MenuGearWidget Gear;
    local UWindowWindow Panel, W, Irons, Dot, Off;
    local class<R6SecondaryWeaponDescription> D;

    C = WindowConsole(m_PC.Player.Console);
    if (C != None && C.bUWindowActive)
        Root = R6MenuRootWindow(C.Root);
    if (Root != None)
        Gear = Root.m_GearRoomWidget;
    if (Gear == None || Gear.ModalWindow == None || !Gear.ModalWindow.IsA('CantedDismiss'))
    {
        PutBack();
        return;
    }
    if (m_Row != None)
        return;
    Panel = Child(Gear.ModalWindow, 'CantedPanel');
    if (Panel == None || Gear.m_Equipment2dSelect == None || Gear.m_Equipment2dSelect.m_2DWeaponSecondary == None)
        return;
    W = Child(Gear.m_Equipment2dSelect.m_2DWeaponSecondary, 'CantedButton');
    if (W == None || InStr(Panel.GetPropertyText("Button"), "." $ W.Name $ "'") < 0)
        return;
    D = Gear.m_OpSecondaryWeaponDesc;
    if (D == None || D.Default.m_WeaponClasses.Length == 0)
        return;
    if (m_sGun != D.Default.m_WeaponClasses[0])
    {
        m_sGun = D.Default.m_WeaponClasses[0];
        m_bPistol = IsPistol(m_sGun);
        log("[SmartTarget] irons: the sight panel of" @ m_sGun @ "offers irons" @ !m_bPistol);
    }
    if (!m_bPistol)
        return;
    for (W = Panel.FirstChildWindow; W != None; W = W.NextSiblingWindow)
    {
        if (!W.IsA('CantedChoice'))
            continue;
        switch (W.GetPropertyText("choice"))
        {
            case "0": Off = W; break;
            case "1": Irons = W; break;
            case "2": Dot = W; break;
        }
    }
    if (Off == None || Irons == None || Dot == None)
        return;
    // Irons chosen before, for another sidearm: none here.
    if (Irons.GetPropertyText("Selected") ~= "True")
        Off.SetPropertyText("Selected", "True");
    m_Row = Irons;
    m_RowStep = Dot.WinTop - Irons.WinTop;
    Irons.HideWindow();
    Dot.WinTop -= m_RowStep;
    Panel.WinHeight -= m_RowStep;
}

// Also called at a level change (SmartTargetInstaller): the menu may outlive this actor.
function PutBack()
{
    local UWindowWindow W;

    if (m_Row == None)
        return;
    for (W = m_Row.ParentWindow.FirstChildWindow; W != None; W = W.NextSiblingWindow)
        if (W.IsA('CantedChoice') && W.GetPropertyText("choice") == "2")
            W.WinTop += m_RowStep;
    m_Row.ParentWindow.WinHeight += m_RowStep;
    m_Row.ShowWindow();
    m_Row = None;
}

function UWindowWindow Child(UWindowWindow Of, name Kind)
{
    local UWindowWindow W;

    for (W = Of.FirstChildWindow; W != None; W = W.NextSiblingWindow)
        if (W.IsA(Kind))
            return W;
    return None;
}

function bool IsPistol(string sClass)
{
    local class<R6Weapons> C;

    C = class<R6Weapons>(DynamicLoadObject(sClass, class'Class', true));
    return C != None && C.Default.m_eWeaponType == WT_Pistol;
}

defaultproperties
{
    bHidden=True
    RemoteRole=ROLE_None
    bAlwaysTick=True
    Fits(0)=(Gun="R6AKM.",Front=(X=10.0,Y=0.07,Z=-0.22),Rear=(X=0.8,Y=0.01,Z=-0.15),Eye=(X=5.4,Y=-7.88,Z=-4.02),RailAt=(X=0.3,Y=2.19,Z=-3.75),RailScale=(X=4.2,Y=0.3,Z=0.45))
    Fits(1)=(Gun="R6AKSU.",Front=(X=8.5,Y=0.035,Z=3.2),Rear=(X=2.2,Y=-0.06,Z=3.3),Eye=(X=-4.8,Y=-13.1,Z=-5.04),RailAt=(X=1.1,Y=2.19,Z=-0.38),RailScale=(X=4.0,Y=0.3,Z=0.45))
    RailTurn=(Pitch=0,Yaw=0,Roll=8192)
}
