# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name TockRig
extends PetRig
## Tock's live layer: clockwork that ticks once a second, wheels that turn faster when it is excited, tufts
## and wings on springs, and a bell that rings when a clip strikes it.

## Turns of the wheels against gearA: teeth 12, 9 and 8, and where they start.
const GEAR_B := Vector2(-12.0 / 9.0, 0.2)
const GEAR_C := Vector2(-12.0 / 8.0, 0.35)
const KEY := Vector2(0.5, 0.0)

@export var pet: Pet

var _tufts: Array[PetSpring] = [PetSpring.new(260.0, 11.0), PetSpring.new(260.0, 11.0)]
var _wings := [PetSpring.whip(3, 240.0, 15.0), PetSpring.whip(3, 240.0, 15.0)]
var _bell := PetSpring.new(190.0, 3.2)
var _gears := 0.0

func strike(cue: StringName) -> void:
	if cue == &"ding": _bell.v += 14.0

func _advance(delta: float) -> void:
	var beat := fmod(clock, 1.0)
	var tick := exp(-beat * 14.0) * sin(beat * 60.0)
	for i in 2:
		_tufts[i].step(live.ears * 0.32 + tick * 0.08, delta)
		PetSpring.step_whip(_wings[i], 0.05, delta)
	_gears += delta * maxf(0.08, 0.9 + pet.special * 3.0 + (pet.glow + live.glow) * 1.2) + maxf(0.0, tick) * 0.02
	_bell.step(live.sway * 0.4 + rate_turn * -0.04 - rate_x * 0.2, delta)

func _shape() -> void:
	var p := live
	var sq := p.squash
	_shift(&"root", p.x, 0.0, p.z)
	# Metal squashes less, and compresses between head and body instead.
	_swell(&"root", sq * 0.2, -sq * 0.35, sq * 0.2)
	_shift(&"body", 0.0, -sq * 0.13, 0.0)
	_turn(&"body", p.lean * 0.8, 0.0, -p.sway)
	_shift(&"head", 0.0, -sq * 0.12, 0.0)
	_turn(&"head", p.nod * 0.8 - p.lean * 0.35, p.turn, -p.tilt * 0.9 + p.sway * 0.3, EULER_ORDER_YXZ)
	for i in 2:
		var s := 1.0 - 2.0 * i
		var side := "R" if i else "L"
		_shift(StringName("foot" + side), 0.0, sq * 0.02, 0.0)
		var e := _tufts[i].x
		_turn(StringName("tuft" + side), minf(0.0, e) * 0.9, 0.0, s * e * 0.9)
		_turn(StringName("brow" + side), 0.0, 0.0, s * (e * 0.35 + p.anger * 0.34))
		_shift(StringName("brow" + side), 0.0, maxf(-0.045, -p.lid * 0.02 + e * 0.05), 0.0)
		var w: Array[PetSpring] = _wings[i]
		_turn(StringName("wing" + side), 0.0, 0.0, s * w[0].x)
		_turn(StringName("feather" + side), 0.0, 0.0, s * ((w[1].x - w[0].x) * 0.9 + w[1].x * 0.12))
		_turn(StringName("quill" + side), 0.0, 0.0, s * ((w[2].x - w[1].x) * 1.1 + w[2].x * 0.1))
	_turn(&"gearA", 0.0, 0.0, _gears)
	_turn(&"gearB", 0.0, 0.0, _gears * GEAR_B.x + GEAR_B.y)
	_turn(&"gearC", 0.0, 0.0, _gears * GEAR_C.x + GEAR_C.y)
	_turn(&"key", 0.0, 0.0, _gears * KEY.x + KEY.y)
	_turn(&"tailfan", sin(clock * (4.0 + p.wag * 10.0)) * p.wag * 0.08, sin(clock * (4.0 + p.wag * 9.0)) * (0.02 + p.wag * 0.2), 0.0)
	_turn(&"bell", 0.0, 0.0, _bell.x)
