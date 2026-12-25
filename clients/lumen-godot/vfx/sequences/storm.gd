# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxStorm
extends VfxEntrance
## Signs rain over the table, four corners are struck, then the sky strikes the card and cages it.

const DATA := preload("res://vfx/puffs/storm/data.tscn")
const CORNER := preload("res://vfx/puffs/storm/corner.tscn")
const BLAST := preload("res://vfx/puffs/storm/strike.tscn")
const LANDING := preload("res://vfx/puffs/storm/land.tscn")
const STRIKE := 1.12
const HIT := 1.95
const CEILING := 8.0

var _top: Vector3
var _cyan := VfxMath.hdr(0x35e0ff, 2.1)
var _blue := VfxMath.hdr(0x2a5cff, 1.6)
var _pink := VfxMath.hdr(0xff2e9a, 2.0)
var _white := VfxMath.hdr(0xdff6ff, 3.6)

## A falling column of signs.
class Strip:
	var foot: Vector3
	var start: float
	var speed: float
	var length: float
	var brush: VfxBrush

func _init(on: VfxKit, card: VfxRest) -> void:
	super(on, card, 2.3, 2.9)
	_top = over(at.y + 1.5)
	span(0.0, 2.4, func(_k: float, _dt: float) -> void:
		kit.dim(0.6 * VfxMath.part(time, 0.0, 0.25) * (1.0 - VfxMath.part(time, 1.9, 2.4)), VfxMath.hdr(0x030818), at, 0.75))
	_rain()
	_flicker()
	var i := 0
	for foot: Vector3 in [Vector3(-8.2, 0.05, -5), Vector3(8.2, 0.05, 5), Vector3(8.2, 0.05, -5), Vector3(-8.2, 0.05, 5)]:
		_strike_corner(i, foot)
		i += 1
	var rand := kit.rand
	for blow: Vector2 in [Vector2(0.0, 0.62), Vector2(0.05, 0.42), Vector2(0.13, 0.5)]:
		_bolt(STRIKE + blow.x, 0.3, Vector3(at.x + 1.0 + rand.randf_range(-2.0, 2.0), 12.0, at.z - 3.0), _top, blow.y, _pink if blow.x else _cyan)
	cue(STRIKE, _strike)
	span(STRIKE, STRIKE + 0.3, func(k: float, _dt: float) -> void:
		var e := VfxMath.out_cubic(k)
		rest.dissolve(0.6 * (1.0 - e), _cyan)
		rest.heat(1.0 - 0.75 * e, _white)
		rest.grow(1.28 + 0.2 * (1.0 - e)))
	_cage()
	span(STRIKE + 0.3, HIT - 0.14, func(k: float, _dt: float) -> void:
		rest.position = _top + Vector3.UP * (0.25 * VfxMath.out_cubic(k) + sin(time * 34.0) * 0.012)
		rest.grow(1.28)
		rest.dissolve(0.0)
		rest.heat(0.25 * (1.0 - k), _cyan))
	land(HIT - 0.14, HIT, 2.26, 1.75, 0.5, 0.28)
	cue(HIT, _touch_down)
## Curtains of signs fall over the whole table and pile up around the card.
func _rain() -> void:
	var rand := kit.rand
	var strips: Array[Strip] = []
	var splashes: Array[PackedVector4Array] = [PackedVector4Array(), PackedVector4Array()]
	for i in 58:
		var strip := Strip.new()
		var a := rand.randf_range(0.0, TAU)
		var d := rand.randf_range(1.1, 2.3)
		var hot := rand.randf() < 0.3
		strip.foot = over(0.0) + Vector3(cos(a), 0.0, sin(a) * 0.8) * d if i % 3 == 0 else Vector3(rand.randf_range(-10.0, 10.0), 0.0, rand.randf_range(-7.0, 5.0))
		strip.start = rand.randf_range(-0.1, 0.8)
		strip.speed = rand.randf_range(9.0, 16.0)
		strip.length = rand.randf_range(2.2, 4.6)
		strip.brush = VfxBrush.new(VfxBrush.Style.GLYPH, _pink if hot else _cyan, rand.randf_range(0.075, 0.14), 0.0, _blue).seeded(rand.randf())
		strip.brush.end = strip.brush.width
		strips.append(strip)
		splashes[int(hot)].append(Vector4(strip.foot.x, 0.0, strip.foot.z, strip.start + (CEILING - 0.2) / strip.speed))
	cue(0.0, func() -> void:
		for hot in 2:
			var spots := splashes[hot]
			kit.puff(DATA, Vector3(0.0, 0.05, 0.0), {"hue": VfxHue.make(_white, _pink if hot else _cyan), "total": spots.size() * 1.4, "spot_count": spots.size(), "spots": spots}))
	span(0.0, 2.2, func(_k: float, _dt: float) -> void:
		var fade := 1.0 - VfxMath.part(time, 1.55, 2.2)
		for strip in strips:
			var y := CEILING - (time - strip.start) * strip.speed
			var bottom := maxf(0.03, y)
			var high := minf(CEILING, y + strip.length)
			if time < strip.start or high <= bottom + 0.05: continue
			var up := Vector3.UP
			kit.ribbons.line([strip.foot + up * high, strip.foot + up * (high + bottom) / 2.0, strip.foot + up * bottom], strip.brush.faded(fade * 0.95)))
