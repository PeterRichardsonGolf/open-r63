//=============================================================================
// Compile-time declaration stub of ECT_Main.ECTRainbowAI: names and signatures only, no bodies,
// and only what ECTFix names. It lets UCC resolve ECTFix's superclass and bind `Super.X` to ECT's
// own X; the compiled stub is thrown away and the player's real ECT_Main is what loads at run time.
//=============================================================================
class ECTRainbowAI extends R6RainbowAI;

var int ROEswitch;
var bool bLaser;

function Vector TraceRight(Vector vStart, Vector vEnd) { return vEnd; }
function Vector TraceLeft(Vector vStart, Vector vEnd) { return vEnd; }
function Vector TraceStraight(Vector vStart, Vector vEnd) { return vEnd; }

function bool EnemyIsAThreat() { return false; }
function IsBeingAttacked(Pawn attacker) {}
function R6DamageAttitudeTo(Pawn instigatedBy, Actor.eKillResult eKillFromTable, Actor.eStunResult eStunFromTable, Vector vBulletMomentum) {}
event SeePlayer(Pawn seen) {}
event AttackTimer() {}

state WaitForTeam
{
    function bool WaitForHostage(R6LadderVolume Ladder, R6Hostage aHostage) { return false; }
}

defaultproperties
{
}
