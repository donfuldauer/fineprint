<!-- This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
     If a copy of the MPL was not distributed with this file, You can obtain one at
     https://mozilla.org/MPL/2.0/. -->

# Painting illustrations

Every picture in Lumen is a small GLSL scene, ray marched in headless Chromium and then put through
a painter's pass (edge-keeping smoothing, visible strokes, ink accents, bloom, grade, canvas).
One file per picture: `art/<plane>/<slug>.glsl`, where `<plane>` is `ziggurat`, `vesper`, `neon`,
`meridian`, `lands` or `portraits`. Tokens live in the folder of their deck. `portraits` holds faces that
players can choose and that belong to no card: add them to `src/portraits.json` and run `node tools/portraits.mjs`.

```sh
node tools/bake.mjs ixaru --preview /tmp/me                      # 320 x 448 PNG, seconds
node tools/bake.mjs ixaru --preview /tmp/me --size 480 --sheet /tmp/me/s.png --cols 1
node tools/bake.mjs vesper --preview /tmp/me --sheet /tmp/me/vesper.png --cols 4
node tools/bake.mjs ixaru                                        # final: public/art/ixaru.webp + .d.webp
node tools/bake.mjs all --only-sheet /tmp/all.png --cols 6       # contact sheet of what is baked
node tools/bake.mjs gallery --preview /tmp/me                    # what the kits look like
```

The sheet shows each picture large, then at 120 px, as a battlefield tile, and its depth map.
**Always look at the sheet.** If the 120 px version is not clear, no detail will save it.

Start from the exemplar closest to your subject: `ziggurat/ixaru` (giant, wood and stone, many
lights), `meridian/facet_golem` (crystal, mirror floor, void), `lands/duskfen` (night, lanterns,
water), `lands/sunfield` (backlight, blades), `lands/emberpeak` (lava, smoke, lightning),
`lands/greenhollow` (light shafts, plants), `lands/tidemere` (moon, sea). For people and animals
see `lib/gallery/figures.glsl` and `creatures.glsl`.

## Template

```glsl
// (three-line MPL header)
// Slug: one sentence that says what the picture is about.
//@ focus 0.5 0.38 0.40
//@ exposure 1.0
#define STEPS 160

void scene() {
  S.ro = vec3(0, 1.3, 6); S.ta = vec3(0, 1.3, 0); S.focal = 2.2;           // camera
  S.keyDir = dirAz(-50.0, 40.0); S.keyCol = vec3(3.0, 2.4, 1.6);            // one strong key
  S.rimDir = dirAz(145.0, 25.0); S.rimCol = vec3(0.8, 1.4, 2.6);            // contrasting rim
  S.skyCol = vec3(0.12, 0.16, 0.28); S.groundCol = vec3(0.08, 0.05, 0.04);  // dim fill
  S.fogCol = vec3(0.05, 0.07, 0.14); S.fog = 0.03;
  S.lp[0] = vec3(0.4, 1.0, 0.6); S.lc[0] = vec3(5, 2.4, 0.7); S.lr[0] = 0.5; // a practical
}
vec3 sky(vec3 rd) { return skyGrad(rd, vec3(0.01, 0.02, 0.06), vec3(0.3, 0.14, 0.12), vec3(0.03), 0.25); }
vec4 map(vec3 p) {                      // distance and material ids
  vec4 r = O(p.y, 0.0);                 // O(distance, id)
  float bd = ball(p - vec3(0, 1, 0), 1.3);
  if (bd > 0.3) return U(r, O(bd, 1.0));           // bounding volume: cheap when far away
  return SU(r, O(gem(p - vec3(0, 1, 0), vec3(0.6, 0.9, 0.5), 1.0), 1.0), 0.05);
}
float detail(vec3 p, float id, vec3 n) { return 0.04 * fbm(p * 6.0, 5); }  // bump, not geometry
Mat material(float id, vec3 p, vec3 n, float k) {
  if (id == 1.0) return mStone(p, vec3(0.4, 0.36, 0.3), 2.0);
  return mStone(p, vec3(0.12), 1.0);
}
void fx(vec2 uv, vec3 ro, vec3 rd, float t, inout vec3 col, inout float z) {  // painted over the result
  col += halo(ro, rd, t, S.lp[0], 0.3, vec3(0.4, 0.2, 0.05));
  embers(uv, 1.0, 4.0, 0.004, vec2(0.3, 1.0), vec3(2.0, 0.8, 0.2), 2.0, col, z);
}
```

