// SMAA 1x: subpixel morphological antialiasing (Jimenez, Echevarria, Sousa and Gutierrez,
// "SMAA: Enhanced Subpixel Morphological Antialiasing", 2012). A WGSL port of the reference
// SMAA.hlsl (iryoku/smaa), under its MIT licence: see SMAA-LICENSE.txt next to this file and
// CREDITS.md. The lookup textures it reads (area and search) are the reference's precomputed
// tables.
//
// Three passes over the finished back buffer, all full-screen triangles:
//   fs_edges    colour -> edges     luma edges, the left (r) and top (g) edge of each pixel
//   fs_weights  edges -> weights    the blending weight of each edge, from the line it is part of
//   fs_blend    colour + weights    each pixel mixed with its neighbour across the edge
//
// The settings are EnhancedRS3's: luma edges at threshold 0.05, 16 orthogonal and 8 diagonal
// search steps, corner rounding 25, diagonal and corner detection on.

const THRESHOLD: f32 = 0.05;
const MAX_SEARCH_STEPS: f32 = 16.0;
const MAX_SEARCH_STEPS_DIAG: f32 = 8.0;
const CORNER_ROUNDING_NORM: f32 = 0.25;
const LOCAL_CONTRAST_FACTOR: f32 = 2.0;

// The area table: 160x560, seven 80-row sub-tables (the orthogonal ones on the left half, the
// diagonal ones on the right), indexed by the two line distances and the crossing edges.
const AREA_MAX_DISTANCE: f32 = 16.0;
const AREA_MAX_DISTANCE_DIAG: f32 = 20.0;
const AREA_PIXEL: vec2<f32> = vec2<f32>(1.0 / 160.0, 1.0 / 560.0);
const AREA_SUBTEX: f32 = 1.0 / 7.0;
// The search table is 66x33, stored cropped to 64x16.
const SEARCH_SIZE: vec2<f32> = vec2<f32>(66.0, 33.0);
const SEARCH_PACKED: vec2<f32> = vec2<f32>(64.0, 16.0);

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

@group(0) @binding(0) var color_tex: texture_2d<f32>;
@group(0) @binding(1) var edges_tex: texture_2d<f32>;
@group(0) @binding(2) var area_tex: texture_2d<f32>;
@group(0) @binding(3) var search_tex: texture_2d<f32>;
@group(0) @binding(4) var blend_tex: texture_2d<f32>;
@group(0) @binding(5) var lin: sampler;
@group(0) @binding(6) var pnt: sampler;

struct V { @builtin(position) pos: vec4<f32> }

@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
  let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
  return V(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0));
}

// (1/w, 1/h, w, h) of a texture.
fn metrics(size: vec2<u32>) -> vec4<f32> {
  let s = vec2<f32>(size);
  return vec4<f32>(1.0 / s, s);
}

// ---- Edge detection -------------------------------------------------------------------------

fn luma_at(uv: vec2<f32>) -> f32 {
  return dot(textureSampleLevel(color_tex, pnt, uv, 0.0).rgb, LUMA);
}

@fragment fn fs_edges(v: V) -> @location(0) vec4<f32> {
  let rt = metrics(textureDimensions(color_tex));
  let uv = v.pos.xy * rt.xy;
  let l = luma_at(uv);
  let l_left = luma_at(uv - vec2<f32>(rt.x, 0.0));
  let l_top = luma_at(uv - vec2<f32>(0.0, rt.y));
  let delta = abs(vec2<f32>(l) - vec2<f32>(l_left, l_top));
  var edges = step(vec2<f32>(THRESHOLD), delta);
  if (edges.x + edges.y == 0.0) {
    return vec4<f32>(0.0);
  }
  // Local contrast adaptation: an edge much weaker than the strongest one around it is dropped.
  let l_right = luma_at(uv + vec2<f32>(rt.x, 0.0));
  let l_bottom = luma_at(uv + vec2<f32>(0.0, rt.y));
  var strongest = max(delta, abs(vec2<f32>(l) - vec2<f32>(l_right, l_bottom)));
  let l_left2 = luma_at(uv - vec2<f32>(2.0 * rt.x, 0.0));
  let l_top2 = luma_at(uv - vec2<f32>(0.0, 2.0 * rt.y));
  strongest = max(strongest, abs(vec2<f32>(l_left, l_top) - vec2<f32>(l_left2, l_top2)));
  let m = max(strongest.x, strongest.y);
  edges = edges * step(vec2<f32>(m), LOCAL_CONTRAST_FACTOR * delta);
  return vec4<f32>(edges, 0.0, 0.0);
}

