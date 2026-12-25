# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxRocks
extends MultiMeshInstance3D
## Faceted stones that fly, bounce and sink. One draw call.

const GRAVITY := 15.0
var rand: RandomNumberGenerator
var _stones: Array[Stone] = []

class Stone:
	var at: Vector3
	var velocity := Vector3.ZERO
	var turn: Basis
	var axis := Vector3.UP
	var spin := 0.0
	var size: Vector3
	var age := 0.0
	var life := 1.0
	var tint: Color
	var glow := 0.0
	## Raised slab: comes up over `rise` seconds after `delay`, stays, sinks.
	var slab := false
	var rise := 0.0
	var depth := 0.0
	var delay := 0.0

func _range(r: Vector2) -> float: return rand.randf_range(r.x, r.y)
func _add(stone: Stone, tint: Color, shade: Vector2) -> void:
	var f := _range(shade)
	stone.tint = Color(tint.r * f, tint.g * f, tint.b * f)
	if _stones.size() >= multimesh.instance_count: _stones.pop_front()
	_stones.append(stone)
## Stones fly out of a ring around `at`.
func throw(at: Vector3, n: int, size: Vector2, speed: Vector2, up: Vector2, tint: Color, glow := 0.0, life := 1.5, radius := 0.4) -> void:
	for i in n:
		var a := (i + rand.randf()) / n * TAU
		var away := Vector3(cos(a), 0.0, sin(a))
		var s := _range(size)
		var stone := Stone.new()
		stone.at = Vector3(at.x, 0.05, at.z) + away * radius * rand.randf_range(0.5, 1.0)
		stone.velocity = away * _range(speed) + Vector3.UP * _range(up)
		stone.spin = rand.randf_range(3.0, 10.0)
		stone.axis = Vector3(rand.randfn(), rand.randfn(), rand.randfn() + 0.001).normalized()
		stone.turn = Basis.from_euler(Vector3(rand.randf(), rand.randf(), rand.randf()) * 6.0)
		stone.size = Vector3(s * rand.randf_range(0.8, 1.2), s * rand.randf_range(0.7, 1.0), s * rand.randf_range(0.8, 1.2))
		stone.life = life * rand.randf_range(0.8, 1.2)
		stone.glow = glow
		_add(stone, tint, Vector2(0.75, 1.2))
## Broken table plates that heave up around a point, leaning outward.
func slabs(at: Vector3, n: int, radius: float, size: float, tint: Color, glow: float, life: float) -> void:
	for i in n:
		var a := (i + rand.randf_range(0.1, 0.9)) / n * TAU
		var s := size * rand.randf_range(0.65, 1.25)
		var stone := Stone.new()
		stone.at = Vector3(at.x, s * 0.3, at.z) + Vector3(cos(a), 0.0, sin(a)) * radius * rand.randf_range(0.85, 1.25)
		stone.turn = Basis(Vector3(sin(a), 0.0, -cos(a)), -rand.randf_range(0.35, 0.85)) * Basis(Vector3.UP, rand.randf_range(0.0, 6.0))
		stone.size = Vector3(s, s * 1.05, s * 0.6)
		stone.life = life * rand.randf_range(0.9, 1.1)
		stone.glow = glow
		stone.slab = true
		stone.rise = rand.randf_range(0.14, 0.26)
		stone.depth = s * 1.7
		stone.delay = rand.randf_range(0.0, 0.16)
		_add(stone, tint, Vector2(0.8, 1.15))
func update(dt: float) -> void:
	if _stones.is_empty(): return
	for stone in _stones: stone.age += dt
	_stones = _stones.filter(func(stone: Stone) -> bool: return stone.age < stone.life)
	for i in _stones.size():
		var stone := _stones[i]
		var k := stone.age / stone.life
		var tail := VfxMath.in_cubic(VfxMath.part(k, 0.72, 1.0))
		var p := stone.at
		var s := stone.size
		if stone.slab:
			p.y -= stone.depth * (1.0 - VfxMath.out_back(VfxMath.part(stone.age - stone.delay, 0.0, stone.rise), 1.2) + tail)
		else:
			_fly(stone, dt)
			p = stone.at
			s *= maxf(1.0 - tail, 0.001)
		multimesh.set_instance_transform(i, Transform3D(stone.turn * Basis.from_scale(s), p))
		multimesh.set_instance_color(i, Color(stone.tint, stone.glow * (1.0 - k)))
	multimesh.visible_instance_count = _stones.size()
	visible = not _stones.is_empty()
func _fly(stone: Stone, dt: float) -> void:
	stone.velocity.y -= GRAVITY * dt
	stone.at += stone.velocity * dt
	var ground := stone.size.y * 0.45
	if stone.at.y < ground and stone.velocity.y < 0.0:
		stone.at.y = ground
		stone.velocity *= Vector3(0.55, -0.32 if stone.velocity.y < -1.2 else 0.0, 0.55)
		stone.spin *= 0.4
	stone.turn = Basis(stone.axis, stone.spin * dt) * stone.turn
