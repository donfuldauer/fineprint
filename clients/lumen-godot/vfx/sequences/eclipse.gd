# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxEclipse
extends VfxEntrance
## An unlit star opens over the table and drinks the light. It collapses, and the card is left in the nova.

const DRAW := preload("res://vfx/puffs/eclipse/draw.tscn")
const GLINTS := preload("res://vfx/puffs/eclipse/glints.tscn")
const COLLAPSE := preload("res://vfx/puffs/eclipse/collapse.tscn")
const SPARK := preload("res://vfx/puffs/eclipse/spark.tscn")
const NOVA_PUFF := preload("res://vfx/puffs/eclipse/nova.tscn")
const LANDING := preload("res://vfx/puffs/eclipse/land.tscn")
const FALL := 1.28
const NOVA := 1.62
const HIT := 2.12

var _eye: Vector3
var _pale := VfxMath.hdr(0xffcf98, 2.2)
var _violet := VfxMath.hdr(0x7f5cff, 1.6)
var _ice := VfxMath.hdr(0xa8d4ff, 2.2)
var _deep := VfxMath.hdr(0x2c1a8c)

func _init(on: VfxKit, card: VfxRest) -> void:
	super(on, card, 2.4, 3.2)
	_eye = over(at.y + 2.0)
	cue(0.0, _draw_in)
	span(0.0, 2.5, func(_k: float, _dt: float) -> void:
		var amount := 0.82 * VfxMath.smooth(VfxMath.part(time, 0.0, 0.7)) if time < NOVA else 0.86 * (1.0 - VfxMath.part(time, NOVA, NOVA + 0.5))
		kit.dim(amount, VfxMath.hdr(0x02020a), _eye, lerpf(1.4, 0.55, minf(time, 1.0)) if time < FALL else 0.25))
	# The card spirals into the dark.
	span(0.0, 0.82, func(k: float, _dt: float) -> void:
		var e := VfxMath.in_cubic(k)
		var a := e * 5.0 + time
		var d := 0.9 * sin(k * PI) * (1.0 - e)
		rest.position = rest.from.lerp(_eye, VfxMath.in_out(k)) + Vector3(cos(a) * d, 0.0, sin(a) * d)
		rest.grow(maxf(0.002, 1.1 - 1.1 * e))
		rest.tip(0.5 * k, e * 2.4)
		rest.heat(0.35 * e, _violet)
		rest.dissolve(VfxMath.part(k, 0.75, 1.0), _violet))
	_star()
	cue(0.5, func() -> void: kit.light(_eye, _violet, 18.0, 1.05, 0.8))
	# Collapse: the last light runs inward.
	cue(FALL, func() -> void: kit.puff(COLLAPSE, _eye, {"to": _eye}))
	cue(lerpf(FALL, NOVA, 0.75), func() -> void: kit.puff(SPARK, _eye))
	_rings()
	cue(NOVA, _burst)
	span(NOVA, HIT - 0.14, func(k: float, _dt: float) -> void:
		rest.position = over(_eye.y - 0.35 * VfxMath.smooth(k))
		rest.grow(maxf(0.02, 1.4 * VfxMath.out_back(VfxMath.part(k, 0.0, 0.7), 1.5)))
		rest.tip(0.55, 1.4 * (1.0 - VfxMath.out_cubic(k)))
		rest.heat(1.0 - VfxMath.out_cubic(k), _pale))
	land(HIT - 0.14, HIT, 2.38, 1.65, 0.55, 0.4)
	cue(HIT, _touch_down)
## Everything loose on the table is drawn in, the far things last.
func _draw_in() -> void:
	for ring: Vector3 in [Vector3(3.0, 0.15, 70), Vector3(6.0, 0.3, 110), Vector3(9.5, 0.4, 120)]:
		kit.puff(DRAW, over(0.3), {"count": ring.z / 100.0, "radius": ring.x, "to": _eye, "delay": Vector2(ring.y * 0.45, ring.y + 0.23)})
	kit.puff(GLINTS, over(1.5), {"to": _eye})
func _star() -> void:
	var hole := kit.own(self, &"hole")
	var lens := kit.own(self, &"rays_front")
	hole.colors(_pale, _violet)
	hole.position = _eye
	lens.colors(_violet, _deep, 0.7)
	span(0.18, NOVA, func(_k: float, _dt: float) -> void:
		var grow := VfxMath.out_back(VfxMath.part(time, 0.18, 0.85), 0.9)
		var fall := VfxMath.in_quart(VfxMath.part(time, FALL, NOVA - 0.12))
		var shown := 1.0 if time < NOVA - 0.1 else 0.0
		hole.grow(4.7 * grow * (1.0 - fall))
		hole.progress = 0.5 + 0.75 * VfxMath.part(time, 0.4, 1.2) + 1.2 * fall
		hole.params = Vector4(0.42 + 0.25 * sin(time * 1.3), 1.55, 0.95, 0.3)
		hole.fade = VfxMath.part(time, 0.18, 0.35) * shown
		if kit.camera: lens.basis = kit.camera.global_basis.orthonormalized()
		lens.position = _eye + Vector3.DOWN * 0.05
		lens.grow(6.4 * grow * (1.0 - fall * 0.9))
		lens.fade = 0.7 * VfxMath.part(time, 0.3, 0.9) * shown)
## Nova: a flat ring and an upright one, with the card in the middle.
func _rings() -> void:
	var halo := kit.own(self, &"shock_front")
	var disc := kit.own(self, &"shock_front")
	halo.colors(_pale, _violet, 0.5)
	halo.params = Vector4(0.08, 0.0, 0.0, 0.0)
	disc.colors(_ice, _violet, 0.5)
	disc.params = Vector4(0.1, 0.0, 0.0, 0.0)
	disc.basis = Basis.from_euler(Vector3(0.93, 0.0, 0.3), EULER_ORDER_XYZ)
	span(NOVA, NOVA + 0.95, func(k: float, _dt: float) -> void:
		for ring: VfxPiece in [halo, disc]:
			ring.progress = k
			ring.fade = 1.0
			ring.position = _eye
			ring.grow(0.2 + (10.0 if ring == halo else 5.4) * VfxMath.out_expo(k)))
func _burst() -> void:
	kit.sfx("signature.hit", kit.pan(at))
	kit.flare(_eye, _pale, _violet, 3.8, 0.4)
	kit.light(_eye, VfxMath.hdr(0xb8a4ff), 26.0, 0.8)
	kit.shock(over(0.05), 8.0, VfxMath.hdr(0x9a86ff, 1.2), 0.9, 0.16, _deep)
	kit.puff(NOVA_PUFF, _eye)
	kit.shake(0.75)
	kit.flash(0.36, VfxMath.hdr(0xcabcff))
	rest.dissolve(0.0)
func _touch_down() -> void:
	kit.sfx("enter.big", kit.pan(at))
	kit.shock(over(0.05), 3.4, _violet, 0.6, 0.24, _deep)
	kit.pool(at, _violet, _deep, 2.6, 0.9)
	kit.light(over(1.3), _violet, 20.0, 0.6)
	kit.puff(LANDING, low)
	kit.shake(0.4)
