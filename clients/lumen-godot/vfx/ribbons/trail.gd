# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxTrail
extends RefCounted
## The recent path of a moving point.

const LONGEST := 40
var points := PackedVector3Array()
var _ages := PackedFloat32Array()
var _seconds: float

func _init(seconds: float) -> void:
	_seconds = seconds
func push(p: Vector3, dt: float) -> void:
	for i in _ages.size(): _ages[i] += dt
	while _ages.size() and (_ages[0] > _seconds or points.size() >= LONGEST):
		_ages.remove_at(0)
		points.remove_at(0)
	points.append(p)
	_ages.append(0.0)
