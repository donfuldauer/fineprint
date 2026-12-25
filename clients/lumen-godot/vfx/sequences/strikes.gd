# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxStrikes
extends RefCounted
## Plain bursts, combat hits, mana, and where a bolt lands.

const BURSTS: Dictionary[String, PackedScene] = {
	"spark": preload("res://vfx/puffs/bursts/spark.tscn"), "ember": preload("res://vfx/puffs/bursts/ember.tscn"),
	"petal": preload("res://vfx/puffs/bursts/petal.tscn"), "shard": preload("res://vfx/puffs/bursts/shard.tscn"),
	"smoke": preload("res://vfx/puffs/bursts/smoke.tscn"), "dust": preload("res://vfx/puffs/bursts/dust.tscn"),
	"holy": preload("res://vfx/puffs/bursts/holy.tscn"), "toxic": preload("res://vfx/puffs/bursts/toxic.tscn"),
	"frost": preload("res://vfx/puffs/bursts/frost.tscn"), "arcane": preload("res://vfx/puffs/bursts/arcane.tscn"),
	"blood": preload("res://vfx/puffs/bursts/blood.tscn"), "leaf": preload("res://vfx/puffs/bursts/leaf.tscn"),
	"coin": preload("res://vfx/puffs/bursts/coin.tscn"), "confetti": preload("res://vfx/puffs/bursts/confetti.tscn"),
}
## What a bolt of each color bursts into.
const REMAINS: Dictionary[String, Array] = {
	"W": ["holy"], "U": ["shard", "frost"], "B": ["arcane", "smoke"], "R": ["spark", "ember"], "G": ["leaf", "toxic"], "C": ["shard"], "M": ["spark", "arcane"],
}
const IMPACT := preload("res://vfx/puffs/strikes/impact.tscn")
const IMPACT_DUST := preload("res://vfx/puffs/strikes/impact_dust.tscn")
const STRIKE := preload("res://vfx/puffs/strikes/strike.tscn")
const MANA_SOURCE := preload("res://vfx/puffs/mana/source.tscn")
const MANA_ARRIVAL := preload("res://vfx/puffs/mana/arrival.tscn")
const MANA_TRAIL: Dictionary[String, PackedScene] = {
	"W": preload("res://vfx/puffs/mana/trail_w.tscn"), "U": preload("res://vfx/puffs/mana/trail_u.tscn"),
	"B": preload("res://vfx/puffs/mana/trail_b.tscn"), "R": preload("res://vfx/puffs/mana/trail_r.tscn"),
	"G": preload("res://vfx/puffs/mana/trail_g.tscn"), "C": preload("res://vfx/puffs/mana/trail_c.tscn"),
}

## Options: count, power, color, direction.
static func burst(kit: VfxKit, kind: String, at: Vector3, o := {}) -> void:
	if kind not in BURSTS: return push_warning("Unknown burst " + kind)
	var power: float = o.get("power", 1.0)
	var options := {"push": 0.6 + power * 0.4, "count": 0.5 + power * 0.5}
	if "color" in o: options["color"] = o["color"]
	if "direction" in o: options.merge({"direction": o["direction"], "spread": 0.45})
	if o.get("count", 0): options["total"] = o["count"]
	kit.puff(BURSTS[kind], at, options)

static func impact(kit: VfxKit, at: Vector3, direction: Vector3, power: float) -> void:
	var f := clampf(power / 8.0, 0.0, 1.0)
	var way := direction.normalized() if direction else Vector3.UP
	var spray := (way * 0.9 + Vector3.UP * 0.55).normalized()
	var spot := VfxMath.at_height(at, maxf(at.y, 0.25))
	var size := 0.75 + f * 1.1
	var hot := VfxMath.hdr(0xff8a30, 2.6)
	# A hard fan along the blow, a thin ring of slow sparks and matter that stays a little longer.
	kit.puff(IMPACT, spot, {"force": f, "direction": spray})
	kit.puff(IMPACT_DUST, VfxMath.at_height(spot, 0.15), {"force": f})
	kit.flare(spot, VfxMath.hdr(0xfff1cc, 3.0), hot, size * 1.15, 0.2 + f * 0.12)
	kit.shock(VfxMath.at_height(at, 0.05), 1.0 + f * 2.2, VfxMath.hdr(0xffd9a4, 1.1), 0.36 + f * 0.24, 0.3, VfxMath.hdr(0xb06a3a, 0.8))
	kit.light(VfxMath.at_height(spot, 0.9), VfxMath.hdr(0xffa050), 10.0 + f * 22.0, 0.28 + f * 0.2)
	if power >= 3.0: _cut(kit, spot, way, size)
	if power >= 6.0:
		kit.crack_open(at, 1.1 + f * 0.9, hot, VfxMath.hdr(0xa02808), 0.9, 0.5)
		kit.rocks.throw(at, 5 + roundi(f * 5.0), Vector2(0.05, 0.13), Vector2(1.5, 3.4), Vector2(2.4, 4.6), VfxMath.hdr(0x7a6a5a), 0.6, 1.0)
	kit.shake(0.16 + f * 0.5)
	if power >= 4.0: kit.flash(0.08 + f * 0.18, VfxMath.hdr(0xffd9a8))
