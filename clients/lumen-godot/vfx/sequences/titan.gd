# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxTitan
extends VfxEntrance
## The table splits, roots reach for the card, and a carved sun climbs out of the ground behind it.

const RISE := preload("res://vfx/puffs/titan/rise.tscn")
const SLABS := preload("res://vfx/puffs/titan/slabs.tscn")
const IMPACT := preload("res://vfx/puffs/titan/hit.tscn")
const HIT := 1.62

var _amber := VfxMath.hdr(0xffb648, 2.2)
var _stone := VfxMath.hdr(0x9a8462)
var _gold: VfxHue

func _init(on: VfxKit, card: VfxRest) -> void:
	super(on, card, 2.3, 3.4)
	_gold = kit.hue("W")
	cue(0.0, func() -> void: kit.puff(RISE, low))
	_lift()
	land(1.5, HIT, 2.12, 2.82, 0.7)
	_split()
	for i in 7: _beam(i)
	for wave: Vector3 in [Vector3(0.42, 6, 0.26), Vector3(0.72, 7, 0.36), Vector3(1.02, 6, 0.3)]: cue(wave.x, _heave.bind(wave.x, int(wave.y), wave.z))
	_roots()
	_sun()
	cue(0.6, func() -> void: kit.light(over(1.4), _amber, 15.0, 1.4, 1.05))
	cue(HIT, _strike)
## The card is lifted and shown to the player.
func _lift() -> void:
	span(0.0, 0.55, func(k: float, _dt: float) -> void:
		var e := VfxMath.in_out(k)
		rest.position = rest.from.lerp(over(at.y + 2.1), e)
		rest.grow(1.0 + 0.35 * e)
		rest.tip(0.55 * e, 0.0))
	span(0.55, 1.38, func(k: float, _dt: float) -> void:
		rest.position = over(at.y + 2.1 + 0.22 * sin(k * PI * 0.5)) + Vector3.RIGHT * sin(time * 41.0) * 0.014
		rest.heat(0.22 * VfxMath.smooth(k), _gold.core))
	span(1.38, 1.5, func(k: float, _dt: float) -> void:
		rest.position = VfxMath.at_height(rest.position, at.y + 2.32 + 0.5 * VfxMath.out_cubic(k))
		rest.tip(0.55 + 0.15 * k, 0.0))
## Heat grows in the fissures until the slam and dies slowly.
func _split() -> void:
	var crack := kit.own(self, &"crack")
	crack.colors(VfxMath.hdr(0xffc860, 2.2), VfxMath.hdr(0xff6a14, 1.3))
	crack.position = over(0.026)
	crack.rotation.y = 0.6
	crack.grow(4.3)
	span(0.08, 3.4, func(k: float, _dt: float) -> void:
		var fresh := time < HIT
		crack.progress = 0.72 * VfxMath.out_cubic(VfxMath.part(time, 0.08, 1.2)) if fresh else 0.72 + 0.28 * VfxMath.out_expo(VfxMath.part(time, HIT, HIT + 0.35))
		crack.params = Vector4(0.3 + 0.6 * VfxMath.part(time, 0.1, 1.4) if fresh else 1.0 - 0.97 * VfxMath.part(time, HIT, 2.7), 0.0, 0.0, 0.0)
		crack.fade = 1.0 - VfxMath.part(k, 0.82, 1.0))
## Light escapes upward through the fissures.
func _beam(i: int) -> void:
	var beam := kit.own(self, &"pillar")
	var a := i / 7.0 * TAU + 0.4
	var r := kit.rand.randf_range(1.2, 2.5)
	var t0 := 0.35 + i * 0.09
	beam.colors(_gold.core, _amber, 0.3)
	beam.params = Vector4(0.55, 1.35, 0.7, 0.0)
	beam.position = over(0.02) + Vector3(cos(a), 0.0, sin(a) * 0.8) * r
	span(t0, 2.35, func(_k: float, _dt: float) -> void:
		beam.fade = VfxMath.part(time, t0, t0 + 0.35) * (1.0 - VfxMath.part(time, 1.7, 2.35)) * 0.8
		beam.scale = Vector3(0.5, 2.8 + 2.0 * VfxMath.part(time, t0, 1.6), 1.0))
