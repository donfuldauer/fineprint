# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends "res://companions/shared/pets2/actor.gd"
## Fell out of the night sky and liked the snacks.

@export_group("Night")
@export var heart: Node3D
@export var stars: GPUParticles3D
@export var haze: GPUParticles3D

func _hover() -> float: return lerpf(hover, -0.45, clampf(acting.hide, 0.0, 1.0))

func _shed(power: float, share: float) -> void:
	stars.amount_ratio = clampf((8.0 + maxf(0.0, power) * 22.0) / 44.0, 0.0, 1.0) * share
	haze.amount_ratio = stars.amount_ratio

func _burst() -> void:
	_fire(^"Joy", heart)
	_say("prop.crystal", 0.35, 1.2)

func _cue(what: String) -> void:
	match what:
		"chime": _say("prop.crystal", 0.3, 1.5)
		"smoke": _fire(^"Smoke")
		"melt":
			_fire(^"Melt")
			_say("companion.sad", 0.4, 0.7)
		"eyes": _fire(^"Glints")
		"rise":
			_fire(^"Rise")
			_say("prop.crystal", 0.35, 1.2)
		"boo":
			_burst()
			_say("companion.surprise", 0.9, 0.6)
			var stage := Stage.of(self)
			if stage: stage.shake(0.08)
