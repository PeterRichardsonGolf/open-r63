//=============================================================================
// SmartTargetVoiceGuard: wraps the player's team's member-voice manager. Two jobs.
//
// 1. A move the mod sent that the team could not make ends in R6RainbowTeam.ActionCompleted(false), which plays
//    RMV_TeamOrderFromLeadNil, the team's "can't do that" (the game's own test is R6RainbowAI.TeamMoveTo: the
//    point must be reachable or have a path, else MoveTo fails at once). The same spot fails through the stock
//    rose too, but the mod offers spots the stock query does not. When that voice follows a move the mod sent, the
//    guard does not play it: it sends the team to the next fallback point (SmartTargetCA.RetryMove: the nearest
//    navigation floor, then points back toward the player) and swallows the repeated acknowledgement; only when
//    every fallback failed does the "can't do that" play, because then the order really cannot be done.
//    An order on a device (plant, defuse, intel) gets one retry of its own the same way (SmartTargetDeviceRetry).
// 2. With SmartTargetCA.bVoiceSpy (a test aid, off by default) every member voice played is logged.
//=============================================================================
class SmartTargetVoiceGuard extends R6RainbowMemberVoices;

var R6RainbowMemberVoices m_Orig;
var SmartTargetCA m_CA;

function PlayRainbowMemberVoices(R6Pawn aPawn, Pawn.ERainbowMembersVoices eRainbowVoices)
{
    local string S;

    if (m_CA != None)
    {
        if (int(eRainbowVoices) == 7 && m_CA.RetryDevice(aPawn))
        {
            log("[SmartTarget] voice swallowed: can't do that, retrying the device");
            return;
        }
        if (int(eRainbowVoices) == 7 && m_CA.RetryMove())
        {
            log("[SmartTarget] voice swallowed: can't do that, retrying the move");
            return;
        }
        if ((int(eRainbowVoices) == 19 || int(eRainbowVoices) == 6) && m_CA.RetryingNow())
        {
            log("[SmartTarget] voice swallowed: repeated acknowledgement of a retried move");
            return;
        }
    }
    if (m_CA != None && m_CA.bVoiceSpy && aPawn != None && aPawn.Level != None)
    {
        switch (int(eRainbowVoices))
        {
            case 6:  S = "RMV_TeamReceiveOrder"; break;
            case 7:  S = "RMV_TeamOrderFromLeadNil"; break;
            case 4:  S = "RMV_TeamRegroupOnLead"; break;
            case 5:  S = "RMV_TeamReformOnLead"; break;
            case 18: S = "RMV_TeamHoldUp"; break;
            case 19: S = "RMV_TeamMoveOut"; break;
            default: S = "RMV_" $ int(eRainbowVoices); break;
        }
        log("[SmartTarget] voice member" @ S @ "gt=" $ aPawn.Level.TimeSeconds @ "by" @ aPawn);
    }
    if (m_Orig != None)
        m_Orig.PlayRainbowMemberVoices(aPawn, eRainbowVoices);
}
