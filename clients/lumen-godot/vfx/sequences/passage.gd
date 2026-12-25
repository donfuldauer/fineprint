# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxPassage
extends RefCounted
## Ordinary comings and goings: arrival, death, exile.

const FLOURISH: Dictionary[String, PackedScene] = {
	"W": preload("res://vfx/puffs/arrival/flourish_w.tscn"), "U": preload("res://vfx/puffs/arrival/flourish_u.tscn"),
	"B": preload("res://vfx/puffs/arrival/flourish_b.tscn"), "R": preload("res://vfx/puffs/arrival/flourish_r.tscn"),
	"G": preload("res://vfx/puffs/arrival/flourish_g.tscn"), "C": preload("res://vfx/puffs/arrival/flourish_c.tscn"),
	"M": preload("res://vfx/puffs/arrival/flourish_m.tscn"),
}
const REMAINS: Dictionary[String, PackedScene] = {
	"W": preload("res://vfx/puffs/departure/destroy_w.tscn"), "U": preload("res://vfx/puffs/departure/destroy_u.tscn"),
	"B": preload("res://vfx/puffs/departure/destroy_b.tscn"), "R": preload("res://vfx/puffs/departure/destroy_r.tscn"),
	"G": preload("res://vfx/puffs/departure/destroy_g.tscn"), "C": preload("res://vfx/puffs/departure/destroy_c.tscn"),
}
const SLAM := preload("res://vfx/puffs/arrival/slam.tscn")
const DESTROY := preload("res://vfx/puffs/departure/destroy.tscn")
const GATHER := preload("res://vfx/puffs/departure/banish_gather.tscn")
const FLASH := preload("res://vfx/puffs/departure/banish_flash.tscn")

static func arrive(kit: VfxKit, card: CardNode, at: Vector3, colors: PackedStringArray, big: bool) -> VfxAct:
	var rest := kit.borrow(card, at)
	var hue := kit.hue_of(colors)
	var keys := colors.slice(0, 2) if colors else PackedStringArray(["C"])
	if kit.calm:
		var still := VfxAct.new(kit, 0.3, 0.9)
		still.span(0.0, 0.28, func(k: float, _dt: float) -> void:
			rest.position = rest.from.lerp(at, VfxMath.out_cubic(k))
			if k == 1.0: rest.settle())
		still.at_end(rest.settle)
		for key in keys: flourish(kit, key, at, still, 0.1, false)
		return still
	# Already in place: the caller brought the card down, so the landing is now. Otherwise bring it here first.
	var far := rest.from.distance_to(at) > 0.05
	var hit := (0.46 if big else 0.24) if far else 0.01
	var settle := 0.32 if big else 0.18
	var act := VfxAct.new(kit, hit + settle, hit + 1.6)
	if far: _bring(act, rest, hit, big)
	act.cue(hit, func() -> void:
		for key in keys: flourish(kit, key, at, act, hit, big)
		kit.sfx("enter.big" if big else "enter.small", kit.pan(at))
		kit.shock(VfxMath.at_height(at, 0.045), 3.4 if big else 1.5, hue.main * (0.42 if big else 0.28), 0.75 if big else 0.5, 0.36, hue.deep)
		kit.light(VfxMath.at_height(at, 1.1), hue.main, 26.0 if big else 9.0, 0.7 if big else 0.4)
		if big: slam(kit, at, 1.0))
	# Settle: a squash that rings out, exact at the end.
	act.span(hit, hit + settle, func(k: float, _dt: float) -> void:
		var ring := sin(k * TAU) * (1.0 - k)
		rest.grow(1.0 - ring * (0.05 if big else 0.025))
		rest.position = at + Vector3.UP * maxf(0.0, ring) * (0.1 if big else 0.03)
		rest.tip(0.0, -ring * (0.05 if big else 0.02))
		rest.heat((1.0 - k) * (1.0 - k) * (0.55 if big else 0.28), hue.core)
		if k == 1.0: rest.settle())
	act.at_end(rest.settle)
	return act
