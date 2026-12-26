# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name AmbienceSpeck
extends Resource
## A small event in the ambience, heard now and then from a random side: a bird, a drip, thunder.

@export var takes: Array[AudioStream]
## The same takes in the great hall. Quiet ones are far away: less direct sound, the same hall.
@export var echoes: Array[AudioStream]
## Mean time between two events.
@export_range(0.1, 120.0, 0.1, "suffix:s") var every := 10.0
@export_range(0.0, 1.0, 0.005) var gain := 0.05
@export_range(0.0, 1.0, 0.01) var hall := 0.3
## Random factor on speed and pitch. Bells keep their note.
@export var pitch := Vector2(0.92, 1.09)
