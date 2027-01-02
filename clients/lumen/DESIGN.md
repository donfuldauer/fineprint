# Lumen — design contract

Lumen is Fine Print's reference graphical client: a 3D tabletop that runs in any browser with
WebGL 2 (Chromium, Firefox, WebKit) and in a desktop shell on Linux, Windows and macOS. The plain
`clients/web` table stays the accessibility and parity reference. Lumen is the showpiece.

`src/contracts.ts` holds the TypeScript contract between modules. This file holds everything a type
cannot say. When they disagree, `contracts.ts` wins.

## Art direction

**"A painted miniature theatre at golden hour."** Every scene is a small stage lit by one strong
warm or cold key light, a contrasting rim light, and glowing practicals (lanterns, crystals, neon)
that bloom. Dark, rich surroundings; the play area is calm and readable; the edges are lavish.

- **Value structure first.** Table centre: mid-dark, low contrast, low saturation, so cards pop.
  Edges: silhouettes, depth, haze. Never pure black or pure white surfaces.
- **Palette.** Each battlefield owns two accents and a neutral. Mana hues are fixed:
  W `#f6e3a8`, U `#4da3ff`, B `#a06cd5`, R `#ff6a3d`, G `#5fce6b`, colorless `#c9d2dc`,
  multicolor gold `#e2b65b`.
- **Emissive discipline.** Bloom threshold is 1.0 in linear HDR. Only things that emit light exceed
  it: use 1.5–4 for accents, up to 8 for brief flashes. Large areas never bloom.
- **Material.** Stylised PBR: chunky bevelled forms, hand-painted feel, gradient and edge wear
  baked into procedural textures or vertex colors. No default grey, no untextured flat plane, no
  visible primitive that reads as "a cone".
- **Motion.** Nothing is ever fully still and nothing important is ever hidden by motion. Ease-out
  arrivals, anticipation before hits, 80–120 ms hit-stop on heavy ones, overshoot on settle.
  Ordinary actions finish in under 500 ms, signatures in under 2.6 s.
- **Type.** Cinzel for names and titles, Spectral for rules and flavor text, Manrope for UI.
- **UI material.** Smoked glass over the scene, hairline gold strokes, generous spacing. No
  default browser controls, no emoji, no card-game clip art. Icons are inline SVG drawn for Lumen.

## Originality

All names, art, text, sounds and symbols are original (PROCESS R5). Take *ideas* of clarity and
juice from other digital card games. Never copy their names, logos, mana symbols, frames, layouts
pixel for pixel, or sounds. Mana is drawn as Lumen's own glyphs: W sunburst, U wave, B crescent
moon, R flame, G leaf, colorless diamond, generic number in a round gem. No generative-model or
downloaded assets: everything is made by code in this repository. Fonts come from npm (OFL).

A land shows one glyph for every kind of mana it makes, on its tile and on its frame. Two or three
colors blend in the frame and the halo, more become gold. A land that makes no mana is neutral.

## Space

Right-handed, Y up. The table is the plane y = 0, 1 unit = 1 card width (a card is 1.0 x 1.4).
The local player sits at +Z, opponents at −Z. Camera: `TABLE_POSE` in `src/stage/stage.ts`,
looking down at about 53°. The hand hangs in front of the camera along the bottom edge.

- Play area kept clear and flat at y = 0: |x| <= 8.6, −6.2 <= z <= 6.4. A battlefield puts nothing
  taller than 0.02 inside it, apart from etched or inlaid decoration.
- Rows (z centre): my lands 4.3, my creatures 2.0, centre line 0, their creatures −1.7, their lands −3.9.
- Scenery ring: corners and beyond. Clickable props stand around (±10, z −5…4) and must be visible
  at 16:9 and still partly visible at 4:3. The far side (z < −8) is the backdrop the camera sees
  at the top of the frame; also look good from the low menu camera at (0, 3.2, 15) looking at (0, 1.6, −6).
- Companions stand at (±8.9, 0, 3.4) for me and (±8.9, 0, −4.6) for the opponent, about 1.6 tall.
- Cards lie on the table with the group rotated −90° around X and float 0.05 to 0.4 above it.

## Performance and quality

`ctx.quality` decides. At `high`, target 60 fps on an integrated GPU at 1080p: at most ~250 draw
calls and ~600k triangles in the whole scene. Merge static geometry, instance repeats, share
materials, at most 2 extra real lights per battlefield and none that cast shadows. Particles are
GPU instanced or `Points`, pooled, never allocated per frame. `low` must run without shadows,
bloom or AO and still look good. `low` and `medium` have no multisampling, so a last pass smooths
edges in the finished picture. Dispose everything you create. No `Math.random()` in
`load()` paths: use a small seeded generator so a scene is the same every time. Shaders must
compile on ANGLE/D3D11, Metal and Mesa: GLSL ES 3.00 via Three, constant loop bounds, no
derivatives in branches, `highp` where it matters.

`ctx.reducedMotion` removes shake, flashes and long travel, not information.