## The card flickers like a bad signal, then hangs in the air.
func _flicker() -> void:
	span(0.0, 0.4, func(k: float, _dt: float) -> void:
		rest.position = rest.from.lerp(_top, VfxMath.out_cubic(k))
		rest.tip(0.5 * VfxMath.out_cubic(k), 0.0))
	span(0.1, STRIKE, func(k: float, _dt: float) -> void:
		var tick := int(time * 24.0)
		var on := (tick * 7919 % 11) / 11.0
		rest.dissolve(0.62 + 0.16 * on - 0.12 * k, _cyan)
		rest.heat(0.16 + 0.3 * on * on, _cyan)
		if time > 0.4:
			var glitch := 0.12 if tick % 5 == 0 else 0.0
			rest.position = _top + Vector3((on - 0.5) * glitch, sin(time * 5.0) * 0.05, 0.0)
			rest.size = Vector3(1.28 * (1.0 + glitch * 0.8), 1.28, 1.28))
func _bolt(t0: float, hold: float, from: Vector3, to: Vector3, width: float, color: Color) -> void:
	var shape := kit.rand.randf_range(1.0, 9.0)
	var glow := VfxBrush.new(VfxBrush.Style.ENERGY, color, width, width * 0.8)
	var core := VfxBrush.new(VfxBrush.Style.ENERGY, _white, width * 0.42)
	span(t0, t0 + hold, func(k: float, _dt: float) -> void:
		var flick := int(time * 26.0)
		var a := pow(1.0 - k, 0.7) * (0.5 if flick % 3 == 2 else 1.0)
		kit.ribbons.lightning(from, to, glow.faded(a), shape + flick * 0.37, 3)
		kit.ribbons.lightning(from, to, core.faded(a), shape + flick * 0.37, 0))
func _strike_corner(i: int, foot: Vector3) -> void:
	var t0 := 0.34 + i * 0.17
	var color := _pink if i % 2 else _cyan
	_bolt(t0, 0.24, Vector3(foot.x * 0.8 + kit.rand.randf_range(-1.0, 1.0), 10.0, foot.z - 2.0), foot, 0.36, color)
	cue(t0, func() -> void:
		kit.light(VfxMath.at_height(foot, 1.4), color, 24.0, 0.3)
		kit.shock(foot, 2.6, color * 0.7, 0.5)
		kit.crack_open(foot, 1.3, VfxMath.hdr(0xc8f6ff, 2.0), color, 0.9, 1.0)
		kit.flare(VfxMath.at_height(foot, 0.4), _white, color, 1.7, 0.25)
		kit.puff(CORNER, foot, {"hue": VfxHue.make(_white, color)})
		kit.shake(0.18)
		kit.flash(0.08, color))
	# Afterwards each corner feeds the cage.
	var feed := VfxBrush.new(VfxBrush.Style.ENERGY, color, 0.1).faded(0.45)
	span(t0 + 0.2, STRIKE + 0.1, func(_k: float, _dt: float) -> void: kit.ribbons.lightning(foot, _top, feed, i * 3.1 + int(time * 20.0) * 0.29, 1, 0.2))
func _strike() -> void:
	kit.sfx("signature.hit", kit.pan(at))
	kit.flare(_top, _white, _cyan, 3.0, 0.34)
	kit.light(over(2.6), _cyan, 24.0, 0.8, 0.1)
	kit.shock(over(0.05), 5.5, _cyan * 0.7, 0.75, 0.2, _pink)
	kit.puff(BLAST, _top)
	kit.shake(0.8)
	kit.flash(0.39, VfxMath.hdr(0xb8f0ff))
## A drum of current with arcs between its rims.
func _cage() -> void:
	var cage := kit.own(self, &"cage")
	cage.colors(_cyan, _blue, 0.75)
	cage.params = Vector4(14.0, 0.0, 0.0, 0.0)
	cage.position = over(0.04)
	span(STRIKE + 0.04, HIT + 0.25, func(_k: float, _dt: float) -> void:
		var grow := VfxMath.out_back(VfxMath.part(time, STRIKE + 0.04, STRIKE + 0.3))
		var out := VfxMath.part(time, HIT, HIT + 0.25)
		var radius := maxf(0.01, 1.12 * grow * (1.0 + out * 1.4))
		var height := maxf(0.01, 2.7 * grow * (1.0 - out * 0.7))
		var tick := int(time * 18.0)
		cage.fade = (1.0 - out) * 0.9
		cage.scale = Vector3(radius, height, radius)
		for i in 5:
			var a := fmod(tick * 1.7 + i * 1.31, TAU)
			var b := a + 0.7
			var brush := VfxBrush.new(VfxBrush.Style.ENERGY, _pink if i % 2 else _cyan, 0.085).faded(1.0 - out)
			kit.ribbons.lightning(over(0.05) + Vector3(cos(a), 0.0, sin(a)) * radius, over(height) + Vector3(cos(b), 0.0, sin(b)) * radius, brush, tick * 0.7 + i, 0, 0.14))
func _touch_down() -> void:
	kit.sfx("enter.big", kit.pan(at))
	kit.shock(over(0.05), 4.6, _pink * 0.8, 0.7, 0.24, _blue)
	kit.crack_open(at, 2.1, VfxMath.hdr(0xd0f8ff, 2.2), _blue, 0.95, 1.1)
	kit.light(over(1.4), _cyan, 26.0, 0.6)
	kit.flare(over(0.4), _white, _blue, 2.2, 0.3)
	kit.puff(LANDING, over(0.2))
	kit.shake(0.55)
	kit.flash(0.15, _cyan)
