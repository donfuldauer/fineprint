# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PetSpring
extends RefCounted
## A damped spring that follows a target and overshoots, and whips made of such springs.

var x := 0.0
var v := 0.0
var _stiffness: float
var _damping: float

func _init(stiffness: float, damping: float) -> void:
	_stiffness = stiffness
	_damping = damping

func step(target: float, delta: float) -> float:
	var n := 3 if delta > 0.018 else 1
	var h := delta / n
	for i in n:
		v += ((target - x) * _stiffness - v * _damping) * h
		x += v * h
	return x

## Springs down a chain: each one follows the one before it, later and softer.
static func whip(count: int, stiffness: float, damping: float) -> Array[PetSpring]:
	var links: Array[PetSpring] = []
	for i in count: links.append(PetSpring.new(stiffness * 0.8 ** i, damping * 0.92 ** i))
	return links

static func step_whip(links: Array[PetSpring], target: float, delta: float) -> void:
	for link in links: target = link.step(target, delta)