static func _bring(act: VfxAct, rest: VfxRest, hit: float, big: bool) -> void:
	var peak := 0.3 if big else hit * 0.5
	var lean := 0.3 if big else 0.12
	var grow := 0.2 if big else 0.06
	var at := rest.at
	var top := maxf(rest.from.y, at.y + (1.5 if big else 0.35))
	act.span(0.0, peak, func(k: float, _dt: float) -> void:
		var e := VfxMath.out_cubic(k)
		rest.position = VfxMath.at_height(rest.from.lerp(at, e), lerpf(rest.from.y, top, e))
		rest.tip(lean * e, 0.0)
		rest.grow(1.0 + grow * e))
	act.span(peak, hit, func(k: float, _dt: float) -> void:
		var e := VfxMath.in_quart(k) if big else k * k
		rest.position = VfxMath.at_height(at, lerpf(top, at.y, e))
		rest.tip(lean * (1.0 - e), 0.0)
		rest.grow(1.0 + grow * (1.0 - e)))

## Matter in the manner of one color, rising around a card.
static func flourish(kit: VfxKit, key: String, at: Vector3, act: VfxAct, t0: float, big: bool) -> void:
	var hue := kit.hue(key)
	var s := 1.5 if big else 1.0
	kit.pool(at, hue.main, hue.deep, 1.7 * s, 1.5 if big else 1.0, 0.7 if key == "B" else 0.6)
	kit.puff(FLOURISH[key], VfxMath.at_height(at, 0.08), {"hue": hue, "count": 1.8 if big else 1.0, "reach": s})
	match key:
		"W": _beams(kit, hue, at, act, t0, s, big)
		"U": _splash(kit, hue, at, act, t0, s)
		"R": _ring_of_fire(kit, hue, at, act, t0, s)
		"G": _tendrils(kit, hue, at, act, t0, s, 9 if big else 6)
		"C", "M": _sign(kit, hue, at, act, t0, s, 8.0 if key == "M" else 6.0)
static func _beams(kit: VfxKit, hue: VfxHue, at: Vector3, act: VfxAct, t0: float, s: float, big: bool) -> void:
	for i in 3 if big else 1:
		var beam := kit.own(act, &"pillar")
		var off := (i - 1) * 0.7 if big else 0.0
		beam.colors(hue.core, hue.main, 0.55)
		beam.params = Vector4(1.0, 0.75, 0.6, 0.0)
		beam.position = Vector3(at.x + off, 0.03, at.z - absf(off) * 0.3)
		act.span(t0 + i * 0.05, t0 + 0.85, func(k: float, _dt: float) -> void:
			beam.fade = VfxMath.bump(k, 0.2) * 0.8
			beam.scale = Vector3((0.45 if off else 0.9) * s * (1.0 - k * 0.5), 4.2 * s, 1.0))
## Water rings and the crown of a splash: short jets around the card.
static func _splash(kit: VfxKit, hue: VfxHue, at: Vector3, act: VfxAct, t0: float, s: float) -> void:
	var water := kit.own(act, &"ripple")
	var jets: Array[Vector2] = []
	water.colors(hue.main, hue.deep, 0.75)
	water.position = VfxMath.at_height(at, 0.035)
	water.grow(2.1 * s)
	act.span(t0, t0 + 0.95, func(k: float, _dt: float) -> void:
		water.progress = VfxMath.out_cubic(k)
		water.fade = 1.0 - k * k)
	for i in 17: jets.append(Vector2(i / 17.0 * TAU + kit.rand.randf_range(-0.15, 0.15), kit.rand.randf_range(0.5, 1.0)))
	act.span(t0, t0 + 0.55, func(k: float, _dt: float) -> void:
		var h := sin(PI * pow(k, 0.7))
		var r := (0.72 + 0.3 * k) * s
		for jet in jets:
			var points := PackedVector3Array()
			var away := Vector3(cos(jet.x), 0.0, sin(jet.x))
			for i in 6:
				var q := i / 5.0
				points.append(VfxMath.at_height(at, 0.03 + sin(q * 2.0) * h * jet.y * 0.8 * s) + away * (r + q * q * q * 0.5 * h))
			kit.ribbons.line(points, VfxBrush.new(VfxBrush.Style.WATER, hue.main, 0.104 * s, 0.035).faded(1.0 - k * k).seeded(jet.y)))
