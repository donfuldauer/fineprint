# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Spring
extends RefCounted
## Spring for squash, tilt and glow.

var x: float
var target: float
var v := 0.0
var stiffness: float
var damping: float

func _init(start := 0.0, stiff := 160.0, damp := 12.0) -> void:
	x = start
	target = start
	stiffness = stiff
	damping = damp

func step(delta: float) -> float:
	var n := maxi(1, ceili(delta / 0.01))
	var h := delta / n
	for i in n:
		v += ((target - x) * stiffness - v * damping) * h
		x += v * h
	return x
