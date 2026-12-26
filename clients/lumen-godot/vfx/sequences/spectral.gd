# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxSpectral
extends VfxEntrance
## Bats cross the table under a blood moon, a winged apparition banks over it and folds into the card.

const SCATTER := preload("res://vfx/puffs/spectral/scatter.tscn")
const FLIGHT := preload("res://vfx/puffs/spectral/flight.tscn")
const MIST := preload("res://vfx/puffs/spectral/mist.tscn")
const WAKE := preload("res://vfx/puffs/spectral/wake.tscn")
const SWARM := preload("res://vfx/puffs/spectral/swarm.tscn")
const CONDENSE := preload("res://vfx/puffs/spectral/condense.tscn")
const IMPACT := preload("res://vfx/puffs/spectral/hit.tscn")
const MEET := 1.36
const HIT := 2.0

var _side: float
## 1 when the card is on my half.
var _far: float
var _top: Vector3
var _red := VfxMath.hdr(0xff2a4e, 2.2)
var _violet := VfxMath.hdr(0x7a2ce0, 1.5)
var _rose := VfxMath.hdr(0xffa6c4, 2.2)
var _ghost: VfxPiece
var _shadow: VfxPiece
var _wake: VfxPuff
var _path: PackedVector3Array
var _heading := Vector3.ZERO
var _old := Vector3.ZERO

func _init(on: VfxKit, card: VfxRest, mine: bool) -> void:
	super(on, card, 2.3, 3.2)
	_side = 1.0 if at.x > 0.5 else -1.0
	_far = 1.0 if mine else -1.0
	_top = over(at.y + 1.25)
	cue(0.0, _gather)
	span(0.0, 0.26, func(k: float, _dt: float) -> void:
		rest.position = rest.from.lerp(_top, VfxMath.out_cubic(k))
		rest.dissolve(k, _red)
		rest.heat(0.0))
	span(0.02, 2.5, func(_k: float, _dt: float) -> void:
		var amount := 0.62 * VfxMath.part(time, 0.02, 0.4) * (1.0 - VfxMath.part(time, 1.95, 2.5))
		kit.dim(amount, VfxMath.hdr(0x1a0416), at, lerpf(1.6, 0.75, VfxMath.part(time, 0.2, 1.4))))
	_moon()
	_apparition()
	cue(MEET - 0.02, func() -> void:
		kit.light(_top, _red, 24.0, 1.1, 0.35)
		kit.puff(SWARM, _top, {"to": _top}))
	_condense()
	land(HIT - 0.12, HIT, 2.28, 1.55, 0.5, 0.32)
	cue(HIT, _strike)
## Two flights cross the whole table and wheel in above the card.
func _gather() -> void:
	kit.puff(SCATTER, rest.from)
	for s: float in [-1.0, 1.0]:
		kit.puff(FLIGHT, Vector3(s * _side * 10.5, 2.0, -4.2 * _far * s), {"direction": Vector3(-s * _side, 0.04, 0.38 * _far * s), "to": _top, "swirl": 2.6 * s})
	kit.puff(MIST, Vector3(0.0, 0.15, 0.0))
func _moon() -> void:
	var moon := kit.own(self, &"moon")
	var wash := kit.own(self, &"glow")
	moon.colors(VfxMath.hdr(0xff5a4a, 1.5), VfxMath.hdr(0xb0102e, 1.15))
	moon.grow(4.4)
	span(0.0, 2.8, func(_k: float, _dt: float) -> void:
		var rise := 0.7 * VfxMath.out_cubic(VfxMath.part(time, 0.0, 1.3))
		moon.position = Vector3(-_side * 3.2, 0.3 + rise, -5.7 + rise)
		moon.fade = VfxMath.part(time, 0.05, 0.5) * (1.0 - VfxMath.part(time, 2.05, 2.7)))
	wash.colors(_red, _violet, 0.55)
	wash.position = over(0.03)
	span(0.5, 3.0, func(_k: float, _dt: float) -> void:
		wash.fade = VfxMath.part(time, 0.5, 1.4) * (1.0 - VfxMath.part(time, 2.0, 3.0))
		wash.grow(lerpf(1.5, 3.8, VfxMath.out_cubic(VfxMath.part(time, 1.2, HIT)))))
## Enters over the far corner, banks across the table, folds into the card.
func _apparition() -> void:
	_ghost = kit.own(self, &"wraith")
	_shadow = kit.own(self, &"wraith_shadow")
	_ghost.colors(VfxMath.hdr(0xff8ab8, 1.5), VfxMath.hdr(0x8a1f8c, 0.9))
	_shadow.colors(Color.BLACK)
	_path = _smooth_path([
		Vector3(-_side * 13.0, 4.6, -6.2 * _far), Vector3(-_side * 6.6, 2.8, -2.4 * _far), Vector3(_side * 0.6, 2.2, 0.9 * _far),
		Vector3(at.x * 0.5 + _side * 4.6, 2.5, at.z * 0.5 + 0.8 * _far), Vector3(at.x + _side * 2.6, 2.4, at.z - 2.1 * _far), over(at.y + 1.5),
	])
	cue(0.08, func() -> void: _wake = kit.stream(self, WAKE, _path[0]))
	span(0.08, MEET + 0.18, _soar)
	cue(MEET + 0.18, func() -> void: _wake.halt())
