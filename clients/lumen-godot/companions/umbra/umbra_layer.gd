# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends "res://companions/shared/pets2/live_layer.gd"
## Umbra floats, and its wings, antennae, tail and hood never rest.

const SIDES: Array[String] = ["L", "R"]
const TAIL := 5

var _ants: Array[Whip] = [Whip.new(3, 150, 7), Whip.new(3, 150, 7)]
var _tail_x := Whip.new(TAIL, 60, 7)
var _tail_z := Whip.new(TAIL, 60, 7)
var _hood_x := Whip.new(3, 80, 7)
var _hood_z := Whip.new(3, 80, 7)

func _move(skeleton: Skeleton3D, delta: float) -> void:
	var hide := clampf(acting.hide, 0.0, 1.0)
	var  wide := squash * 0.5 * (1.0 + hide * 0.25)
	var root := skeleton.get_bone_pose_position(_bone(&"root"))
	var lift := (sin(clock * 1.5) * 0.035 - (acting.y * 0.75 if still else 0.0)) * (1.0 - hide)
	var x := (acting.x + shift.x) * 0.3 if still else root.x + shift.x
	skeleton.set_bone_pose_position(_bone(&"root"), Vector3(x + sin(clock * 0.8) * 0.02, root.y + lift, root.z + shift.y))
	if still: skeleton.set_bone_pose_rotation(_bone(&"root"), Quaternion.IDENTITY)
	_grow(&"root", Vector3(wide, -squash * (1.0 - hide), wide))
	_rotate(&"body", Vector3(lean * 0.9, 0.0, -sway))
	_rotate(&"head", Vector3(_bow() * 0.9 - lean * 0.4, turn * 0.9, -tilt + sway * 0.3), EULER_ORDER_YXZ)
	_shift(&"head", Vector3(0.0, sin(clock * 1.5 - 0.8) * 0.01, 0.0))
	_hood_x.step(_turning * 0.07 - sway * 0.5 + sin(clock * 0.9) * 0.08, delta)
	_hood_z.step(_bow() * 0.3 - (minf(0.0, acting.ears + ears) - minf(0.0, acting.ears)) * 0.3, delta)
	for i in 3:
		_rotate("hood%d" % i, Vector3(_hood_z.at(i) * (0.5 if i else 0.25), _hood_x.at(i) * (0.7 if i else 0.25), _hood_x.at(i) * 0.3))
	# Folded, the wings hang as a cloak around the shoulders. Open, they beat.
	var spread := clampf(0.13 + acting.special * 1.05 + maxf(0.0, acting.y * (0.25 if still else 1.0)) * 0.35, 0.0, 1.25)
	var phase := clock * (2.2 + spread * 9.0) - 0.3
	for i in 2:
		var side := SIDES[i]
		var s := 1.0 - 2.0 * i
		var  ant := _ants[i]
		ant.step(ears * 0.42 + s * _turning * 0.04 + sin(clock * 1.9 + i * 1.3) * 0.06, delta)
		for k in 3:
			_rotate("ant%s%d" % [side, k], Vector3(-ant.at(k) * 0.12, 0.0, s * ant.at(k) * (0.5 if k else 0.55)))
			var flap := sin(phase - k * 0.55) * (0.05 + spread * 0.22)
			_rotate("wing%s%d" % [side, k], Vector3(0.0, -s * flap * (0.55 if k else 1.0), 0.0), EULER_ORDER_ZYX)
			if k < 2: _rotate("hind%s%d" % [side, k], Vector3(0.0, -s * sin(phase) * (0.05 + spread * 0.26) * 0.8, 0.0), EULER_ORDER_ZYX)
		_shift("paw" + side, Vector3(0.0, sin(clock * 1.5 + i) * 0.006, 0.0))
	var swing := acting.wag + wag
	_tail_x.step(-sway * 0.8 - _sliding * 0.35 - _turning * 0.04 + sin(clock * 1.3) * 0.12 + sin(clock * (3.0 + swing * 6.0)) * swing * 0.2, delta)
	_tail_z.step(sin(clock * 1.1 + 1.0) * 0.08, delta)
	for i in TAIL: _rotate("tail%d" % i, Vector3(_tail_z.at(i) * 0.5, 0.0, _tail_x.at(i) * 0.55))