func _heave(t: float, n: int, size: float) -> void:
	kit.rocks.slabs(at, n, 1.5 + t * 0.9, size, _stone, 1.4, 2.9 - t)
	kit.rocks.throw(at, 5, Vector2(0.05, 0.13), Vector2(0.8, 2.4), Vector2(3.0, 5.6), _stone, 1.0, 1.3, 1.5 + t * 0.8)
	kit.puff(SLABS, low, {"radius": 1.5 + t * 0.9})
	kit.shake(0.22)
## Roots heave over the edge of the pit and reach for the card.
func _roots() -> void:
	var rand := kit.rand
	var roots: Array[Dictionary] = []
	for i in 11: roots.append({
		"angle": i / 11.0 * TAU + rand.randf_range(-0.2, 0.2), "curl": VfxMath.pick(rand) * rand.randf_range(0.5, 1.2), "height": rand.randf_range(0.7, 1.25),
		"start": rand.randf_range(0.45, 0.8), "reach": rand.randf_range(1.5, 2.0),
		"brush": VfxBrush.new(VfxBrush.Style.VINE, VfxMath.hdr(0x7a5232), rand.randf_range(0.125, 0.2375), 0.018, VfxMath.hdr(0xffc04a, 1.7)).seeded(rand.randf()),
	})
	span(0.4, 2.75, func(_k: float, _dt: float) -> void:
		var clench := VfxMath.part(time, HIT - 0.1, HIT + 0.05) * 0.25
		for root in roots:
			var start: float = root["start"]
			var angle: float = root["angle"]
			var height: float = root["height"]
			var grow := VfxMath.out_cubic(VfxMath.part(time, start, start + 0.85)) * (1.0 - VfxMath.in_cubic(VfxMath.part(time, 2.0, 2.7)))
			if grow <= 0.01: continue
			var points := PackedVector3Array()
			for i in 23:
				var q := i / 22.0 * grow
				var a: float = angle + root["curl"] * q * q * 1.1 + sin(q * 7.0 + time * 2.5 + angle) * 0.07 * q
				var d: float = root["reach"] + 0.35 * sin(q * PI) - q * (0.95 + clench)
				points.append(Vector3(at.x + cos(a) * d, -0.05 + sin(q * PI * 0.86) * height * (1.0 - clench), at.z + sin(a) * d))
			kit.ribbons.line(points, root["brush"]))
func _sun() -> void:
	var sun := kit.own(self, &"sun")
	var rays := kit.own(self, &"rays")
	sun.colors(VfxMath.hdr(0xffd070, 1.8), VfxMath.hdr(0xff8a20, 1.1))
	rays.colors(VfxMath.hdr(0xffd890, 0.9), VfxMath.hdr(0xff8c1c, 0.6))
	span(0.5, 2.9, func(_k: float, _dt: float) -> void:
		var up := VfxMath.out_back(VfxMath.part(time, 0.5, 1.4), 1.1)
		var go := VfxMath.part(time, 2.05, 2.85)
		var place := Vector3(at.x, lerpf(-2.5, 1.95, up) + 0.5 * VfxMath.in_cubic(go), at.z - 1.55)
		var tilt := Basis(Vector3.RIGHT, -0.72)
		sun.transform = Transform3D(tilt * Basis(Vector3.BACK, -0.9 + 0.55 * up + time * 0.12), place)
		sun.grow(2.15 * (1.0 + 0.12 * go))
		rays.transform = Transform3D(tilt, place + Vector3(0.0, 0.0, -0.08))
		rays.grow(5.6 * (0.55 + 0.45 * up))
		sun.progress = 0.35 + 0.65 * VfxMath.part(time, 0.9, 1.5) + 0.5 * VfxMath.bump(VfxMath.part(time, HIT - 0.05, HIT + 0.6), 0.15)
		sun.fade = 1.0 - VfxMath.smooth(go)
		rays.fade = VfxMath.part(time, 0.7, 1.4) * (1.0 - go) * (0.8 + 0.5 * VfxMath.bump(VfxMath.part(time, HIT, HIT + 0.5), 0.1)))
func _strike() -> void:
	kit.sfx("signature.hit", kit.pan(at))
	VfxPassage.slam(kit, at, 1.7)
	kit.shock(over(0.05), 7.0, VfxMath.hdr(0xffd88a, 1.4), 0.95, 0.3, VfxMath.hdr(0xc9a040, 1.2))
	kit.flare(over(0.5), _gold.core, _gold.main, 2.8, 0.36)
	kit.light(over(1.8), _gold.main, 26.0, 0.7)
	kit.puff(IMPACT, low)
	kit.shake(0.85)
	kit.flash(0.3, VfxMath.hdr(0xffe0a0))
