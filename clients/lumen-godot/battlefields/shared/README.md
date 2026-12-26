# Shared parts of the battlefields

A place is a scene whose root extends `Place` (`place.gd`). `ziggurat/` is the complete example.

| Part | For |
|---|---|
| `place.gd` | Clock, breeze, gusts, surge, sunlight. Helpers: `after`, `glide`, `sfx`, `shake`, `flash` |
| `prop.gd`, `handle.gd` | Clickable things, and a moving part that holds the clickable body |
| `burst.gd` + `particles/burst.gdshader` | One-shot sprays. `fire()` where it stands, or `fire(point)` |
| `drift.gd` + `particles/drift.gdshader` | Endless motes, petals, haze and birds in a box |
| `halo.gd` | A fixed glow, flame or ring with a `level` |
| `particles/*.tres` | The quads for all of them, by kind: glow, petal, leaf, smoke, spark, drop, chip, flame, halo, bat, bird, ring |
| `spring.gd`, `pendulum.gd`, `tumbler.gd` | Small physics that plays the same way every time |
| `water.gd` + `shaders/water.gdshader` | Flowing water with ripples |
| `shaders/surface.gdshader` | Stone, wood and metal with triplanar relief and moss. `#define TABLE` adds the baked carving |
| `shaders/foliage.gdshader` | Leaves that sway and glow through |
| `shaders/shafts.gdshader`, `falls.gdshader` | Light shafts, waterfalls |
| `shaders/place.gdshaderinc` | Reflections, ambient light and the reflection model of the web version |

- `Place` writes the global shader parameters `place_*` of the project settings each frame. The world
  clock is `place_time`, not `TIME`, so pictures are repeatable and a pause stops everything.
- Materials bring their own ambient light and reflections (`environment.exr` and the fill light of the
  mood). The stage only needs the key light, the rim light and fog.
- Rim, key and lamp light is multiplied by `Place.sun`.
- Many materials carry a `canopy` texture: `canopy_kind` is leaves, or moonlight through windows.
- Look at a place with `res://lab/battlefield.tscn`. Its script lists the options.
