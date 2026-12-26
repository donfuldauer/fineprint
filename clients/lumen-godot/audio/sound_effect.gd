# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SoundEffect
extends Resource
## One effect of the board. Its files already hold their share of room and hall.

## The takes of the effect. Empty when every scene has its own in SoundScene.effects, in its key.
@export var takes: AudioStreamRandomizer
## When the stage is full, effects of lower rank give way first.
@export_range(1, 5) var rank := 1
## Seconds of the sound itself. What follows is reverberation and doesn't count as a busy voice.
@export_range(0.0, 20.0, 0.001, "suffix:s") var body := 1.0
## Music level while the effect speaks. 1 leaves the music alone.
@export_range(0.0, 1.0) var duck := 1.0
@export_range(0.0, 10.0, 0.05, "suffix:s") var duck_hold := 0.0