func _soar(k: float, dt: float) -> void:
	var e := lerpf(k, VfxMath.smooth(k), 0.5)
	var p := _along(e)
	if e < 0.96: _heading = p.direction_to(_along(minf(1.0, e + 0.03)))
	var eye := kit.camera.global_position if kit.camera else Vector3.UP * 10.0
	var z := p.direction_to(eye).lerp(Vector3.UP, 0.45)
	var y := _heading
	var x := y.cross(z).normalized()
	# Bank into the turn.
	var bank := _heading.x * _old.z - _heading.z * _old.x
	_old = _old.lerp(_heading, minf(dt * 7.0, 1.0))
	z = x.cross(y).rotated(y, minf(absf(bank), 1.0) * signf(bank) * 0.55)
	var near := VfxMath.part(time, MEET - 0.28, MEET + 0.18)
	var size := 2.05 * (1.0 - 0.82 * VfxMath.in_cubic(near))
	var turn := Basis(y.cross(z), y, z)
	for piece: VfxPiece in [_ghost, _shadow]:
		piece.progress = time * 11.0 + 1.0
		piece.params = Vector4(lerpf(-0.25, 0.75, near), 0.0, 0.0, 0.0)
	_ghost.transform = Transform3D(turn * Basis.from_scale(Vector3.ONE * size), p)
	# Pressed flat onto the table.
	_shadow.transform = Transform3D(Basis.from_euler(Vector3(-PI / 2.0, turn.get_euler().y, turn.get_euler().z)) * Basis.from_scale(Vector3(size, size, 0.01)), Vector3(p.x + 0.7, 0.07, p.z + 0.5))
	_ghost.fade = VfxMath.part(time, 0.08, 0.25) * (1.0 - VfxMath.part(time, MEET + 0.05, MEET + 0.18))
	_shadow.fade = 0.9 * VfxMath.part(time, 0.08, 0.25) * (1.0 - near)
	_wake.global_position = p
## The card condenses out of the swarm.
func _condense() -> void:
	var smoke: Array[VfxPuff] = []
	cue(MEET, func() -> void: smoke.append(kit.stream(self, CONDENSE, _top)))
	span(MEET, HIT - 0.12, func(k: float, _dt: float) -> void:
		var e := VfxMath.out_cubic(k)
		rest.position = over(_top.y + 0.3 * sin(k * PI * 0.5))
		rest.grow(lerpf(0.75, 1.32, e))
		rest.tip(0.5 * e, 0.25 * (1.0 - k) * sin(time * 9.0))
		rest.dissolve(1.0 - e, _red)
		rest.heat(0.55 * (1.0 - k), _rose)
		smoke[0].global_position = rest.position
		if k == 1.0: smoke[0].halt())
func _strike() -> void:
	kit.sfx("signature.hit", kit.pan(at))
	kit.shock(over(0.05), 6.0, VfxMath.hdr(0xff4a70, 1.3), 0.85, 0.24, _violet)
	kit.flare(over(0.45), _rose, _red, 2.9, 0.42)
	kit.light(over(1.5), _red, 38.0, 0.8)
	kit.puff(IMPACT, over(0.4))
	kit.shake(0.55)
	kit.flash(0.21, VfxMath.hdr(0xff6a8a))
## Centripetal Catmull-Rom spline through the points, resampled to even steps.
static func _smooth_path(knots: PackedVector3Array) -> PackedVector3Array:
	var dense := Curve3D.new()
	var last := knots.size() - 1
	dense.bake_interval = 0.05
	for i in last:
		var p0 := knots[i - 1] if i else knots[0] * 2.0 - knots[1]
		var p3 := knots[i + 2] if i + 2 <= last else knots[last] * 2.0 - knots[last - 1]
		var p1 := knots[i]
		var p2 := knots[i + 1]
		var a := sqrt(p0.distance_to(p1))
		var b := sqrt(p1.distance_to(p2))
		var c := sqrt(p2.distance_to(p3))
		var t1 := ((p1 - p0) / a - (p2 - p0) / (a + b) + (p2 - p1) / b) * b
		var t2 := ((p2 - p1) / b - (p3 - p1) / (b + c) + (p3 - p2) / c) * b
		for step in 20 + int(i == last - 1): dense.add_point(p1.bezier_interpolate(p1 + t1 / 3.0, p2 - t2 / 3.0, p2, step / 20.0))
	var even := PackedVector3Array()
	for i in 201: even.append(dense.sample_baked(dense.get_baked_length() * i / 200.0))
	return even
func _along(e: float) -> Vector3:
	var i := clampf(e, 0.0, 1.0) * (_path.size() - 1)
	return _path[int(i)].lerp(_path[mini(int(i) + 1, _path.size() - 1)], fmod(i, 1.0))