`scene`, `map` and `material` are required. `sky`, `detail`, `fx` and `media` are optional.
`uv.y` runs from -1 (bottom) to 1 and `uv.x` over ±0.714. The centre of interest belongs near
`uv = (0, 0.2)`; keep nothing vital below `uv.y = -0.4` (card text) and keep the silhouette 6%
inside the sides (parallax). Colours are linear: middle grey is 0.18 and a "dark blue" is 0.02.

**`//@` settings** (defaults by plane are in `tools/bake.mjs`): `focus x y radius` (y from the top, up to
three lines; sharp inside, loose strokes outside), `exposure`, `contrast` 0..1, `saturation`,
`vignette`, `bloom`, `ink`, `brush` (stroke size), `lift r g b`, `gain r g b`, `inkCol r g b`,
`near` and `far` (depth map range, normally found automatically).

**`#define` before use**: `STEPS` (150), `STEPK` (0.85, lower it when thin or warped shapes tear),
`BOUNCES 2` (mirrors and water), `SHAFTS n` with `SHAFT_FAR` (then set `S.shafts`, about 0.02 to 0.06),
`MEDIA n` with `MEDIA_RANGE vec2(from, to)` (volumes: `vec4 media(vec3 p)` returns light and
density), `SHADOW_STEPS`, `SHADOW_MAX`.

**`S` fields**: `ro ta focal roll near far`, `keyDir keyCol keySoft`, `rimDir rimCol`, `skyCol groundCol`,
`fogCol fogSun fog fogY fogTop` (density, height falloff, height up to which it is full), `ao` (occlusion
radius: about a tenth of the subject; it also scales crystal interiors and edge wear), `shafts`,
`lp[4] lc[4] lr[4]`. Light directions point **toward** the light. The camera looks down -z.

## Kit

Shapes return a distance, or `vec2(distance, part)`. Everything stands on y = 0 and faces +z.

**core** — `rot(a) hex(0xrrggbb) dirAz(azimuth, elevation) toLocal(p, origin, fwd, up) remap sat sq lum`
· `hash1 hash2 hash22 hash33 noise noise2 fbm(p, oct) fbm2 ridged ridged2 billow2 warp(p, freq, amount) warp2`
· `voronoi voronoi2` → (distance, border, cell hash)
· `O U SU(a, b, k) CUT(a, d) smin smax onion extrude rep repN polar(p, n, out id) bendX twistY`
· `ball ellipsoid box(p, half, round) box2 cyl(p, r, halfHeight, round) torus seg limb(p, a, b, ra, rb) cone frustum octa hexPrism tri2`
· `bezier(p, a, b, c)` → (distance, t) · `tube(p, a, b, c, ra, rc)`

**sky** — `skyGrad(rd, zenith, horizon, below, glow) sunDisc(rd, dir, size, col, halo) moonDisc(rd, dir, size, col, phase)`
· `stars(rd, density) nebula(rd, a, b, c, seed) cumulus(rd, sunDir, scale, cover, lit, shade, seed) cirrus(rd, scale, cover, col, seed)`
· light in space: `halo(ro, rd, t, p, r, col) haloLine(ro, rd, t, a, b, r, col) bolt2(uv, a, b, seed, jag, width) rays(uv, src, aim, spread, seed)` (painted shafts, far cheaper than `SHAFTS`)
· foreground: `embers(uv, seed, count, size, dir, col, near, col, z) flakes(uv, seed, count, size, kind, a, b, near, col, z)`
  (0 petals, 1 leaves, 2 shards) `rain(uv, seed, density, slant, c, col) dab(col, z, c, a, depth)`