static func _cut(kit: VfxKit, spot: Vector3, way: Vector3, size: float) -> void:
	var act := VfxAct.new(kit, 0.0, 0.24)
	var cut := kit.own(act, &"slash")
	var view := kit.camera.global_basis if kit.camera else Basis.IDENTITY
	cut.colors(VfxMath.hdr(0xfff0d0, 3.0), VfxMath.hdr(0xff6a28, 2.4))
	cut.params = Vector4(0.0, 0.0, 0.0, atan2(way.dot(view.y), way.dot(view.x)) + PI / 2.0 + kit.rand.randf_range(-0.4, 0.4))
	cut.position = spot
	act.span(0.0, 0.24, func(k: float, _dt: float) -> void:
		cut.progress = VfxMath.out_cubic(k)
		cut.fade = 0.4 if kit.calm else 1.0
		cut.grow(size * 1.35))
	kit.run(act)

## A bolt of one color hits.
static func strike(kit: VfxKit, at: Vector3, key: String, power: float) -> void:
	var hue := kit.hue(key)
	var f := clampf(power / 7.0, 0.0, 1.0)
	var s := 1.0 + f * 0.9
	var spot := VfxMath.at_height(at, maxf(0.3, at.y))
	for kind: String in REMAINS[key]: burst(kit, kind, spot, {"power": 0.8 + f * 1.4})
	kit.puff(STRIKE, spot, {"hue": hue, "force": f})
	kit.flare(spot, hue.core, hue.main, 1.1 * s, 0.34)
	kit.shock(VfxMath.at_height(at, 0.05), 1.3 * s, hue.main * 0.55, 0.5, 0.26, hue.deep)
	kit.pool(at, hue.main, hue.deep, 1.7 * s, 0.7)
	kit.light(VfxMath.at_height(spot, 1.0), hue.main, 14.0 + f * 18.0, 0.4)
	kit.shake(0.12 + f * 0.35)
	kit.flash(0.08 + f * 0.2, hue.main)
static func bolt(kit: VfxKit, from: Vector3, to: Vector3, colors: PackedStringArray, power: float) -> VfxAct:
	from.y = maxf(from.y, 0.35)
	to.y = maxf(to.y, 0.2)
	var key := kit.key_of(colors)
	if kit.calm:
		var act := VfxAct.new(kit, 0.25, 0.3)
		var brush := VfxBrush.new(VfxBrush.Style.ENERGY, kit.hue(key).main, 0.1)
		act.span(0.0, 0.3, func(k: float, _dt: float) -> void: kit.ribbons.line([from, to], brush.faded(1.0 - k)))
		act.cue(0.2, strike.bind(kit, to, key, power))
		return act
	return VfxLance.new(kit, from, to, power) if key == "W" else VfxBolt.new(kit, from, to, colors, power)

static func mana(kit: VfxKit, from: Vector3, to: Vector3, color: String) -> void:
	var hue := kit.hue(color)
	var a := VfxMath.at_height(from, maxf(from.y, 0.2))
	var b := VfxMath.at_height(to, maxf(to.y, 0.2))
	var far := a.distance_to(b)
	var time := 0.34 + minf(far / 12.0, 1.0) * 0.2
	var side := kit.rand.randf_range(-1.0, 1.0) * (0.3 + far * 0.08)
	var act := VfxAct.new(kit, time, time + 0.3)
	var trail := VfxTrail.new(0.22)
	var brush := VfxBrush.new(VfxBrush.Style.ENERGY, hue.main, 0.01, 0.13).rooted()
	kit.puff(MANA_SOURCE, VfxMath.at_height(a, 0.08), {"hue": hue})
	var wake := kit.stream(act, MANA_TRAIL.get(color, MANA_TRAIL["C"]), a, {"hue": hue})
	act.span(0.0, time, func(raw: float, dt: float) -> void:
		var head := arc(a, b, 0.5 + far * 0.1, side, VfxMath.in_out(raw) * 0.6 + raw * 0.4)
		trail.push(head, dt)
		wake.global_position = head
		kit.ribbons.line(trail.points, brush))
	act.cue(time, func() -> void:
		wake.halt()
		kit.puff(MANA_ARRIVAL, b, {"hue": hue})
		kit.flare(b, hue.core, hue.main, 0.55, 0.25))
	act.span(time, time + 0.22, func(k: float, dt: float) -> void:
		trail.push(b, dt)
		kit.ribbons.line(trail.points, brush.faded(1.0 - k)))
	kit.run(act)
## Curve from one point to the other that leaves the table.
static func arc(from: Vector3, to: Vector3, lift: float, side: float, k: float) -> Vector3:
	var across := Vector3(from.z - to.z, 0.0, to.x - from.x).normalized() * side
	return from.lerp(to, k) + (across + Vector3.UP * lift) * 4.0 * k * (1.0 - k)
