# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends RefCounted
## Springs down a chain: each one follows the one before it, later and softer.

var _x := PackedFloat32Array()
var _v := PackedFloat32Array()
var _stiffness := PackedFloat32Array()
var _damping := PackedFloat32Array()

func _init(count: int, stiffness := 130.0, damping := 9.0, start := 0.0) -> void:
	for i in count:
		_x.append(start)
		_v.append(0.0)
		_stiffness.append(stiffness * pow(0.8, i))
		_damping.append(damping * pow(0.92, i))

## Returns where the first link is.
func step(target: float, delta: float) -> float:
	var n := 3 if delta > 0.018 else 1
	var h := delta / n
	for i in _x.size():
		for k in n:
			_v[i] += ((target - _x[i]) * _stiffness[i] - _v[i] * _damping[i]) * h
			_x[i] += _v[i] * h
		target = _x[i]
	return _x[0]

func at(link: int) -> float: return _x[link]
func push(speed: float) -> void: _v[0] += speed
