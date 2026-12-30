//=============================================================================
// SmartTargetVoice: the spoken side of the mod's own orders. The stock rose orders play the player's command
// line and the receiving team's reply (R6RainbowTeam's m_PlayerVoicesMgr and m_MemberVoicesMgr); the mod's own
// paths (group orders, team move, cover, snipers, tags) used to play none. Every voice played is logged, one
// line each (`voice player RPV_x`, `voice reply <team> RMV_x`), because audio cannot be asserted.
//
// The player's line plays once per order; the reply comes from each receiving team (the player's own with no
// group selected, the teams of the selected operators otherwise). The same kind of order within a second of the
// last is not voiced again (rapid taps). A refused order never gets here: its refusal feedback stands.
// Orders the game already voices (the team orders through TeamActionRequest, Fall in, the own team's hold and
// follow) are not routed through here.
//=============================================================================
class SmartTargetVoice extends Object abstract;

static function string TeamLabel(SmartTargetCA CA, R6RainbowTeam T)
{
    local int i;

    for (i = 0; i < 3; i++)
    {
        if (R6RainbowTeam(R6AbstractGameInfo(CA.m_Player.Level.Game).GetRainbowTeam(i)) == T)
            return class'SmartTargetDecide'.static.TeamLabel(i);
    }
    return "own";
}

// The pawn that answers for a team: the first follower of the player's own team (as the stock does), the
// leader of another.
static function R6Pawn Speaker(SmartTargetCA CA, R6RainbowTeam T)
{
    local int i;

    if (T == CA.m_Player.m_TeamManager && T.m_Team[1] != None)
        return T.m_Team[1];
    if (T.m_TeamLeader != None)
        return T.m_TeamLeader;
    for (i = 0; i < T.m_iMemberCount; i++)
    {
        if (T.m_Team[i] != None && T.m_Team[i].IsAlive())
            return T.m_Team[i];
    }
    return None;
}

// Team T ends an order it cannot do: the stock "can't do that" (R6RainbowTeam.ActionCompleted plays it).
static function CantDo(SmartTargetCA CA, R6RainbowTeam T)
{
    local R6Pawn P;

    P = Speaker(CA, T);
    if (P == None || CA.m_Player.m_TeamManager == None || CA.m_Player.m_TeamManager.m_MemberVoicesMgr == None)
        return;
    CA.m_Player.m_TeamManager.m_MemberVoicesMgr.PlayRainbowMemberVoices(P, RMV_TeamOrderFromLeadNil);
    log("[SmartTarget] voice reply" @ TeamLabel(CA, T) @ "RMV_TeamOrderFromLeadNil");
}

static function Play(SmartTargetCA CA, string sKind)
{
    local float fNow;
    local int i, j;
    local bool bSeen, bReply;
    local array<R6RainbowTeam> Teams;
    local R6RainbowTeam T;
    local R6Pawn P;

    if (CA == None || CA.m_Player == None || CA.m_Player.m_TeamManager == None || CA.m_Player.m_pawn == None || CA.m_Player.Level == None)
        return;
    fNow = CA.m_Player.Level.TimeSeconds;
    // One voiced order at a time: a second within 0.8 s (rapid taps) is not voiced again.
    if (fNow - CA.m_fVoiceAt < 0.8)
    {
        log("[SmartTarget] voice skipped: rate limit" @ sKind);
        return;
    }
    CA.m_sVoiceKind = sKind;
    CA.m_fVoiceAt = fNow;
    if (CA.m_Player.m_TeamManager.m_PlayerVoicesMgr != None)
    {
        switch (sKind)
        {
            case "move":
                CA.m_Player.m_TeamManager.m_PlayerVoicesMgr.PlayRainbowPlayerVoices(CA.m_Player.m_pawn, RPV_TeamMove);
                log("[SmartTarget] voice player RPV_TeamMove");
                break;
            case "hold":
            case "cover":
                CA.m_Player.m_TeamManager.m_PlayerVoicesMgr.PlayRainbowPlayerVoices(CA.m_Player.m_pawn, RPV_TeamHold);
                log("[SmartTarget] voice player RPV_TeamHold");
                break;
            case "follow":
                CA.m_Player.m_TeamManager.m_PlayerVoicesMgr.PlayRainbowPlayerVoices(CA.m_Player.m_pawn, RPV_TeamRegroup);
                log("[SmartTarget] voice player RPV_TeamRegroup");
                break;
            case "breach":
                CA.m_Player.m_TeamManager.m_PlayerVoicesMgr.PlayRainbowPlayerVoices(CA.m_Player.m_pawn, RPV_TeamOpenAndClear);
                log("[SmartTarget] voice player RPV_TeamOpenAndClear");
                break;
            case "sniperfree":
            case "tag":
                CA.m_Player.m_TeamManager.m_PlayerVoicesMgr.PlayRainbowPlayerVoices(CA.m_Player.m_pawn, RPV_SniperFree);
                log("[SmartTarget] voice player RPV_SniperFree");
                return;
            case "sniperhold":
                CA.m_Player.m_TeamManager.m_PlayerVoicesMgr.PlayRainbowPlayerVoices(CA.m_Player.m_pawn, RPV_SniperHold);
                log("[SmartTarget] voice player RPV_SniperHold");
                return;
        }
    }
    // The receiving teams: those of the selected operators, else the player's own.
    if (CA.GroupActive())
    {
        for (i = 0; i < CA.m_Group.Length; i++)
        {
            if (CA.m_Group[i] == None || CA.m_Group[i].m_TeamManager == None)
                continue;
            bSeen = false;
            for (j = 0; j < Teams.Length; j++)
                if (Teams[j] == CA.m_Group[i].m_TeamManager)
                    bSeen = true;
            if (!bSeen)
                Teams[Teams.Length] = CA.m_Group[i].m_TeamManager;
        }
    }
    else
        Teams[0] = CA.m_Player.m_TeamManager;
    for (i = 0; i < Teams.Length; i++)
    {
        T = Teams[i];
        P = Speaker(CA, T);
        // Only the team the player has focus on has a member-voice manager (R6RainbowTeam.SetVoicesMgr); another
        // team's members answer through that one, played on their own pawn.
        if (T == None || CA.m_Player.m_TeamManager.m_MemberVoicesMgr == None || P == None)
            continue;
        bReply = true;
        switch (sKind)
        {
            case "hold":
            case "cover":
                CA.m_Player.m_TeamManager.m_MemberVoicesMgr.PlayRainbowMemberVoices(P, RMV_TeamHoldUp);
                log("[SmartTarget] voice reply" @ TeamLabel(CA, T) @ "RMV_TeamHoldUp");
                break;
            case "follow":
                CA.m_Player.m_TeamManager.m_MemberVoicesMgr.PlayRainbowMemberVoices(P, RMV_TeamRegroupOnLead);
                log("[SmartTarget] voice reply" @ TeamLabel(CA, T) @ "RMV_TeamRegroupOnLead");
                break;
            default:
                CA.m_Player.m_TeamManager.m_MemberVoicesMgr.PlayRainbowMemberVoices(P, RMV_TeamReceiveOrder);
                log("[SmartTarget] voice reply" @ TeamLabel(CA, T) @ "RMV_TeamReceiveOrder");
                break;
        }
    }
}
