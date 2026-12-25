# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PetBody
extends AnimatableBody3D
## What a click hits. It rides on a bone and passes the click on. The meta "label" is what the
## pointer shows.

@export var pet: Companion

func poke(point := Vector3.ZERO) -> void: pet.poke(point)
