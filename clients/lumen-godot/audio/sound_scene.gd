# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SoundScene
extends Resource
## How a place sounds: music in layers, ambience, and the effects that follow its key.

## Layers of one piece. All files have the same length and loop at the same sample.
@export var music: AudioStreamSynchronized
## One range of intensity for each layer: silent below x, full above y. Zero is always heard.
@export var ranges: PackedVector2Array
@export var bed: AudioStream
@export_range(0.0, 1.0) var bed_gain := 0.2
@export var specks: Array[AmbienceSpeck]
@export var effects: Dictionary[StringName, AudioStreamRandomizer]

func level(layer: int, intensity: float) -> float:
	var r := ranges[layer]
	return 1.0 if r == Vector2.ZERO else smoothstep(r.x, r.y, intensity)