// ---- Blending weights -----------------------------------------------------------------------
//
// The edge texture is read with bilinear filtering between texels, so one fetch tells apart up
// to four edges: the fetched value encodes which of them are on.

fn edges_at(uv: vec2<f32>) -> vec2<f32> {
  return textureSampleLevel(edges_tex, lin, uv, 0.0).rg;
}

// Diagonal fetches sample between two texels; this recovers both edges from the mix.
fn decode_diag2(e_in: vec2<f32>) -> vec2<f32> {
  var e = e_in;
  e.x = e.x * abs(5.0 * e.x - 3.75);
  return round(e);
}

fn decode_diag4(e_in: vec4<f32>) -> vec4<f32> {
  var e = e_in;
  e.x = e.x * abs(5.0 * e.x - 3.75);
  e.z = e.z * abs(5.0 * e.z - 3.75);
  return round(e);
}

struct DiagEnd { dist: vec2<f32>, e: vec2<f32> }

// Walks a diagonal while both of its edges are on: (steps taken, whether it ended on an edge).
fn search_diag1(uv: vec2<f32>, dir: vec2<f32>, rt: vec4<f32>) -> DiagEnd {
  var coord = vec4<f32>(uv, -1.0, 1.0);
  var e = vec2<f32>(0.0);
  let t = vec3<f32>(rt.xy, 1.0);
  while (coord.z < MAX_SEARCH_STEPS_DIAG - 1.0 && coord.w > 0.9) {
    let xyz = t * vec3<f32>(dir, 1.0) + coord.xyz;
    coord = vec4<f32>(xyz, coord.w);
    e = edges_at(coord.xy);
    coord.w = dot(e, vec2<f32>(0.5));
  }
  return DiagEnd(coord.zw, e);
}

// The other diagonal: its two edges are a texel apart, fetched in one sample a quarter texel
// to the right and decoded.
fn search_diag2(uv: vec2<f32>, dir: vec2<f32>, rt: vec4<f32>) -> DiagEnd {
  var coord = vec4<f32>(uv, -1.0, 1.0);
  coord.x = coord.x + 0.25 * rt.x;
  var e = vec2<f32>(0.0);
  let t = vec3<f32>(rt.xy, 1.0);
  while (coord.z < MAX_SEARCH_STEPS_DIAG - 1.0 && coord.w > 0.9) {
    let xyz = t * vec3<f32>(dir, 1.0) + coord.xyz;
    coord = vec4<f32>(xyz, coord.w);
    e = decode_diag2(edges_at(coord.xy));
    coord.w = dot(e, vec2<f32>(0.5));
  }
  return DiagEnd(coord.zw, e);
}

fn area_diag(dist: vec2<f32>, e: vec2<f32>) -> vec2<f32> {
  var uv = AREA_MAX_DISTANCE_DIAG * e + dist;
  uv = AREA_PIXEL * uv + 0.5 * AREA_PIXEL;
  uv.x = uv.x + 0.5;
  return textureSampleLevel(area_tex, lin, uv, 0.0).rg;
}

