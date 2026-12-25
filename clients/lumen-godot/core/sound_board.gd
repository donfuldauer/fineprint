# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SoundBoard
extends Node
## Music, ambience and effects. audio/sound_board.tscn implements this, as the autoload "Sound".
## Effect names are those of the web version, for example "card.play" (see SfxName in
## clients/lumen/src/contracts.ts).

## Crossfades music and ambience: menu, a battlefield id, or "" for silence.
func scene(_id: String) -> void: pass
## 0 calm .. 1 climax. Moves music layers, smoothed.
func intensity(_value: float) -> void: pass
## Options: pan (-1..1), gain, pitch, delay.
func sfx(_name: String, _options := {}) -> void: pass
## Each 0..1: master, music, effects, ambience.
func volumes(_v: Dictionary) -> void: pass
