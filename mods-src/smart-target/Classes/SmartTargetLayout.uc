//=============================================================================
// SmartTargetLayout: how the mod draws a rose, shared by every rose of the mod and the team rose.
//
// Round on any screen: one scale, the screen height's (SizeY / 600), for both axes. The game
// scales x and y separately from an 800 x 600 layout, which squashes the rose into an ellipse on
// a wide screen. The rose is 2R + 10 units across (R = 150, the game's rose size) on its
// 512 x 512 backdrop, with one R x R tile per sector: the top and bottom sectors use the
// "Top" tiles and the right and left sectors the "Left" tiles, the bottom and left ones drawn
// mirrored in both axes. A sector tile is the selected one when highlighted and the submenu
// one when its entry opens a submenu.
//
// Labels (measured from the game's command rose): each is a 75 x 32 box centred on its sector,
// 66 units above or below the centre for the top and bottom sectors and 72.5 units to the side
// for the right and left ones. The centre is the screen's centre plus one unit.
//=============================================================================
class SmartTargetLayout extends Object abstract;

const BOX_W = 75.0;
const BOX_H = 32.0;
const OFF_V = 66.0;
const OFF_H = 72.5;

const ROSE_R = 150.0;

static function float Scale(Canvas C)
{
    return C.SizeY / 600.0;
}

// The label box of sector i (0 top, 1 right, 2 bottom, 3 left), in canvas pixels.
static function LabelBox(Canvas C, int i, out float X, out float Y, out float W, out float H)
{
    local float k, dx, dy;

    k = Scale(C);
    switch (i)
    {
        case 0: dx = 0.0;     dy = -OFF_V; break;
        case 1: dx = OFF_H;   dy = 0.0;    break;
        case 2: dx = 0.0;     dy = OFF_V;  break;
        default: dx = -OFF_H; dy = 0.0;    break;
    }
    W = BOX_W * k;
    H = BOX_H * k;
    X = C.SizeX / 2.0 + k * (1.0 + dx) - W / 2.0;
    Y = C.SizeY / 2.0 + k * (1.0 + dy) - H / 2.0;
}

// The height a label's text may take: two label boxes, centred on its box. A label that wraps (the
// game's own "Open, Grenade & Clear" is three lines in a 75-unit box) spreads half a box above and below
// it and stays inside its sector tile: 34 to 98 units from the rose's centre for the top and bottom
// sectors (their tiles reach 150), 32 units above and below the centre line for the sides (their tiles
// reach 75). Used for the label font's fit; the label is still drawn centred on its box.
static function float LabelRoom(Canvas C)
{
    return 2.0 * BOX_H * Scale(C);
}

// The tile of sector i for its state.
static function Texture SectorTile(R6InteractionRoseDesVents R, int i, int iChoice)
{
    local bool bVert, bOn, bSub, bSel;

    bVert = (i == 0 || i == 2);
    bOn = R.MenuItemEnabled(i);
    bSub = bOn && R.ItemHasSubMenu(i);
    bSel = bOn && i == iChoice;
    if (bVert)
    {
        if (bSub)
        {
            if (bSel) return R.m_TexMNUItemSelectedSubTop;
            return R.m_TexMNUItemNormalSubTop;
        }
        if (bSel) return R.m_TexMNUItemSelectedTop;
        return R.m_TexMNUItemNormalTop;
    }
    if (bSub)
    {
        if (bSel) return R.m_TexMNUItemSelectedSubLeft;
        return R.m_TexMNUItemNormalSubLeft;
    }
    if (bSel) return R.m_TexMNUItemSelectedLeft;
    return R.m_TexMNUItemNormalLeft;
}

// The rose itself (backdrop and the four sector tiles) in R's colour, round.
static function DrawRose(Canvas C, R6InteractionRoseDesVents R, int iChoice)
{
    local float k, cx, cy, X, Y, tw, th;
    local int i;

    C.UseVirtualSize(false);
    k = Scale(C);
    cx = C.SizeX / 2.0 + k;
    cy = C.SizeY / 2.0 + k;
    C.Font = R.m_Font;
    C.SetDrawColor(R.m_Color.R, R.m_Color.G, R.m_Color.B, 255);
    C.Style = 5;
    C.SetPos(cx - (ROSE_R + 5.0) * k, cy - (ROSE_R + 5.0) * k);
    C.DrawTile(R.m_TexMNU, (ROSE_R * 2.0 + 10.0) * k, (ROSE_R * 2.0 + 10.0) * k, 0, 0, 512, 512);
    tw = R.m_iTextureWidth;
    th = R.m_iTextureHeight;
    for (i = 0; i < 4; i++)
    {
        // The sector tile's top-left corner, in rose radii from the centre.
        switch (i)
        {
            case 0: X = cx - 0.5 * ROSE_R * k; Y = cy - ROSE_R * k;       break;
            case 1: X = cx;                    Y = cy - 0.5 * ROSE_R * k; break;
            case 2: X = cx - 0.5 * ROSE_R * k; Y = cy;                    break;
            case 3: X = cx - ROSE_R * k;       Y = cy - 0.5 * ROSE_R * k; break;
        }
        C.SetPos(X, Y);
        if (i >= 2)
            C.DrawTile(SectorTile(R, i, iChoice), ROSE_R * k, ROSE_R * k, tw, th, -tw, -th);
        else
            C.DrawTile(SectorTile(R, i, iChoice), ROSE_R * k, ROSE_R * k, 0, 0, tw, th);
    }
}