static func _ring_of_fire(kit: VfxKit, hue: VfxHue, at: Vector3, act: VfxAct, t0: float, s: float) -> void:
	kit.crack_open(at, 1.25 * s, hue.alt, hue.deep, 1.0, 0.9)
	act.span(t0, t0 + 0.5, func(k: float, _dt: float) -> void:
		var e := VfxMath.out_cubic(k)
		for flip in 2:
			var points := PackedVector3Array()
			for i in 33:
				var a := i / 32.0 * TAU + flip * 2.0 + k * 3.0
				points.append(Vector3(at.x + cos(a) * (0.55 + 0.6 * e) * s, 0.12 + flip * 0.16, at.z + sin(a) * (0.7 + 0.55 * e) * s))
			kit.ribbons.line(points, VfxBrush.new(VfxBrush.Style.FIRE, hue.alt, 0.04, 0.34 * s, hue.deep).faded(1.0 - k * k).seeded(flip * 0.4)))
## Tendrils curl out from under the card and let go.
static func _tendrils(kit: VfxKit, hue: VfxHue, at: Vector3, act: VfxAct, t0: float, s: float, n: int) -> void:
	var vines: Array[Vector3] = []
	for i in n: vines.append(Vector3(i / float(n) * TAU + kit.rand.randf_range(-0.25, 0.25), VfxMath.pick(kit.rand), kit.rand.randf_range(0.8, 1.2)))
	act.span(t0, t0 + 1.0, func(k: float, _dt: float) -> void:
		var grow := VfxMath.out_cubic(VfxMath.part(k, 0.0, 0.4)) * (1.0 - VfxMath.in_cubic(VfxMath.part(k, 0.6, 1.0)))
		for vine in vines:
			var points := PackedVector3Array()
			for i in 15:
				var q := i / 14.0 * grow
				var r := (0.45 + q * 0.75 * vine.z) * s
				var curl := vine.x + vine.y * q * q * 1.7
				points.append(Vector3(at.x + cos(curl) * r, 0.05 + sin(q * PI * 0.9) * 0.42 * s * vine.z, at.z + sin(curl) * r * 1.15))
			kit.ribbons.line(points, VfxBrush.new(VfxBrush.Style.VINE, VfxMath.hdr(0x3f7a2c), 0.075 * s, 0.012, hue.alt * 0.45).faded(minf(grow * 6.0, 1.0)).seeded(vine.z)))
static func _sign(kit: VfxKit, hue: VfxHue, at: Vector3, act: VfxAct, t0: float, s: float, symmetry: float) -> void:
	var seal := kit.own(act, &"seal")
	seal.colors(hue.main, hue.deep, 0.8)
	seal.params = Vector4(symmetry, 0.0, 0.0, 0.0)
	seal.position = VfxMath.at_height(at, 0.035)
	act.span(t0, t0 + 0.95, func(k: float, _dt: float) -> void:
		seal.progress = VfxMath.out_cubic(VfxMath.part(k, 0.0, 0.35))
		seal.fade = 1.0 - VfxMath.part(k, 0.55, 1.0)
		seal.grow(1.45 * s * (0.8 + 0.2 * VfxMath.out_cubic(k))))

## A heavy landing: dust wall, stones, cracks and shake.
static func slam(kit: VfxKit, at: Vector3, force: float) -> void:
	kit.puff(SLAM, VfxMath.at_height(at, 0.12), {"count": force, "layers": {"Dust": {"outward": Vector2(3.0, 6.5 * force)}}})
	kit.rocks.throw(at, roundi(8.0 * force), Vector2(0.05, 0.13), Vector2(1.6, 3.6), Vector2(2.4, 5.0), VfxMath.hdr(0x85735f), 0.0, 1.2, 0.8)
	kit.crack_open(at, 1.7 * force, VfxMath.hdr(0xffb060, 1.4), VfxMath.hdr(0x9a3a10), 1.3, 0.45)
	kit.shake(0.5 * force)
	kit.flash(0.22 * force, VfxMath.hdr(0xffe2b8))