fn diag_weights(uv: vec2<f32>, e: vec2<f32>, rt: vec4<f32>) -> vec2<f32> {
  var weights = vec2<f32>(0.0);
  // The first diagonal (down-left to up-right).
  var d = vec4<f32>(0.0);
  if (e.x > 0.0) {
    let s = search_diag1(uv, vec2<f32>(-1.0, 1.0), rt);
    d.x = s.dist.x + select(0.0, 1.0, s.e.y > 0.9);
    d.z = s.dist.y;
  }
  let s1 = search_diag1(uv, vec2<f32>(1.0, -1.0), rt);
  d.y = s1.dist.x;
  d.w = s1.dist.y;
  if (d.x + d.y > 2.0) {
    let coords = vec4<f32>(-d.x + 0.25, d.x, d.y, -d.y - 0.25) * rt.xyxy + uv.xyxy;
    let raw = vec4<f32>(
      textureSampleLevel(edges_tex, lin, coords.xy, 0.0, vec2<i32>(-1, 0)).rg,
      textureSampleLevel(edges_tex, lin, coords.zw, 0.0, vec2<i32>(1, 0)).rg);
    let dec = decode_diag4(raw);
    let c = dec.yxwz;
    var cc = 2.0 * c.xz + c.yw;
    // A line whose end was not found has no crossing edge.
    cc = select(cc, vec2<f32>(0.0), d.zw >= vec2<f32>(0.9));
    weights = weights + area_diag(d.xy, cc);
  }
  // The second diagonal (up-left to down-right).
  let s2 = search_diag2(uv, vec2<f32>(-1.0, -1.0), rt);
  d.x = s2.dist.x;
  d.z = s2.dist.y;
  if (textureSampleLevel(edges_tex, lin, uv, 0.0, vec2<i32>(1, 0)).r > 0.0) {
    let s3 = search_diag2(uv, vec2<f32>(1.0, 1.0), rt);
    d.y = s3.dist.x + select(0.0, 1.0, s3.e.y > 0.9);
    d.w = s3.dist.y;
  } else {
    d.y = 0.0;
    d.w = 0.0;
  }
  if (d.x + d.y > 2.0) {
    let coords = vec4<f32>(-d.x, -d.x, d.y, d.y) * rt.xyxy + uv.xyxy;
    let c = vec4<f32>(
      textureSampleLevel(edges_tex, lin, coords.xy, 0.0, vec2<i32>(-1, 0)).g,
      textureSampleLevel(edges_tex, lin, coords.xy, 0.0, vec2<i32>(0, -1)).r,
      textureSampleLevel(edges_tex, lin, coords.zw, 0.0, vec2<i32>(1, 0)).gr);
    var cc = 2.0 * c.xz + c.yw;
    cc = select(cc, vec2<f32>(0.0), d.zw >= vec2<f32>(0.9));
    weights = weights + area_diag(d.xy, cc).yx;
  }
  return weights;
}

// How far past the last fetched texel pair the line really ends, from the search table.
fn search_length(e: vec2<f32>, offset: f32) -> f32 {
  var scale = SEARCH_SIZE * vec2<f32>(0.5, -1.0);
  var bias = SEARCH_SIZE * vec2<f32>(offset, 1.0);
  scale = scale + vec2<f32>(-1.0, 1.0);
  bias = bias + vec2<f32>(0.5, -0.5);
  scale = scale / SEARCH_PACKED;
  bias = bias / SEARCH_PACKED;
  return textureSampleLevel(search_tex, pnt, scale * e + bias, 0.0).r;
}

fn search_x_left(start: vec2<f32>, end: f32, rt: vec4<f32>) -> f32 {
  var uv = start;
  var e = vec2<f32>(0.0, 1.0);
  while (uv.x > end && e.y > 0.8281 && e.x == 0.0) {
    e = edges_at(uv);
    uv = uv - vec2<f32>(2.0 * rt.x, 0.0);
  }
  let offset = -(255.0 / 127.0) * search_length(e, 0.0) + 3.25;
  return rt.x * offset + uv.x;
}

fn search_x_right(start: vec2<f32>, end: f32, rt: vec4<f32>) -> f32 {
  var uv = start;
  var e = vec2<f32>(0.0, 1.0);
  while (uv.x < end && e.y > 0.8281 && e.x == 0.0) {
    e = edges_at(uv);
    uv = uv + vec2<f32>(2.0 * rt.x, 0.0);
  }
  let offset = -(255.0 / 127.0) * search_length(e, 0.5) + 3.25;
  return -rt.x * offset + uv.x;
}

