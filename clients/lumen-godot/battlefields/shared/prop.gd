# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Prop
extends Node3D
## Something in a place that answers a click. The scene holds a StaticBody3D on layer 3 with the
## meta "label", whose parent is this node or a child that passes the click on.

@onready var place := Place.of(self)

## Somebody clicked here. The point is in world space.
func poke(_point: Vector3) -> void: pass
