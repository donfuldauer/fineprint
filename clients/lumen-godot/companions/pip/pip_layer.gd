# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends "res://companions/shared/pets2/live_layer.gd"
## Leaves, stem and petals of Pip, and the pebble hands that hang free.

const PETALS := 7
const SIDES: Array[String] = ["L", "R"]

var _leaves: Array[Whip] = [Whip.new(3, 120, 8), Whip.new(3, 120, 8)]
var _stem_x := Whip.new(2, 110, 6)
var _stem_z := Whip.new(2, 110, 6)
var _bloom := Whip.new(1, 90, 8, -0.12)

func _move(skeleton: Skeleton3D, delta: float) -> void:
	var root := skeleton.get_bone_pose_position(_bone(&"root"))
	skeleton.set_bone_pose_position(_bone(&"root"), Vector3((root.x + shift.x) * 0.3, root.y * 0.25, root.z + shift.y) if still else root + Vector3(shift.x, 0.0, shift.y))
	if still: skeleton.set_bone_pose_rotation(_bone(&"root"), Quaternion.IDENTITY)
	_grow(&"root", Vector3(0.35, -0.6, 0.35) * squash)
	_shift(&"body", Vector3(0.0, -squash * 0.05, 0.0))
	_rotate(&"body", Vector3(lean * 0.7, 0.0, -sway * 0.8))
	_shift(&"head", Vector3(0.0, -squash * 0.07, 0.0))
	_rotate(&"head", Vector3(_bow() * 0.85 - lean * 0.3, turn * 0.9, -tilt + sway * 0.3), EULER_ORDER_YXZ)
	for i in 2:
		var side := SIDES[i]
		var s := 1.0 - 2.0 * i
		var  whip := _leaves[i]
		whip.step(ears * 0.42 + s * _swaying * 0.05 + s * _turning * 0.03 + sin(clock * 1.3 + i * 2.0) * 0.05, delta)
		for k in 3:
			var e := whip.at(k) * (0.75 if k else 0.8)
			_rotate("leaf%s%d" % [side, k], Vector3(0.0, s * (0.1 if k else 0.0) * -e, s * e))
		_shift("hand" + side, Vector3(sway * 0.12, -squash * 0.05, lean * 0.25))
		_rotate("hand" + side, Vector3(0.0, 0.0, s * sin(clock * 1.7) * 0.03))
		_shift("foot" + side, Vector3(0.0, (maxf(0.0, s * (acting.sway + sway)) - maxf(0.0, s * acting.sway)) * 0.12, 0.0))
	_stem_x.step(_turning * 0.05 - sway * 0.5 + sin(clock * 1.1) * 0.06, delta)
	_stem_z.step(-lean * 0.4, delta)
	_rotate(&"stem0", Vector3(_stem_z.at(0) * 0.5, 0.0, _stem_x.at(0) * 0.7))
	_rotate(&"stem1", Vector3(_stem_z.at(1) * 0.8, 0.0, _stem_x.at(1) * 0.8))
	var open := _bloom.step(sin(clock * 1.7) * 0.04, delta)
	_rotate(&"bloom", Vector3(0.0, sin(clock * 0.7) * 0.15, 0.0))
	_grow(&"bloom", Vector3.ONE * open * 0.24)
	for i in PETALS:
		var a := TAU * i / PETALS + PI / 2.0
		var  bone := _bone("petal%d" % i)
		var close := Quaternion(Vector3(-sin(a), 0.0, cos(a)), sin(clock * 2.1 + i * 1.7) * 0.03 - open * 1.12)
		skeleton.set_bone_pose_rotation(bone, skeleton.get_bone_pose_rotation(bone) * close)
