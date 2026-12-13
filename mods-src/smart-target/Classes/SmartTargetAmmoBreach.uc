//=============================================================================
// SmartTargetAmmoBreach: the breaching shotgun's frangible shells. The pool bullets take these
// numbers from the weapon's bullet class (R6BulletManager.SetBulletParameter): energy, the range constant, range and
// penetration. A pellet's kill energy at r metres is m_iEnergy - c (r^2 + 1) with c = m_fRangeConversionConst
// (R6Bullet.RangeConversion). Stock buckshot: 298 and c 0.0586 (296 at 2 m, 294 at 8 m). These: 310 and c 5, so at
// 1 m at least stock buckshot (300) and at 8 m under a quarter of it (floored at the engine's minimum of 15).
//=============================================================================
class SmartTargetAmmoBreach extends ammo12gaugeBuck;

defaultproperties
{
    m_iEnergy=310
    m_fRangeConversionConst=5.0
    m_fRange=8.0
    m_szBulletType="BUCK"
}