fn search_y_up(start: vec2<f32>, end: f32, rt: vec4<f32>) -> f32 {
  var uv = start;
  var e = vec2<f32>(1.0, 0.0);
  while (uv.y > end && e.x > 0.8281 && e.y == 0.0) {
    e = edges_at(uv);
    uv = uv - vec2<f32>(0.0, 2.0 * rt.y);
  }
  let offset = -(255.0 / 127.0) * search_length(e.yx, 0.0) + 3.25;
  return rt.y * offset + uv.y;
}

fn search_y_down(start: vec2<f32>, end: f32, rt: vec4<f32>) -> f32 {
  var uv = start;
  var e = vec2<f32>(1.0, 0.0);
  while (uv.y < end && e.x > 0.8281 && e.y == 0.0) {
    e = edges_at(uv);
    uv = uv + vec2<f32>(0.0, 2.0 * rt.y);
  }
  let offset = -(255.0 / 127.0) * search_length(e.yx, 0.5) + 3.25;
  return -rt.y * offset + uv.y;
}

// The coverage of the pixel by the line's trapezoid, from the distances to both ends (square
// roots: the table is compressed quadratically) and the crossing edges there.
fn area(sqrt_d: vec2<f32>, e1: f32, e2: f32) -> vec2<f32> {
  var uv = AREA_MAX_DISTANCE * round(4.0 * vec2<f32>(e1, e2)) + sqrt_d;
  uv = AREA_PIXEL * uv + 0.5 * AREA_PIXEL;
  return textureSampleLevel(area_tex, lin, uv, 0.0).rg;
}

// Less blending at a corner, so sharp corners stay a little sharp.
fn corner_rounding(d: vec2<f32>) -> vec2<f32> {
  let left_right = step(d.xy, d.yx);
  return (1.0 - CORNER_ROUNDING_NORM) * left_right / (left_right.x + left_right.y);
}

fn horizontal_corners(w: vec2<f32>, uv: vec4<f32>, d: vec2<f32>) -> vec2<f32> {
  let r = corner_rounding(d);
  var f = vec2<f32>(1.0);
  f.x = f.x - r.x * textureSampleLevel(edges_tex, lin, uv.xy, 0.0, vec2<i32>(0, 1)).r;
  f.x = f.x - r.y * textureSampleLevel(edges_tex, lin, uv.zw, 0.0, vec2<i32>(1, 1)).r;
  f.y = f.y - r.x * textureSampleLevel(edges_tex, lin, uv.xy, 0.0, vec2<i32>(0, -2)).r;
  f.y = f.y - r.y * textureSampleLevel(edges_tex, lin, uv.zw, 0.0, vec2<i32>(1, -2)).r;
  return w * clamp(f, vec2<f32>(0.0), vec2<f32>(1.0));
}

fn vertical_corners(w: vec2<f32>, uv: vec4<f32>, d: vec2<f32>) -> vec2<f32> {
  let r = corner_rounding(d);
  var f = vec2<f32>(1.0);
  f.x = f.x - r.x * textureSampleLevel(edges_tex, lin, uv.xy, 0.0, vec2<i32>(1, 0)).g;
  f.x = f.x - r.y * textureSampleLevel(edges_tex, lin, uv.zw, 0.0, vec2<i32>(1, 1)).g;
  f.y = f.y - r.x * textureSampleLevel(edges_tex, lin, uv.xy, 0.0, vec2<i32>(-2, 0)).g;
  f.y = f.y - r.y * textureSampleLevel(edges_tex, lin, uv.zw, 0.0, vec2<i32>(-2, 1)).g;
  return w * clamp(f, vec2<f32>(0.0), vec2<f32>(1.0));
}

