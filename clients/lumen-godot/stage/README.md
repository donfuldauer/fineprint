# Stage

Camera, light, post-processing and quality. `stage.tscn` implements the contract `core/stage.gd`:
put one instance in the main scene and find it with `Stage.of(node)`. The editor shows the final
picture. Choose another `mood` on the root node to preview it.

| File | Contents |
|---|---|
| `stage.tscn`, `stage.gd` | The scene, and the code that turns a `Mood` into node values |
| `camera_rig.gd` | Pose, eased moves, pointer sway, breathing, shake |
| `moods/*.tres` | Moods of the four battlefields. `menu` is the neutral light for a scene without a place |
| `quality/*.tres` | What each tier may cost |
| `post/` | Compositor effect: ambient occlusion (ultra), bloom, grade |
| `hemisphere.gdshader` | The hemisphere light as a surrounding that is never visible itself |
| `fog.gdshaderinc` | Exact linear fog for custom shaders |

The web version has no mood of its own for the menu: it shows the battlefield of the chosen deck in
that battlefield's mood, seen from the menu pose of `game/world.ts`. Do the same, and use `menu` only
while there is no battlefield.

## Converting materials from Three.js

These project settings are part of the match: `shading/overrides/force_lambert_over_burley = true`,
`reflections/specular_occlusion/enabled = false`, `screen_space_roughness_limiter` 1.0 and 0.04.

| Three.js | Godot |
|---|---|
| `color: 0x4a5160` | `albedo_color = Color("4a5160")`. A `new Color(r, g, b)` is linear: use `.linear_to_srgb()` |
| `roughness`, `metalness` | `roughness`, `metallic`, the same numbers. Three.js never goes below 0.045 |
| no `ior`, no specular map | `metallic_specular = 0.5`, the default (reflectance 0.04) |
| `emissive`, `emissiveIntensity` | `emission` and `emission_energy_multiplier`, the same numbers |
| `MeshBasicMaterial` | `SHADING_MODE_UNSHADED`. It gets tone mapping, bloom and grade in both versions |
| `toneMapped`, `envMap` | Nothing. Tone mapping comes last for everything, reflections come from the hemisphere |
| `fog: false` | `disable_fog = true`, or `render_mode fog_disabled` |
| shader with `gl_FragColor` in linear HDR | `ALBEDO` in an unshaded shader, or `EMISSION`: also linear HDR |
| `castShadow` on an open surface | `cast_shadow = DOUBLE_SIDED`. Three.js draws back faces into the shadow map, Godot front faces |

**Colors in shaders.** Mark uniforms that hold hex values with `source_color`. Pass linear colors as
`vec3` without the hint.

**Lights.** Energy = intensity / pi. Three.js also takes the mirrored part of the light away from the
diffuse part, so `Stage` uses 0.96 of that energy and `light_specular = 1.03 / 0.96`. Do the same for
your own lights if a surface has to match closely. `PointLight(color, i, distance, 2)` is an
`OmniLight3D` with that energy, `omni_range = distance` and `omni_attenuation = 2` (this follows from
both shader sources, it isn't measured).

**Hemisphere light.** Three.js gives it a diffuse and a mirrored part. A sky of two half spaces with
radiance = color x intensity / pi gives both, and the background stays a plain color. The
sky contribution of 0.955 in the environment only dims the diffuse part, as Three.js does.

**Fog.** Three.js: `smoothstep(near, far, depth)`. Godot takes the distance to the camera in place of
the depth. `Stage` stretches the range by 1.07, the mean ratio. A custom shader can be exact:

```glsl
#include "res://stage/fog.gdshaderinc"
void fragment() { FOG = web_fog(VERTEX); }
```

**Tone mapping.** Both use the same ACES fit. Three.js scales the color by exposure / 0.6 before it,
Godot by exposure x 1.8 and divides by the value of the white point. So exposure x 0.9259 and a white
point of 14.26, where the curve reaches 1, give the same function.

**Bloom.** A port of `UnrealBloomPass`. Leave Godot's glow off.

## Quality

| | low | medium | high | ultra |
|---|---|---|---|---|
| Pixels per point, at most | 1 | 1.25 | 1.75 | 2 |
| MSAA | - | - | 4x | 4x |
| Shadow map | - | 2048 | 4096 in 2 parts | 8192 in 4 parts |
| Bloom | - | yes | yes | yes |
| Ambient occlusion, haze | - | - | - | yes |
| Particles | 0.35 | 0.7 | 1 | 1.4 |

Godot fits its shadows to what the camera sees, while the web version covers a fixed area of 26 x 22. These
sizes give shadows at the table at least the same sharpness. The haze is a trace of volumetric fog,
which a browser can't do. SSIL was tried and left out: beside the bloom nobody sees it.

`set_quality("auto")` guesses from the graphics card and goes down a tier when most frames take
longer than 1/38 s, never up, as in the web version.

`reduced_motion` stops sway, breathing, shake and camera travel, and leaves 15 percent of a flash.
The game sets it.

## Measuring

`lab/stage.tscn` and `lab/stage_bench.web.ts` build the same things on both stages:

```sh
tools/shot.sh res://lab/stage.tscn /tmp/godot.png 0.05 "mood=neon&q=high" 960x540
```

Mean difference per channel on a scale of 0 to 255, at 960 x 540, without bloom:

| | menu | ziggurat | vesper | neon | meridian |
|---|---|---|---|---|---|
| Grey sphere, lit / shaded | 0.3 / 0.2 | 2.2 / 0.1 | 1.2 / 0.1 | 0.1 / 0.2 | 0.1 / 0.2 |
| Metal sphere, side / shaded | 0.4 / 0.2 | 0.1 / 0.6 | 1.4 / 0.6 | 0.3 / 0.2 | 0.2 / 0.1 |
| Metal sphere, edge of the highlight | 5.3 | 4.4 | 4.7 | 6.0 | 6.3 |
| Colored plane | 0.1 | 0.4 | 0.2 | 0.1 | 0.1 |
| Glowing cube | 0.1 | 0.1 | 0.0 | 0.0 | 0.0 |
| Whole picture | 1.6 | 2.6 | 2.2 | 1.4 | 1.5 |
| Whole picture with bloom | 1.6 | 1.9 | 1.9 | 1.2 | 1.3 |

What stays different:

- Three.js widens highlights of curved things a little more, and Godot approximates one term.
- Fog of standard materials differs towards the corners, by 10 to 15 at the horizon of two moods.
- Rough white metal is up to 4 brighter. Where that crosses the bloom threshold it glows earlier.
- Shadows touch what casts them. The web version leaves a thin bright line there. They also reach
  beyond its shadow area.
- `ultra` differs by 2.8 on average, because of the haze.