**figure** (1.8 tall) — `Fig f = figStand();` then move `hip chest neck head face shL elL haL shR elR haR hpL knL ftL hpR knR ftR w`
(L is the viewer's right) · `figBody(p, f) figPlate(p, f)` → steel, trim
· head space `h = toLocal(p, f.head, f.face, vec3(0,1,0)) / 0.12`, multiply the distance by 0.12: `face(h) eyes(h) hood(h) helm(h, crest) lock_(h, a, b, c, r, seed)` (hair)
· `robe(p, a, b, ra, rb, folds, open, seed) cape(p, topCentre, w0, w1, len, wind, folds, seed)`
· `sword(p, grip, dir, edge, len, width) spear(p, grip, dir, back, fwd, r)` → blade, fittings, grip · `shield(p, o, dir, r) lantern(p, s)`

**creature** — `Quad q = quadStand(); quadBody(p, q)`, head space `toLocal(p, q.head, q.muzzle, up) / q.headS`: `beastEyes beastEars(h, len)`
· `antlers(p, s) horn(p, a, b, c, r, rings) tentacle(p, a, b, c, ra, rc, under, n)`
· `wing(p, s, fold) wingBat(p, s, fold)` (mirror with `abs(p.x)`) · `scales(p2) strands(p, dir, freq)` (fur)
· `gem(p, half, seed)` (cut stone, ice, armour chunks) `crystal(p, r, h, seed) crystals(p, r, h, n, seed)`

**world** — `stepPyramid(p, w, h, n, stair) spire(p, r, h) keep(p, r, h) column(p, r, h) lancet2 roundArch2 city(p, cell, lo, hi, seed)`
· `windows(u, lit, seed) bricks(u)` (patterns) · `rock(p, half, seed) gnarl(p, a, b, c, ra, rc)` (roots, boughs) `branches(p, len, r, spread, levels)`
· `foliage(p, half, seed) leaves(p, freq) frond(p, a, b, c, w, leaflets) blades(p, h, cell, wind, ear, seed)`

**materials** — `mat(col, rough) mStone(p, base, scale) mGold(p) mSteel(p, tint) mCloth(p, c) mSkin(c) mFur(p, dark, light) mBark(p, c)`
`mLeaf(p, dark, light) mCrystal(deep, edge) mNeon(c, k) mWater(deep) mLava(p, scale, heat) coat(m, p, n, c, amount)` (moss, snow, dust).
Then adjust fields: `rough metal emi sss sheen glass mirror bump ink wear`.

## What makes the picture

1. **Silhouette, then value, then colour.** Dark subject on a lit sky or lit subject on a dark one.
   Put the brightest shape (moon, halo, portal, eclipse) directly behind or inside the subject.
2. **Two hues and a spark.** Cool scene, warm heart (or the reverse). `facet_golem` is all blue and violet except its coal.
3. **Stay dark.** The usual first render is too bright and milky. Lower `skyCol`, `fogCol` and halos before exposure.
   Fog at 0.1 already looks grey; bright fog kills the picture.
4. **Emission 2 to 4** in small shapes. More than that only makes white blobs.
5. **Pose with diagonals**: twist hips against shoulders, one foot forward, a cape in the wind, a weapon crossing the frame. Low camera makes heroes.
6. **Faces**: hood, helm or mask, `eyes()` with `mNeon`, hair with 6 to 10 `lock_`s. Light them from the side or behind.
7. **Break every primitive**: `warp` the point, add `gem` plates, moss, cracks, folds. `detail()` costs little, so use it everywhere.
8. **Depth in three layers**: something dark and close in a lower corner, the subject, a hazy background with a hint of the plane.
9. **Scale** comes from small familiar things: birds, trees, stairs, windows.

## Timing and pitfalls

- An idle 4-core machine paints a preview in 5 to 30 s and a final in 40 s to 2 minutes; expect several times that when others are baking.
  Run long bakes in the background. March time grows with the cost of `map()`
  times its call count (about 100 per pixel). Compile time is well under a second.
- Wrap each group in a bounding volume: `if (bd > 0.3) r = U(r, O(bd, id)); else { ... }`. The bound must enclose the whole
  group. A cut-off limb or a flat slice in the air means that it does not.
- When you return early from a region (`if (p.y < 2.0) {...}`), also limit the distance outside it:
  `else r.x = min(r.x, p.y - 2.0 + 0.3);`. Otherwise rays jump over the group.
- Holes, dotted edges and ghost slices are overstepping: lower `STEPK` to 0.7, or scale the shape's distance by 0.6. After
  `p / s` multiply the distance by `s`.
- Contour lines or smears near the horizon mean that `STEPS` ran out.
- Domain repetition needs a look at the neighbour cells, or a gap in every cell.
- `detail()` amplitude is in world units: 0.02 to 0.1 for a person-sized subject.
- `polar` returns the sector along +x, and ids run from -n/2 to n/2.
- Seeds are ordinary floats. Never use time or anything that changes between runs.
- Previews have one sample per pixel. Fine blades and hair look dotted there and smooth in the final.
- Particles are not in the depth map, so they move with whatever is behind them. Keep flakes few and away from faces.
- Compiler messages name the right file (`scene.glsl` is yours).
