//=============================================================================
// SmartTargetPlayerVoiceGuard: the player's-line half of SmartTargetVoiceGuard. While the guard retries a move to
// a fallback point, the game's MoveTeamTo plays the player's "team move" line again; this drops that repeat.
//=============================================================================
class SmartTargetPlayerVoiceGuard extends R6RainbowPlayerVoices;

var R6RainbowPlayerVoices m_Orig;
var SmartTargetCA m_CA;

function PlayRainbowPlayerVoices(R6Pawn aPawn, Pawn.ERainbowPlayerVoices eRainbowVoices)
{
    if (m_CA != None && int(eRainbowVoices) == 1 && m_CA.RetryingNow())
    {
        log("[SmartTarget] voice swallowed: repeated team move line of a retried move");
        return;
    }
    // With SmartTargetCA.bVoiceSpy (a test aid, off by default) every player voice played is logged, as the
    // member voices are (SmartTargetVoiceGuard): Teams Status plays the player's own report through here.
    if (m_CA != None && m_CA.bVoiceSpy && aPawn != None && aPawn.Level != None)
        log("[SmartTarget] voice player RPV_" $ int(eRainbowVoices) @ "gt=" $ aPawn.Level.TimeSeconds @ "by" @ aPawn);
    if (m_Orig != None)
        m_Orig.PlayRainbowPlayerVoices(aPawn, eRainbowVoices);
}
