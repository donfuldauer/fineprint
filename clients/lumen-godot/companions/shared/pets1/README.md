# Ember and Tock

`companions/ember/ember.tscn` and `companions/tock/tock.tscn` are ready to drop into a scene. Their
root is a `Pet` (`pet.gd`), which implements `core/companion.gd`. They need the autoload `Sound`. With a
`Stage` in the tree they follow its camera and reduced motion.

## Acting

| Part | For |
|---|---|
| `acting/acting.res` | One animation for each performance: emotes, pokes, fidgets and answers to events. Edit them in the node `Acting` |
| Tracks | Bones; the face as properties of the root (`lid`, `smile`, `glow` ...); calls of `cue("...")` for sounds and particles |
| Marker `end` | Where the performance is over. After it, only springs swing out |
| `RESET` | The rest pose. Every clip starts and ends there |
| `Rig` (`pet_rig.gd`, `ember_rig.gd`, `tock_rig.gd`) | A `SkeletonModifier3D` that adds breath, gaze, mood, flinches, springs and clockwork to the clip |
| `Signs`, `Puffs` | A `PetPuff` for each cue with particles. `cue("ding")` fires `Ding` |
| `cues` on the root | A sound for each cue. `voice.<x>` plays `companion.<x>` |
| `pokes`, `fidgets` on the root | Which clips answer the first, second ... poke, and which pass the time |

Tock's wheels and key are turned by its rig, so they have no tracks.

## Looks

`toy_surface.gdshaderinc` is the common surface: tint and shade in the vertex colour, roughness and metal
in UV, a mask in UV2 and CUSTOM0, reflections from `studio.exr`. Values are in `<id>/materials/*.tres`.
`dress_model.gd` is the import script of the models. It stores the rest pose, which the patterns stick to.

## New export

The web version is the source of the models and the first version of the clips:

    node tools/export/export.mjs ember --out /tmp/ember
    cp /tmp/ember/models/ember.glb companions/ember/models/
    godot --headless --path . --import
    godot --headless --path . --script res://tools/export/recipes/pets1_acting.gd -- ember /tmp/ember/acting.json

The last line overwrites `acting.res`, with everything that was animated by hand.

`studio.exr` is the exported `textures/studio.exr` at half its size. Tock has less than 3 kB left of its
1,000,000 bytes.

## Bench and test

`res://lab/ember.tscn` and `res://lab/tock.tscn`; `lab/ember.gd` lists the options. Smoke test:

    godot --headless --fixed-fps 60 --path . res://lab/ember_tock_test.tscn