static func destroy(kit: VfxKit, card: CardNode, colors: PackedStringArray) -> VfxAct:
	var rest := kit.borrow(card, card.global_position)
	var at := rest.at
	var hue := kit.hue(colors[0] if colors else "C")
	var act := VfxAct.new(kit, 0.72, 1.4)
	var low := VfxMath.at_height(at, maxf(0.15, at.y))
	var edge := hue.main * 0.9
	act.cue(0.0, func() -> void:
		kit.pool(at, hue.main, hue.deep, 1.5, 0.9, 0.55)
		kit.light(VfxMath.at_height(at, 0.9), hue.main, 9.0, 0.6, 0.2)
		# The outline breaks first: a hard puff under the edges.
		kit.puff(DESTROY, low, {"hue": hue})
		for key in colors if colors else PackedStringArray(["C"]): kit.puff(REMAINS.get(key, REMAINS["C"]), low, {"hue": hue}))
	act.span(0.0, 0.72, func(k: float, _dt: float) -> void:
		var jolt := 0.0 if kit.calm else sin(k * 60.0) * 0.035 * (1.0 - VfxMath.part(k, 0.0, 0.35))
		var e := VfxMath.out_cubic(k)
		rest.position = at + Vector3(jolt, 0.22 * e, 0.0)
		if not kit.calm: rest.tip(0.12 * e, 0.08 * e)
		rest.heat(0.6 * (1.0 - VfxMath.part(k, 0.0, 0.25)), hue.core)
		rest.dissolve(VfxMath.part(k, 0.06, 1.0), edge)
		if k == 1.0: rest.settle(false))
	act.at_end(rest.settle.bind(false))
	return act

static func banish(kit: VfxKit, card: CardNode) -> VfxAct:
	var rest := kit.borrow(card, card.global_position)
	var at := rest.at
	var top := at + Vector3.UP * (0.1 if kit.calm else 0.75)
	var hue := VfxHue.make(VfxMath.hdr(0xf6f8ff, 3.0), VfxMath.hdr(0xbfd4ff, 2.0), kit.hue("C").deep)
	var act := VfxAct.new(kit, 0.66, 1.2)
	var seal := kit.own(act, &"seal")
	var beam := kit.own(act, &"pillar")
	seal.colors(hue.main, VfxMath.hdr(0x6a7cff, 1.4), 0.8)
	seal.params = Vector4(6.0, 0.0, 0.0, 0.0)
	seal.position = VfxMath.at_height(at, 0.05)
	beam.colors(hue.core, hue.main)
	beam.params = Vector4(1.0, 1.0, 0.1, 0.0)
	beam.position = VfxMath.at_height(at, 0.05)
	act.cue(0.0, func() -> void:
		kit.pool(at, hue.main, hue.deep, 1.7, 1.0, 0.5)
		kit.puff(GATHER, top, {"hue": hue, "to": top}))
	act.span(0.0, 1.1, func(k: float, _dt: float) -> void:
		seal.progress = VfxMath.out_cubic(VfxMath.part(k, 0.0, 0.3))
		seal.fade = 1.0 - VfxMath.part(k, 0.55, 1.0)
		seal.grow(1.35 * (1.0 - 0.75 * VfxMath.in_cubic(VfxMath.part(k, 0.25, 0.6)))))
	# The card turns edge-on, thins to a line of light and is pulled upward.
	act.span(0.0, 0.62, func(k: float, _dt: float) -> void:
		var fold := VfxMath.in_cubic(VfxMath.part(k, 0.3, 1.0))
		rest.position = at.lerp(top, VfxMath.out_cubic(k))
		rest.size = Vector3(maxf(0.012, 1.0 - fold), 1.0 + fold * 0.5, 1.0)
		rest.heat(VfxMath.part(k, 0.1, 0.85), hue.core)
		if k == 1.0: rest.settle(false))
	act.span(0.44, 0.92, func(k: float, _dt: float) -> void:
		beam.fade = VfxMath.bump(k, 0.3) * 1.2
		beam.scale = Vector3(0.42 * (1.0 - VfxMath.out_cubic(k)) + 0.02, 6.5, 1.0))
	act.cue(0.6, func() -> void:
		kit.flare(top, hue.core, hue.main, 1.4, 0.34)
		kit.light(top, hue.main, 16.0, 0.35)
		kit.shock(VfxMath.at_height(at, 0.05), 1.8, hue.main * 0.45, 0.5, 0.2)
		kit.puff(FLASH, top, {"hue": hue}))
	act.at_end(rest.settle.bind(false))
	return act
