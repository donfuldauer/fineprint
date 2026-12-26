# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Growth
extends Prop
## A cluster of crystals at the rim. Two clicks crack it, the third breaks it. It grows back.

const HEAL := 7.0
const REGROW := 4.0

@export var stone: GeometryInstance3D
@export var height := 2.1
## Colors at the foot and at the tips.
@export var foot := Color("8248ff")
@export var tip := Color("cfa4ff")
## Shifts the shimmer, so that no two pulse together.
@export var phase := 1.0

## Light from inside. Fades to a shimmer by itself.
var glow := 0.0

var _hits := 0
var _gone := false
var _heal := 0.0
var _crack := 0.0
var _scale := Spring.new(1.0, 110.0, 9.0)
var _shake := Spring.new(0.0, 420.0, 9.0)
var _meridian: Meridian:
	get: return place as Meridian

func _ready() -> void:
	stone.rotation_order = EULER_ORDER_XYZ
	for burst: Burst in [$Chips, $Splinters, $Regrowth]: burst.set_instance_shader_parameter(&"tint", _light(tip))
	for burst: Burst in [$Dust, $Flash]: burst.set_instance_shader_parameter(&"tint", _light(foot))

func poke(point: Vector3) -> void:
	if _gone:
		# Coax it back early.
		place.sfx("prop.crystal", position, {"pitch": 0.7, "gain": 0.5})
		_heal = minf(_heal, 0.15)
		return
	_hits += 1
	_heal = HEAL
	_shake.v += 9.0
	glow = 0.55
	place.sfx("prop.crystal", position, {"pitch": 1.25 - _hits * 0.17})
	if _hits < 3:
		_meridian.shards.burst(point, 0.2, 3, 2.2, tip.srgb_to_linear(), 4.0)
		$Chips.fire(point)
	else: _break()

func _break() -> void:
	_gone = true
	_hits = 0
	_heal = REGROW
	_scale.x = 0.0
	_scale.target = 0.0
	_scale.v = 0.0
	stone.visible = false
	place.sfx("prop.crystal", position, {"pitch": 0.55})
	place.sfx("prop.stone", position, {"pitch": 0.8, "gain": 0.7})
	_meridian.shards.burst(position, height * 0.8, 20, 3.1, tip.srgb_to_linear())
	for burst: Burst in [$Splinters, $Dust, $Flash]: burst.fire()
	_meridian.table.pulse(position * Vector3(0.9, 0, 1), foot.srgb_to_linear(), 1.4)
	place.shake(0.16)

func _grow() -> void:
	_gone = false
	stone.visible = true
	_scale.target = 1.0
	glow = 1.4
	place.sfx("prop.crystal", position, {"pitch": 1.5, "gain": 0.6})
	$Regrowth.fire()

func _process(delta: float) -> void:
	_crack = Meridian.damp(_crack, 0.0 if _gone else _hits * 0.5, 14.0, delta)
	glow = Meridian.damp(glow, 0.1 + 0.05 * sin(place.time * 0.8 + phase), 2.2, delta)
	if _heal > 0.0:
		_heal -= delta
		if _heal <= 0.0:
			_hits = 0
			if _gone: _grow()
	stone.set_instance_shader_parameter(&"crack", _crack)
	stone.set_instance_shader_parameter(&"glow", glow)
	var size := maxf(0.001, _scale.step(delta))
	var tilt := _shake.step(delta)
	stone.scale = Vector3(pow(size, 1.4), size, pow(size, 1.4))
	stone.rotation = Vector3(tilt * 0.02, 0.0, -tilt * 0.03)

static func _light(color: Color) -> Vector3:
	var c := color.srgb_to_linear()
	return Vector3(c.r, c.g, c.b)
