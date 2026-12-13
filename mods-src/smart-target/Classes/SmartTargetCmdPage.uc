//=============================================================================
// SmartTargetCmdPage: one column of the command cascade (an LB page from SmartTargetCascadeRows, or a
// TEAM page from SmartTargetTeamRows). Lines keep their fixed digit; a missing digit keeps its gap.
//=============================================================================
class SmartTargetCmdPage extends Object;

var array<int>    Num;      // the line's digit
var array<string> Label;    // mixed case; drawn in caps
var array<string> Spoken;   // the caption and log wording (the stock words), e.g. "Open, Grenade & Clear: Smoke Grenade"
var array<int>    Code;     // what the line does (SmartTargetCascadeRows / SmartTargetTeamRows codes)
var array<int>    IsSub;    // 1: opens a submenu
var array<string> Grey;     // "" = enabled, else the reason it is greyed (mixed case)
var array<string> Target;   // fire lines: "-> GREEN + GOLD"
var array<int>    Tags;     // ROE / speed lines: the slot bits whose team is in that state now
var string Title;
var int LastNum;            // the highest digit on the page = its grid rows

function Clear()
{
    Num.Length = 0;
    Label.Length = 0;
    Spoken.Length = 0;
    Code.Length = 0;
    IsSub.Length = 0;
    Grey.Length = 0;
    Target.Length = 0;
    Tags.Length = 0;
    Title = "";
    LastNum = 0;
}

function Add(int n, string L, int c, bool bSub, optional string sGrey, optional string sSpoken)
{
    local int i;

    i = Num.Length;
    Num[i] = n;
    Label[i] = L;
    Code[i] = c;
    if (bSub)
        IsSub[i] = 1;
    else
        IsSub[i] = 0;
    Grey[i] = sGrey;
    if (sSpoken == "")
        sSpoken = L;
    Spoken[i] = sSpoken;
    Target[i] = "";
    Tags[i] = 0;
    if (n > LastNum)
        LastNum = n;
}

// The index of the line with digit n, -1 when the page has none.
function int Find(int n)
{
    local int i;

    for (i = 0; i < Num.Length; i++)
        if (Num[i] == n)
            return i;
    return -1;
}

defaultproperties
{
}
