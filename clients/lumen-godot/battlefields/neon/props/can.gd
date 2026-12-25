# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonCan
extends RefCounted
## A can that falls out of the robot: gravity, bounce, rolling and settling on the deck or in the bay.

const RADIUS := 0.073
const BOUNCE := 0.5
const GRAVITY := 13.0

var node: Node3D
## Seconds left, then it shrinks away.
var life := 0.0
var _v := Vector3.ZERO
var _spin := Vector3.ZERO
var _awake := false

func _init(can: Node3D) -> void: node = can

func launch(at: Vector3, velocity: Vector3, spin: Vector3) -> void:
	node.position = at
	node.basis = Basis.IDENTITY
	node.visible = true
	_v = velocity
	_spin = spin
	life = 9.0
	_awake = true

## Returns the speed of an impact, else 0.
func step(delta: float) -> float:
	if life <= 0.0: return 0.0
	life -= delta
	var hit := _fall(delta) if _awake else 0.0
	node.scale = Vector3.ONE * clampf(life * 3.0, 0.001, 1.0)
	if node.position.y < -40.0: life = 0.0
	node.visible = life > 0.0
	return hit

func _fall(delta: float) -> float:
	_v.y -= GRAVITY * delta
	var at := node.position + _v * delta
	var level := NeonDeck.ground(at.x, at.z) + RADIUS
	var hit := 0.0
	# Only land from above. One that slid off keeps falling.
	if at.y < level and at.y > level - 0.5:
		at.y = level
		if _v.y < -0.7:
			hit = -_v.y
			_v.y = hit * BOUNCE
			_spin += Vector3(_v.z, 0.0, -_v.x) * 2.4
		else: _v.y = 0.0
		var drag := exp(-delta * 2.6)
		_v = Vector3(_v.x * drag, _v.y, _v.z * drag)
		_spin *= exp(-delta * 5.0)
		_awake = _v.length_squared() >= 0.004 or _spin.length_squared() >= 0.05
	# Loose things stay in the machine bay, off the play area.
	var bay := NeonDeck.LEDGE_HEIGHT
	if at.y < 0.0 and at.y > bay - 0.2 and absf(at.x) < 9.3: at.x = _wall(at.x, 9.3)
	if at.y < bay + 0.4 and at.y > bay - 0.1 and absf(at.x) > 10.3 and absf(at.x) < 10.6: at.x = _wall(at.x, 10.3)
	node.position = at
	var speed := _spin.length()
	if speed > 1e-3: node.quaternion = (Quaternion(_spin / speed, speed * delta) * node.quaternion).normalized()
	return hit

func _wall(x: float, limit: float) -> float:
	_v.x *= -0.5
	return signf(x) * limit
