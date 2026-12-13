//=============================================================================
// SmartTargetGoRose: go codes and team commands. Key alias "SmartGoRose". See
// SmartTargetRoseBase for the input contract.
//
//     top: Go Codes >   (Go Alpha, Go Bravo, Go Charlie, Go Zulu)
//    left: Team >       (Team Hold, All Teams Hold; with the mod's commands also Fall In,
//                        Clear Selection)
//   right: Next Team    (Squad > Select Green/Red/Gold, Snipers Free)
//  bottom: Fall In      (Search >: Search, Stop Search, Next Team, Search Carefully; Next Team keeps
//                        both teams holding)
// Entries call the same exec functions the keys do.
//=============================================================================
class SmartTargetGoRose extends SmartTargetRoseBase;

var float m_fStandaloneLogAt;   // the single-player refusal is logged once per press

// In a single-player game the rose is the squad level (RB), run by the mod's own commands (SmartTargetCmds): a Squad submenu selects
// another team or frees every sniper, Next Team keeps both teams holding (NextTeam_EX), and the
// Team submenu gains Fall In and Clear Selection. In any other game, the plain game commands.
function bool Adv()
{
    return m_Player != None && m_Player.Level.NetMode == NM_Standalone;
}

function string ItemText(int iSub, int iItem)
{
    if (iSub == -1)
    {
        switch (iItem)
        {
            case 0: return "Go Codes";
            case 1: return "Team";
            case 2: if (Adv()) return "Squad"; return "Next Team";
            case 3: if (Adv()) return "Search >"; return "Fall In";
        }
    }
    else if (iSub == 0)
    {
        switch (iItem)
        {
            case 0: return "Go Alpha";
            case 1: return "Go Bravo";
            case 2: return "Go Charlie";
            case 3: return "Go Zulu";
        }
    }
    else if (iSub == 1)
    {
        switch (iItem)
        {
            case 0: return "Team Hold";
            case 1: return "All Teams Hold";
            case 2: if (Adv()) return "Fall In"; break;
            case 3: if (Adv()) return "Clear Selection"; break;
        }
    }
    else if (iSub == 3 && Adv())
    {
        switch (iItem)
        {
            case 0: return "Search";
            case 1: return "Stop Search";
            case 2: return "Next Team";
            case 3: return "Search Carefully";
        }
    }
    else if (iSub == 2 && Adv())
    {
        switch (iItem)
        {
            case 0: return "Select Red";
            case 1: return "Select Green";
            case 2: return "Select Gold";
            case 3: return "Snipers Free";
        }
    }
    return "";
}

// In single player the go-rose key opens the TEAM page instead; the rose is kept for
// multiplayer only, unchanged there.
function bool CanOpen()
{
    if (m_Player != None && m_Player.Level != None && m_Player.Level.NetMode == NM_Standalone)
    {
        if (m_Player.Level.TimeSeconds != m_fStandaloneLogAt)
        {
            m_fStandaloneLogAt = m_Player.Level.TimeSeconds;
            log("[SmartTarget] go rose: single player uses the TEAM page");
        }
        return false;
    }
    return Super.CanOpen();
}

function bool HasSub(int iItem)
{
    return iItem == 0 || iItem == 1 || (iItem == 2 && Adv()) || (iItem == 3 && Adv());
}

function Fire(int iSub, int iItem)
{
    FireGo(m_Player, iSub, iItem);
}

// What each entry runs (the go rose and the command list's Team >>, Go Codes >>, Search >> and
// Squad >> pages call this one function).
static function FireGo(R6PlayerController P, int iSub, int iItem)
{
    local bool bAdv;
    local SmartTargetCA CA;

    if (P == None)
        return;
    // A go code or a hold or regroup is the player's last word on a running breach order; Zulu is
    // the go it may be waiting for.
    CA = SmartTargetCA(P.m_InteractionCA);
    if (CA != None)
    {
        if (iSub == 0 && iItem == 3)
            CA.BreachZulu();
        else if (iSub == 1 && iItem == 1)
            CA.BreachCancelAll("order");
        else if ((iSub == 0 && iItem <= 2) || (iSub == 1 && (iItem == 0 || iItem == 2)) || (iSub == -1 && iItem == 3))
            CA.BreachCancel(P.m_TeamManager, "order");
    }
    bAdv = P.Level.NetMode == NM_Standalone;
    if (iSub == -1)
    {
        if (bAdv)
        {
            if (iItem == 3)
                class'SmartTargetAdv'.static.RunName(P, "NextTeam_EX");
        }
        else if (iItem == 2)
            P.NextTeam();
        else if (iItem == 3)
            P.RegroupOnMe();
    }
    else if (iSub == 0)
    {
        switch (iItem)
        {
            case 0: P.GoCodeAlpha();   break;
            case 1: P.GoCodeBravo();   break;
            case 2: P.GoCodeCharlie(); break;
            case 3: P.GoCodeZulu();    break;
        }
    }
    else if (iSub == 1)
    {
        switch (iItem)
        {
            case 0: P.ToggleTeamHold();     break;
            case 1: P.ToggleAllTeamsHold(); break;
            case 2: P.RegroupOnMe();        break;
            case 3: class'SmartTargetAdv'.static.RunName(P, "SelectTeam_EX"); break;
        }
    }
    else if (iSub == 3)
    {
        switch (iItem)
        {
            case 0: class'SmartTargetAdv'.static.RunName(P, "Search_EX");     break;
            case 1: class'SmartTargetAdv'.static.RunName(P, "SearchStop_EX"); break;
            case 2: class'SmartTargetAdv'.static.RunName(P, "NextTeam_EX");   break;
            case 3: class'SmartTargetAdv'.static.RunName(P, "SearchCareful_EX"); break;
        }
    }
    else if (iSub == 2)
    {
        switch (iItem)
        {
            case 0: class'SmartTargetAdv'.static.RunName(P, "SelectTeam1_EX"); break;
            case 1: class'SmartTargetAdv'.static.RunName(P, "SelectTeam2_EX"); break;
            case 2: class'SmartTargetAdv'.static.RunName(P, "SelectTeam3_EX"); break;
            case 3: class'SmartTargetAdv'.static.RunName(P, "SnipersFree_EX");  break;
        }
    }
}

defaultproperties
{
    m_ActionKey="SmartGoRose"
}
