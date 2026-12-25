# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name NeonLamp
extends Marker3D
## A light that shines on the deck and shows up in its water. The deck finds the lamps of its place, up to 12.

const GROUP := &"neon_lamp"

@export var color := Color.WHITE
@export var gain := 1.0
## Size of the light itself, for its reflection.
@export var radius := 0.3
## Channel of the mains, see power.gd.
@export_range(0, 23) var channel := 0

func _enter_tree() -> void: add_to_group(GROUP)