## Checking your work

`src/lab/<module>.lab.ts` exports `run(lab)`. Photograph it from `clients/lumen`:

```sh
node tools/shot.mjs "m=<module>&id=<id>&q=high" /path/out.png --at 0.5,1.2 --size 1280x720
```

The clock is stepped at 60 Hz, so pictures are repeatable. The renderer is software: a frame takes
seconds, and other builders share the 4 cores. **Look at the pictures** with the Read tool, judge
them as an art director would, and iterate. The first version is never good enough. Then run
`npx tsc --noEmit`. Other modules may be mid-edit: fix only errors in your own paths. Every
source file starts with the three-line MPL header.

## The showcase set

Four 60-card decks, one per battlefield. `id` is the engine definition id after `lumen.`, and also
the art slug. Tokens and lands are listed once.

### `ziggurat` — Sunlit jungle ruins · deck "Canopy Ascendant" (G/W)
| id | Name | Cost | Type | Rules | Rarity |
|---|---|---|---|---|---|
| dawnpetal_scout | Dawnpetal Scout | {W} | Creature 1/2 | Vigilance | common |
| bramblehide_cub | Bramblehide Cub | {G} | Creature 2/1 | — | common |
| mossveil_caller | Mossveil Caller | {1}{G} | Creature 2/2 | Enters: create a 1/1 Canopy Sprout | common |
| sunspire_lancer | Sunspire Lancer | {1}{W} | Creature 2/2 | Lifelink | uncommon |
| ziggurat_warden | Ziggurat Warden | {2}{W} | Creature 2/4 | Vigilance | uncommon |
| gilded_antlerking | Gilded Antlerking | {2}{G}{W} | Creature 4/4 | Vigilance, lifelink | rare |
| vinebound_colossus | Vinebound Colossus | {3}{G} | Creature 4/4 | Trample | uncommon |
| verdant_surge | Verdant Surge | {G} | Instant | Target creature gets +3/+3 until end of turn | common |
| chorus_of_sprouts | Chorus of Sprouts | {2}{G} | Sorcery | You gain 2 life. When you do, create two 1/1 Canopy Sprouts | common |
| sunken_sanctum | Sunken Sanctum | {2}{W} | Enchantment | Creatures you control get +1/+1 | rare |
| ixaru | Ixaru, the Rooted Sun | {4}{G}{W} | Legendary Creature 7/7 | Vigilance, trample, indestructible | mythic, signature `titan` |

Tokens: `sprout` Canopy Sprout, green 1/1.

### `vesper` — Gothic courtyard at dusk · deck "Vesper Court" (W/B)
| id | Name | Cost | Type | Rules | Rarity |
|---|---|---|---|---|---|
| gravewarden_acolyte | Gravewarden Acolyte | {B} | Creature 1/1 | Deathtouch | common |
| candlelit_sentry | Candlelit Sentry | {W} | Creature 1/3 | — | common |
| vesper_duelist | Vesper Duelist | {1}{W} | Creature 2/1 | First strike | common |
| belfry_keeper | Belfry Keeper | {2}{W} | Creature 2/2 | Enters: create a 1/1 flying Bat | uncommon |
| sanguine_courtier | Sanguine Courtier | {2}{B} | Creature 3/2 | Lifelink | uncommon |
| cathedral_gargoyle | Cathedral Gargoyle | {3}{W} | Creature 2/4 | Flying, indestructible | rare |
| mourning_moth | Mourning Moth | {1}{B} | Creature 1/2 | Flying | common |
| rite_of_ashen_roses | Rite of Ashen Roses | {2}{B} | Sorcery | Destroy target creature | uncommon |
| vigil_for_the_fallen | Vigil for the Fallen | {1}{B} | Sorcery | Draw two cards. You lose 2 life | common |
| last_bell | The Last Bell | {3}{W}{B} | Sorcery | Destroy all creatures | mythic, sweep `bell` |
| countess_orsolya | Countess Orsolya Vane | {3}{W}{B} | Legendary Creature 4/4 | Flying, lifelink | mythic, signature `spectral` |

Tokens: `bat` Belfry Bat, black 1/1 flying.

### `neon` — Rain-slick rooftops · deck "Neon Static" (U/R)
| id | Name | Cost | Type | Rules | Rarity |
|---|---|---|---|---|---|
| gutterspark_runner | Gutterspark Runner | {R} | Creature 1/1 | Haste | common |
| holo_courier | Holo Courier | {U} | Creature 1/1 | Flying | common |
| chrome_ronin | Chrome Ronin | {1}{R} | Creature 2/2 | First strike | uncommon |
| signal_thief | Signal Thief | {2}{U} | Creature 2/2 | Enters: draw a card | common |
| skyrail_enforcer | Skyrail Enforcer | {3}{R} | Creature 4/3 | Haste | uncommon |
| drone_wrangler | Drone Wrangler | {1}{U} | Creature 1/2 | Enters: create a 1/1 Drone | common |
| overvolt | Overvolt | {R} | Instant | 3 damage to any target | common |
| chain_blackout | Chain Blackout | {2}{R} | Sorcery | 2 damage to each creature | rare, sweep `storm` |
| null_route | Null Route | {1}{U} | Instant | Counter target spell | uncommon |
| midnight_download | Midnight Download | {2}{U} | Sorcery | Draw two cards | common |
| kaida_nine | Kaida-9, Storm Circuit | {3}{U}{R} | Legendary Creature 5/4 | Flying, haste. Enters: 3 damage to any target | mythic, signature `storm` |

