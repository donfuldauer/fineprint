# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Tumbler
extends RefCounted
## A tumbling piece: gravity, spin, bounce and friction against a height field. Lighter than a rigid
## body, and it plays the same way every time.

var node: Node3D
var v := Vector3.ZERO
var spin := Vector3.ZERO
var radius: float
var restitution: float
var asleep := true

func _init(piece: Node3D, size: float, bounce := 0.42) -> void:
	node = piece
	radius = size
	restitution = bounce

func launch(velocity: Vector3, turning: Vector3) -> void:
	v = velocity
	spin = turning
	asleep = false

## `ground` gives the height at (x, z) in the space of the piece. Returns the speed of an impact, else 0.
func step(delta: float, ground: Callable) -> float:
	if asleep: return 0.0
	v.y -= 11.0 * delta
	var at := node.position + v * delta
	var speed := spin.length()
	if speed > 1e-4: node.quaternion = (Quaternion(spin / speed, speed * delta) * node.quaternion).normalized()
	var level: float = ground.call(at.x, at.z) + radius
	if at.y >= level:
		node.position = at
		return 0.0
	node.position = Vector3(at.x, level, at.z)
	var hit := maxf(0.0, -v.y)
	var hard := hit > 0.35
	var slow := 0.72 if hard else exp(-7.0 * delta)
	v = Vector3(v.x * slow, hit * restitution if hard else 0.0, v.z * slow)
	# Rolling couples spin to travel, so pieces settle instead of sliding.
	spin.x += (v.z / radius - spin.x) * 0.35
	spin.z += (-v.x / radius - spin.z) * 0.35
	spin *= 0.8 if hard else exp(-6.0 * delta)
	if hit < 0.35 and v.length_squared() < 0.004: asleep = true
	return hit
