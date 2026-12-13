//=============================================================================
// SmartTargetCascadeArt: the command cascade's drawing primitives. Plain canvas fills with a white square
// texture; text on whole pixels; "Bold" is the text drawn twice 1 px apart (the R6 fonts have no bold
// cut), measured StrLen + 1. The tick and the arrow are strokes: the R6 fonts lack the glyphs.
//=============================================================================
class SmartTargetCascadeArt extends Object abstract;

static function Color Hex(int iRGB, byte A)
{
    local Color C;

    C.R = (iRGB >> 16) & 255;
    C.G = (iRGB >> 8) & 255;
    C.B = iRGB & 255;
    C.A = A;
    return C;
}

static function Fill(Canvas C, Texture T, float X, float Y, float W, float H, Color Col, byte A)
{
    if (T == None || W <= 0 || H <= 0)
        return;
    C.SetDrawColor(Col.R, Col.G, Col.B, A);
    C.SetPos(int(X), int(Y));
    C.DrawTile(T, int(W), int(H), 0, 0, 2, 2);
}

// A rectangle's outline fT px thick, inside (X, Y, W, H).
static function Outline(Canvas C, Texture T, float X, float Y, float W, float H, Color Col, byte A, float fT)
{
    Fill(C, T, X, Y, W, fT, Col, A);
    Fill(C, T, X, Y + H - fT, W, fT, Col, A);
    Fill(C, T, X, Y + fT, fT, H - 2 * fT, Col, A);
    Fill(C, T, X + W - fT, Y + fT, fT, H - 2 * fT, Col, A);
}

// Text width as drawn (Bold: + 1).
static function float Width(Canvas C, string S, bool bBold, optional float fTrack)
{
    local float W, H, TW, TH;
    local int i;

    if (fTrack == 0)
    {
        C.StrLen(S, W, H);
    }
    else
    {
        for (i = 0; i < Len(S); i++)
        {
            C.StrLen(Mid(S, i, 1), TW, TH);
            W += TW + fTrack;
        }
    }
    if (bBold)
        W += 1;
    return W;
}

// Draws S at (X, Y) in Col, Bold drawn twice 1 px apart, tracked glyph by glyph when fTrack is given.
// Returns the width drawn.
static function float Text(Canvas C, string S, float X, float Y, Color Col, bool bBold, optional float fTrack)
{
    local int i;
    local float W, TW, TH;

    C.SetDrawColor(Col.R, Col.G, Col.B, Col.A);
    if (fTrack == 0)
    {
        C.SetPos(int(X), int(Y));
        C.DrawText(S, false);
        if (bBold)
        {
            C.SetPos(int(X) + 1, int(Y));
            C.DrawText(S, false);
        }
        return Width(C, S, bBold);
    }
    for (i = 0; i < Len(S); i++)
    {
        C.SetPos(int(X + W), int(Y));
        C.DrawText(Mid(S, i, 1), false);
        if (bBold)
        {
            C.SetPos(int(X + W) + 1, int(Y));
            C.DrawText(Mid(S, i, 1), false);
        }
        C.StrLen(Mid(S, i, 1), TW, TH);
        W += TW + fTrack;
    }
    if (bBold)
        W += 1;
    return W;
}

// A check mark in a box of S px at (X, Y): two strokes fT thick.
static function Tick(Canvas C, Texture T, float X, float Y, float S, Color Col, float fT)
{
    local int i, n;

    n = int(S * 0.35);
    for (i = 0; i <= n; i++)
        Fill(C, T, X + i, Y + S * 0.5 + i, fT, fT, Col, Col.A);
    for (i = 0; i <= int(S * 0.6); i++)
        Fill(C, T, X + n + i, Y + S * 0.5 + n - i * 1.4, fT, fT, Col, Col.A);
}

// A right arrow W wide, its shaft at mid-height of H: "->".
static function Arrow(Canvas C, Texture T, float X, float Y, float W, float H, Color Col, float fT)
{
    local int i, n;

    Fill(C, T, X, Y + H / 2 - fT / 2, W, fT, Col, Col.A);
    n = int(H / 3);
    for (i = 0; i <= n; i++)
    {
        Fill(C, T, X + W - fT - i, Y + H / 2 - fT / 2 - i, fT, fT, Col, Col.A);
        Fill(C, T, X + W - fT - i, Y + H / 2 - fT / 2 + i, fT, fT, Col, Col.A);
    }
}

// A "<" W wide and H tall, its point at (X, Y + H / 2): the 480 rail's Back.
static function Chevron(Canvas C, Texture T, float X, float Y, float W, float H, Color Col, float fT)
{
    local int i, n;
    local float fx;

    n = int(H / 2.0 + 0.5);
    for (i = 0; i <= n; i++)
    {
        fx = X + W * i / FMax(1.0, n);
        Fill(C, T, fx, Y + H / 2.0 - i, fT, fT, Col, Col.A);
        Fill(C, T, fx, Y + H / 2.0 + i - fT + 1, fT, fT, Col, Col.A);
    }
}

defaultproperties
{
}
