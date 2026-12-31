# Lumen in Godot — design contract

This is the native version of [Lumen](../lumen/README.md). It is the same client: the same art
direction, places, companions, cards, effects, sound, screens and behavior. What differs is how it
is built. The web version is code that draws. This one is a Godot project that a game team could
open and take over: scenes, materials, animations, particles, audio buses and themes are assets.

**The web version is the specification.** [Its design document](../lumen/DESIGN.md) holds the art
direction, originality rules, palette, space and showcase set, and all of it applies here. When a
detail is unclear, read the matching file in `clients/lumen/src` and photograph it with
`node tools/shot.mjs` there. Copy its numbers. `core/` holds the contracts between modules.

## Architecture

```
rules engine (Rust) ── rust/ GDExtension: match host, computer players, redaction, worker thread
                              │ frames and answers (signals, Dictionaries)
                        game/ match flow, table, motion, input, storage
        ┌──────────┬──────────┼──────────┬────────────┬─────────┐
     stage/      cards/     vfx/   battlefields/  companions/  audio/  ui/
```

| Path | Contents |
|---|---|
| `core/` | Contracts: data classes, and base classes that the modules implement |
| `rust/` | The extension. No presentation, no Godot scene access |
| `game/` | Main scene, match flow, table, motion, input, storage |
| `stage/` | Camera rig, lights, environment, post-processing, quality tiers |
| `cards/` | Card scene, shaders, sleeves, layout of printed faces |
| `vfx/` | Particle scenes, trails, arrows, signatures |
| `battlefields/<id>/`, `companions/<id>/` | One scene each with its models, materials and animations |
| `audio/` | Bus layout, streams, music and effect players |
| `ui/` | Theme, icons, menus, heads-up display, decision panels |
| `lab/` | Bench scenes to look at one module at a time. Not exported |
| `tools/` | Asset export from the web version, pictures, checks |
| `shared/` | Copy of the art and card data of `clients/lumen`, made by `tools/sync.mjs`. Not committed |

- **Engine code decides rules, GDScript presents.** GDScript never works out what is legal.
- **Hidden information stays in Rust** (REQ-CORE-004). A frame holds only what the viewer may see.
  `revealed` holds the library cards that an open question shows to the one who answers it. They have
  names in the panel, and never in the log, which outlives a handoff.
- **Ids never reach the screen.** `MatchState` turns the engine's labels into names and card text, and
  what nobody may know is "a card you can't see".
- **Assets before code.** A thing that an artist or designer would want to change is a scene, a
  resource or an exported property: a mesh is a `.glb` or `.res`, a look is a `.gdshader` with a
  `.tres` material, a particle effect is a `GPUParticles3D` scene, movement that repeats is an
  `AnimationPlayer` or `AnimationTree`, the interface look is `ui/theme.tres`. Code connects them.
- **Models and sounds come out of the web version** through `tools/export/`, which runs its
  builders and writes standard files. The files are committed, so nobody needs the tools to open
  the project, and a file can be replaced by a better one made by hand.

## Conventions

- Godot 4.7, Forward+, GDScript with static types everywhere, indented with tabs. Every `.gd`, `.gdshader`, `.rs`, `.mjs` and `.sh` file starts with the MPL header.
- Space is that of the web version, number for number: right-handed, Y up, a card is 1.0 x 1.4.
- **Light:** Three.js divides by pi, Godot doesn't. Energy = web intensity / pi, for every light.
- **Color:** hex values in the web version are sRGB, `new Color(r, g, b)` values are linear. Godot
  colors in materials are sRGB unless the shader uniform lacks `source_color`.
- Post-processing order: scene, bloom, grade, tone mapping (the ACES fit of Three.js), sRGB.
- `Stage.of(node)` finds quality, reduced motion, shake and flash. `Sound.sfx("card.play")` plays.
- Modules don't reach into each other. They use `core/`, and scenes find what they need through
  exported properties.
- Free what you spawn, pool what you spawn often. No work per frame for things that don't move.
- Motion at 60 Hz must not depend on frame rate. Seeded random numbers in anything that is built.
- Interface text is never built with BBCode from untrusted strings: escape them.
- A coroutine that never goes on keeps its variables until its object is gone. One that may be left
  waiting runs in a node that is freed with what it waits for, and never holds its own object.
- Everything asked for with `load_threaded_request` is collected, at the latest in `_exit_tree`.
- After `Main.quit()` nothing new begins. The program ends when the mixer has let go of every sound
  (`Sound.is_silent()`), because what it still holds then is never freed.
- `_init` of a script in a scene leaves properties alone that a scene sets. The editor saves them
  before the script.
- A new kind of material on the table or in the interface is drawn once in
  `game/loading/warm_up.gd`, so that its pipelines are ready before play. `game/loading/rehearsal.gd`
  does the same for the next lower quality.
- The renderer builds the pipelines of everything new before it draws the next picture, so
  `core/unveil.gd` shows new things a few at a time. On the first start with a graphics card the
  loading screen prepares only the menu. `game/loading/backstage.gd` prepares cards, effects, places
  and companions behind it, far away from the game and before a camera of its own. A match that starts
  earlier waits for what it needs. While nobody waits, it rests longer after a slow picture and stops
  while the player moves the mouse, holds a button or presses a key. What is ready is in `user://warm.txt`.
- A place that is only prepared has `backstage` set. It must not change what all places share, such as
  global shader parameters.
- A shader that moves the vertices of `draw_mesh` gets them as they are in the mesh. The transform of
  the call comes later.

## Budgets

At `high`: 60 frames a second on an integrated GPU at 1080p, at most 250 draw calls and 600k
triangles. `low` runs without shadows, glow or ambient occlusion and still looks good. `ultra` may
use what a browser can't: volumetric fog, SSIL, more particles. It must keep the same design.
Committed binary assets of this folder stay under 65 MB in total: at most 25 MB of audio, 6 MB for
each battlefield and 1 MB for each companion.

## Checking your work

```sh
tools/shot.sh res://lab/cards.tscn /path/out.png 0.5,1.2 "style=glass" 1280x720
```

Compare each picture with the same moment of the web version, side by side, and iterate until a
person has to look twice. A difference that stays is listed in `PARITY.md` with its reason.
