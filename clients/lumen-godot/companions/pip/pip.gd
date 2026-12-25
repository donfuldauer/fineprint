# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends "res://companions/shared/pets2/actor.gd"
## A very small mountain with a very big flower.

@export_group("Flower")
@export var bloom: Node3D
@export var pollen: GPUParticles3D

func _shed(_power: float, share: float) -> void:
	pollen.amount_ratio = clampf((2.6 + maxf(0.0, acting.special) * 7.0) / 11.0, 0.0, 1.0) * share
	(motes.get_node(^"Fireflies") as GPUParticles3D).amount_ratio = pollen.amount_ratio

func _burst() -> void:
	_fire(^"Joy", bloom)
	_say("prop.petal", 0.45, 1.1)

func _cue(what: String) -> void:
	match what:
		"pollen":
			_fire(^"Sneeze", bloom)
			_say("prop.petal", 0.4, 1.3)
		"blast":
			_fire(^"Blast", bloom)
			_say("prop.petal", 0.45, 1.1)
			_say("companion.surprise", 0.8, 0.8)
			var stage := Stage.of(self)
			if stage: stage.shake(0.06)
		"stomp":
			_fire(^"Stomp")
			_say("prop.stone", 0.35, 0.8)
		"knock": _say("prop.stone", 0.2, 1.7)
		"shed":
			_fire(^"Petal", bloom)
			_say("prop.petal", 0.25, 0.7)
