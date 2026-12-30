//=============================================================================
// SmartTargetContact: "the player is under fire", for closing a rose without an order.
//
//   hit        the player's hit-feedback timer is running (m_fHitEffectTime), or the pawn's
//              health changed since the rose opened
//   bullet     a terrorist's bullet flies within 300 uu (the squad's own fire does not count). The game keeps
//              the ones that have hit, and those that were never fired; they lie there and do not count. A grenade
//              of a terrorist's counts, thrown or lying.
//
// A rose opened again within REOPEN_GRACE seconds of being closed this way is the player's
// choice to use it under fire: only a hit closes that one (bOnlyHit). A firefight going on
// nearby, by itself, closes nothing (it would close every rose for its whole length).
//
// Neither the game nor ECT exposes a "player under fire" state, so these use the pawn's own
// fields and radius scans. The scans are the caller's to rate-limit (10 Hz while a rose is open).
//=============================================================================
class SmartTargetContact extends Object;

const REOPEN_GRACE = 5.0;

static function int Stamp(R6PlayerController PC)
{
    if (PC == None || PC.m_pawn == None)
        return 0;
    return PC.m_pawn.Health * 16 + int(PC.m_pawn.m_eHealth);
}

// "" when all is quiet, else why the rose should close. bScan also runs the radius scan.
static function string Reason(R6PlayerController PC, int iStamp, bool bScan, optional bool bOnlyHit)
{
    local R6AbstractBullet B;

    if (PC == None || PC.m_pawn == None)
        return "";
    // In the grace only new damage counts: the hit-feedback timer of an earlier hit still runs.
    if ((!bOnlyHit && PC.m_fHitEffectTime > 0.0) || Stamp(PC) != iStamp)
        return "hit";
    if (!bScan || bOnlyHit)
        return "";

    foreach PC.RadiusActors(class'R6AbstractBullet', B, 300.0, PC.m_pawn.Location)
        // 6: PHYS_Projectile, it flies. A grenade is a bullet to the game as well; one that lies there still goes off.
        if ((int(B.Physics) == 6 || R6Grenade(B) != None) && R6Terrorist(B.Instigator) != None)
            return "bullet";
    return "";
}

// Was a rose closed by contact this recently (a reopen then gets bOnlyHit)?
static function bool InGrace(R6PlayerController PC, float fClosedAt)
{
    return PC != None && fClosedAt > 0.0 && PC.Level.TimeSeconds - fClosedAt < REOPEN_GRACE;
}
