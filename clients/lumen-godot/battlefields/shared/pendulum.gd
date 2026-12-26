# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Pendulum
extends RefCounted
## A hanging thing: two damped angles. x swings forward, z sideways.

var angle := Vector2.ZERO
var v := Vector2.ZERO
var stiffness: float
var damping: float
var limit: float

func _init(stiff := 14.0, damp := 0.7, most := 1.0) -> void:
	stiffness = stiff
	damping = damp
	limit = most

func kick(push: Vector2) -> void: v += push

func step(delta: float, wind := Vector2.ZERO) -> void:
	var n := maxi(1, ceili(delta / 0.012))
	var h := delta / n
	for i in n:
		v += (wind - damping * v - stiffness * Vector2(sin(angle.x), sin(angle.y))) * h
		angle += v * h
		for k in 2:
			if absf(angle[k]) > limit:
				angle[k] = signf(angle[k]) * limit
				v[k] *= -0.4
