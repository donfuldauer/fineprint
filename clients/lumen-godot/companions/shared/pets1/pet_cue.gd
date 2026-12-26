# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PetCue
extends Resource
## The sound of a moment in a clip.

## An effect of the sound board.
@export var sound: StringName
@export var gain := 1.0
@export var pitch := 1.0
