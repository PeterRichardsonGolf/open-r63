//=============================================================================
// SmartTargetText: the size of the mod's HUD text against the screen ("text like this
// is still quite small and i think it isn't scaling").
//
// The canvas has no font scale, so text is sized by picking a font. The ladder is the game's own
// R6Font.Rainbow6_<n>pt fonts, n = 12, 14, 15, 17, 22, 36. Text designed at 14pt on 480 lines keeps that
// share of the screen's height: its target is 14 * SizeY / 480 px and the ladder step nearest it is
// drawn (ties go down): 480 lines 14pt, 720 lines 22pt, 1080 and 1440 lines 36pt. A string that does
// not fit its box in that font goes one step down at a time until it does (SmartTargetCA.FitFont).
//=============================================================================
class SmartTargetText extends Object abstract;

const LADDER_STEPS = 6;

// The point size of ladder step i (0 smallest).
static function int Pt(int i)
{
    switch (i)
    {
        case 0: return 12;
        case 1: return 14;
        case 2: return 15;
        case 3: return 17;
        case 4: return 22;
    }
    return 36;
}

static function string FontName(int i)
{
    return "R6Font.Rainbow6_" $ Pt(i) $ "pt";
}

// The ladder step for 14pt-at-480 text on a screen fSizeY lines high: the nearest size, ties going down.
static function int Pick(float fSizeY)
{
    local int i, iBest;
    local float fWant;

    fWant = 14.0 * fSizeY / 480.0;
    for (i = 1; i < LADDER_STEPS; i++)
        if (Abs(Pt(i) - fWant) < Abs(Pt(iBest) - fWant))
            iBest = i;
    return iBest;
}

static function int Steps()
{
    return LADDER_STEPS;
}
