# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxBolt
extends VfxAct
## Projectile of every color but white: strands that wind around a curve, each color in its own matter.

const TRAILS: Dictionary[String, PackedScene] = {
	"U": preload("res://vfx/puffs/strikes/trail_u.tscn"), "B": preload("res://vfx/puffs/strikes/trail_b.tscn"),
	"R": preload("res://vfx/puffs/strikes/trail_r.tscn"), "G": preload("res://vfx/puffs/strikes/trail_g.tscn"),
	"C": preload("res://vfx/puffs/strikes/trail_glow.tscn"), "M": preload("res://vfx/puffs/strikes/trail_glow.tscn"),
}
const GLINTS := preload("res://vfx/puffs/strikes/trail_glints.tscn")
## Seconds in the air over a long way, height of the curve, strands, seconds of trail behind each,
## and the radius and turns per second (in radians) with which they wind.
const FLIGHT: Dictionary[String, Dictionary] = {
	"U": {"seconds": 0.4, "lift": 0.7, "strands": 3, "trail": 0.2, "radius": 0.24, "turn": 26.0},
	"B": {"seconds": 0.52, "lift": 0.35, "strands": 4, "trail": 0.3, "radius": 0.2, "turn": 9.0},
	"R": {"seconds": 0.42, "lift": 1.5, "strands": 2, "trail": 0.24, "radius": 0.05, "turn": 20.0},
	"G": {"seconds": 0.48, "lift": 0.9, "strands": 3, "trail": 0.3, "radius": 0.22, "turn": 15.0},
	"C": {"seconds": 0.36, "lift": 0.6, "strands": 1, "trail": 0.16, "radius": 0.0, "turn": 0.0},
	"M": {"seconds": 0.48, "lift": 1.0, "strands": 3, "trail": 0.26, "radius": 0.26, "turn": 22.0},
}

var _key: String
var _hue: VfxHue
var _big: float
var _from: Vector3
var _to: Vector3
var _lift: float
var _side: float
var _trails: Array[VfxTrail] = []
var _brushes: Array[VfxBrush] = []
var _wake: Array[VfxPuff] = []

func _init(on: VfxKit, a: Vector3, b: Vector3, colors: PackedStringArray, power: float) -> void:
	_key = on.key_of(colors)
	var flight: Dictionary = FLIGHT[_key]
	var far := a.distance_to(b)
	var seconds: float = flight["seconds"] * lerpf(0.8, 1.15, clampf(far / 10.0, 0.0, 1.0))
	super(on, seconds, seconds + 0.4)
	_hue = kit.hue(_key)
	_big = 0.8 + clampf(power / 7.0, 0.0, 1.0) * 0.7
	_from = a
	_to = b
	_lift = flight["lift"] * clampf(far / 5.0, 0.0, 1.0)
	_side = kit.rand.randf_range(-0.8, 0.8) * (1.6 if _key == "B" else 1.0)
	for i in maxi(int(flight["strands"]), colors.size() if _key == "M" else 0):
		_trails.append(VfxTrail.new(flight["trail"]))
		_brushes.append(_brush(i, colors))
	_wake.append(kit.stream(self, TRAILS[_key], a, {"hue": _hue, "layers": _swell()}))
	if _key in ["C", "M"]:
		for c in colors if _key == "M" else PackedStringArray(["C"]):
			_wake.append(kit.stream(self, GLINTS, a, {"hue": kit.hue(c), "count": 1.0 / maxi(colors.size(), 1)}))
	span(0.0, seconds, _fly)
	cue(seconds, func() -> void:
		for puff in _wake: puff.halt()
		VfxStrikes.strike(kit, b, _key, power))
	span(seconds, seconds + 0.25, func(k: float, dt: float) -> void:
		for trail in _trails: trail.push(_to, dt)
		_draw(1.0 - k))
## Fire and light are as big as the bolt is strong.
func _swell() -> Dictionary:
	match _key:
		"R": return {"Flames": {"size": Vector2(0.16, 0.3) * _big}, "Glow": {"size": Vector2(0.36, 0.44) * _big}}
		"C", "M": return {"Glow": {"size": Vector2(0.24, 0.32) * _big}}
	return {}
func _brush(i: int, colors: PackedStringArray) -> VfxBrush:
	const S := VfxBrush.Style
	match _key:
		"U": return VfxBrush.new(S.WATER, _hue.alt if i else _hue.main, 0.01, 0.15 * _big).rooted().seeded(i * 0.3) if i < 2 else VfxBrush.new(S.ENERGY, _hue.core, 0.02, 0.14 * _big).rooted()
		"B": return VfxBrush.new(S.SHADE, VfxMath.hdr(0x140822), 0.02, (0.3 - i * 0.04) * _big, _hue.alt if i % 2 else _hue.main).rooted(0.2).seeded(i * 0.23)
		"R": return VfxBrush.new(S.FIRE, _hue.main, 0.1, (0.22 if i else 0.42) * _big, _hue.deep).seeded(i * 0.4)
		"G": return VfxBrush.new(S.VINE, VfxMath.hdr(0x4c8a34), 0.01, 0.075 * _big, _hue.alt * 0.7).rooted().seeded(i * 0.3)
		"C": return VfxBrush.new(S.ENERGY, _hue.main, 0.02, 0.24 * _big).rooted()
	return VfxBrush.new(S.ENERGY, kit.hue(colors[i % colors.size()]).main, 0.02, 0.17 * _big).rooted()
func _draw(fade: float) -> void:
	for i in _trails.size():
		var strength := 0.4 if _key == "U" and i == 2 else 0.7 if _key in ["R", "M"] else 1.0
		kit.ribbons.line(_trails[i].points, _brushes[i].faded(fade * strength))
func _path(k: float) -> Vector3:
	return VfxStrikes.arc(_from, _to, _lift, _side, clampf(k, 0.0, 1.0))
func _fly(raw: float, dt: float) -> void:
	var k := lerpf(VfxMath.in_out(raw), raw * raw, 0.55)
	var open := pow(maxf(sin(PI * minf(1.0, raw * 1.02)), 0.0), 0.7)
	var head := _path(k)
	var flight: Dictionary = FLIGHT[_key]
	var ahead := _path(k - 0.02).direction_to(_path(k + 0.02))
	var v := ahead.cross(Vector3.UP).normalized()
	var w := v.cross(ahead)
	for i in _trails.size():
		var radius: float = flight["radius"] + (i * 0.07 if _key == "B" else 0.0)
		if _key == "U" and i == 2: radius = 0.03
		var turn: float = time * (flight["turn"] + (i * 3.0 if _key == "B" else 0.0)) + i / float(_trails.size()) * TAU
		_trails[i].push(head + (v * cos(turn) + w * sin(turn)) * radius * open * _big, dt)
	_draw(1.0)
	for puff in _wake: puff.global_position = head
	if _key == "G": _wake[0].layers()[0].steer(ahead)
	var tick := int(time * 40.0)
	if _key == "U" and tick % 2:
		kit.ribbons.lightning(_trails[0].points[-1], _trails[1].points[-1], VfxBrush.new(VfxBrush.Style.ENERGY, _hue.core, 0.05), tick * 0.13, 0, 0.12)