Tokens: `drone` Scrap Drone, colorless artifact 1/1 flying.

### `meridian` — Crystalline void · deck "Shattered Meridian" (U/B)
| id | Name | Cost | Type | Rules | Rarity |
|---|---|---|---|---|---|
| shardling | Shardling | {U} | Creature 1/1 | Flying | common |
| voidglass_stalker | Voidglass Stalker | {1}{B} | Creature 2/1 | Deathtouch | common |
| facet_golem | Facet Golem | {3} | Artifact Creature 3/3 | — | common |
| meridian_oracle | Meridian Oracle | {2}{U} | Creature 1/3 | Enters: draw a card | uncommon |
| umbral_refractor | Umbral Refractor | {2}{B} | Creature 2/2 | Enters: each opponent loses 2 life, you gain 2 life | uncommon |
| hollow_leviathan | Hollow Leviathan | {4}{U} | Creature 5/5 | Hexproof | rare |
| entropy_lance | Entropy Lance | {1}{B} | Instant | Target creature gets −3/−3 until end of turn | common |
| refract | Refract | {1}{U} | Instant | Return target creature to its owner's hand | common |
| lucid_reservoir | Lucid Reservoir | {2} | Artifact | Tap: add one colorless mana | common |
| meridian_collapse | Meridian Collapse | {4}{B} | Sorcery | Exile all creatures | mythic, sweep `horizon` |
| nyxaltis | Nyxaltis, the Unlit Star | {4}{U}{B} | Legendary Creature 6/6 | Flying, hexproof | mythic, signature `eclipse` |

Tokens: none.

### Lands (full-art, one mana ability each)
`sunfield` Sunfield (W, Plains), `tidemere` Tidemere (U, Island), `duskfen` Duskfen (B, Swamp),
`emberpeak` Emberpeak (R, Mountain), `greenhollow` Greenhollow (G, Forest).

Deck shape: 24 lands (12/12), 4 of each common and uncommon, 3 of each rare, 2–3 of each mythic, adjusted to 60.

## Data the client loads

`public/data/lumen.fpdb` (built, never committed) and `public/data/lumen.json`:

```jsonc
{
  "formatId": "core-duel",
  "decks": [{ "id": "ziggurat", "name": "Canopy Ascendant", "description": "…", "colors": ["G","W"],
              "hero": "ixaru", "deck": { "main": [{ "cardDefId": "lumen.ixaru", "count": 2 }], "sideboard": [] } }],
  "byFormat": { },
  "cards": { "lumen.ixaru": { "name": "…", "description": "rules text", "flavor": "…", "cost": "{4}{G}{W}",
    "types": ["Creature"], "typeLine": "Legendary Creature — Titan", "power": 7, "toughness": 7,
    "keywords": ["VIGILANCE"], "colors": ["W","G"], "rarity": "mythic", "art": "ixaru",
    "signature": "titan", "sweep": null, "token": false, "land": null, "set": "ziggurat" } }
}
```

## Illustrations

`public/art/<slug>.webp`, 640 x 896, painted colour. `public/art/<slug>.d.webp`, 320 x 448, grey depth:
white is nearest. The focus of the picture sits in the upper 60% (centre about 50%, 40% from the
top), because a full card covers the lower part with its text and a tile crops to the square
from 6% to 77% of the height. Edges must survive a 4% parallax shift.

`src/portraits.json` lists the faces that players can wear. They come from illustrations of cards and from the
paintings in `art/portraits`, which belong to no card. `focus` and `zoom` say which part the circle shows, and
`node tools/portraits.mjs` cuts it out to `public/art/face_<id>.webp`, 320 x 320. The list does not depend on
the loaded cards. Both versions use it.

## Ownership

| Path | Module |
|---|---|
| `src/contracts.ts`, `src/stage/`, `src/host/`, `src/game/`, `src/main.ts`, `index.html` | Integration |
| `cards/`, `tools/data.mjs`, `xtask/src/lumen_db.rs` | Card data |
| `art/`, `tools/bake.mjs`, `public/art/` | Illustration |
| `src/cards/` | Card rendering, frames, sleeves |
| `src/battlefields/` | Battlefields and props |
| `src/companions/` | Companions |
| `src/vfx/` | Effects |
| `src/audio/` | Sound |
| `src/ui/` | Menus, HUD, choice panels |
| `desktop/` | Desktop shell |