@fragment fn fs_weights(v: V) -> @location(0) vec4<f32> {
  let rt = metrics(textureDimensions(edges_tex));
  let uv = v.pos.xy * rt.xy;
  let pix = v.pos.xy;
  // Start points a quarter texel off the edge (both edges of a texel pair in one fetch) and
  // the search limits.
  let off0 = rt.xyxy * vec4<f32>(-0.25, -0.125, 1.25, -0.125) + uv.xyxy;
  let off1 = rt.xyxy * vec4<f32>(-0.125, -0.25, -0.125, 1.25) + uv.xyxy;
  let off2 = rt.xxyy * vec4<f32>(-2.0, 2.0, -2.0, 2.0) * MAX_SEARCH_STEPS
    + vec4<f32>(off0.xz, off1.yw);

  var weights = vec4<f32>(0.0);
  var e = textureSampleLevel(edges_tex, lin, uv, 0.0).rg;
  if (e.y > 0.0) {
    // An edge on top: a horizontal line, unless it is part of a diagonal.
    let dw = diag_weights(uv, e, rt);
    weights = vec4<f32>(dw, weights.zw);
    if (dw.x == -dw.y) {
      var coords = vec3<f32>(0.0);
      coords.x = search_x_left(off0.xy, off2.x, rt);
      coords.y = off1.y;
      let e1 = edges_at(coords.xy).r;
      coords.z = search_x_right(off0.zw, off2.y, rt);
      let d = abs(round(rt.zz * vec2<f32>(coords.x, coords.z) - vec2<f32>(pix.x)));
      let e2 = textureSampleLevel(edges_tex, lin, coords.zy, 0.0, vec2<i32>(1, 0)).r;
      var w = area(sqrt(d), e1, e2);
      w = horizontal_corners(w, vec4<f32>(coords.x, uv.y, coords.z, uv.y), d);
      weights = vec4<f32>(w, weights.zw);
    } else {
      // A diagonal took this pixel: skip the vertical search.
      e.x = 0.0;
    }
  }
  if (e.x > 0.0) {
    // An edge on the left: a vertical line.
    var coords = vec3<f32>(0.0);
    coords.y = search_y_up(off1.xy, off2.z, rt);
    coords.x = off0.x;
    let e1 = edges_at(coords.xy).g;
    coords.z = search_y_down(off1.zw, off2.w, rt);
    let d = abs(round(rt.ww * vec2<f32>(coords.y, coords.z) - vec2<f32>(pix.y)));
    let e2 = textureSampleLevel(edges_tex, lin, coords.xz, 0.0, vec2<i32>(0, 1)).g;
    var w = area(sqrt(d), e1, e2);
    w = vertical_corners(w, vec4<f32>(uv.x, coords.y, uv.x, coords.z), d);
    weights = vec4<f32>(weights.xy, w);
  }
  return weights;
}

// ---- Neighbourhood blending -----------------------------------------------------------------

@fragment fn fs_blend(v: V) -> @location(0) vec4<f32> {
  let rt = metrics(textureDimensions(color_tex));
  let uv = v.pos.xy * rt.xy;
  // The weights of this pixel's four edges: right (the right neighbour's left edge, its alpha),
  // bottom (the lower neighbour's top edge, its green), and its own left and top.
  var a = vec4<f32>(0.0);
  a.x = textureSampleLevel(blend_tex, lin, uv + vec2<f32>(rt.x, 0.0), 0.0).a;
  a.y = textureSampleLevel(blend_tex, lin, uv + vec2<f32>(0.0, rt.y), 0.0).g;
  let own = textureSampleLevel(blend_tex, lin, uv, 0.0);
  a.w = own.x;
  a.z = own.z;
  // Alpha passes through: the back buffer is not cleared each frame, and a DESTALPHA blend
  // reads what is there.
  if (dot(a, vec4<f32>(1.0)) < 1e-5) {
    return textureSampleLevel(color_tex, lin, uv, 0.0);
  }
  // Blend along the stronger direction only.
  let h = max(a.x, a.z) > max(a.y, a.w);
  var dir_off = select(vec4<f32>(0.0, a.y, 0.0, a.w), vec4<f32>(a.x, 0.0, a.z, 0.0), h);
  var weight = select(a.yw, a.xz, h);
  weight = weight / dot(weight, vec2<f32>(1.0));
  let coord = dir_off * vec4<f32>(rt.xy, -rt.xy) + uv.xyxy;
  let c = weight.x * textureSampleLevel(color_tex, lin, coord.xy, 0.0)
    + weight.y * textureSampleLevel(color_tex, lin, coord.zw, 0.0);
  return c;
}
