# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonRobot
extends Prop
## A robot that sells cans. Every seventh knock is a jackpot.

const JACKPOT := 7

var _lean := Spring.new(0.0, 170.0, 7.0)
var _hop := Spring.new(0.0, 260.0, 10.0)
var _look := Spring.new(0.0, 60.0, 8.0)
var _blink := 2.0
var _shocked := 0.0
var _served := 0
var _cans: Array[NeonCan] = []
@onready var _neon := place as Neon
@onready var _random := _neon.random
@onready var _body: Node3D = $Body
@onready var _neck: Node3D = $Body/Model/Robot/Neck
@onready var _gaze: Node3D = $Body/Model/Robot/Neck/Gaze
@onready var _slot: Marker3D = $Slot

func _ready() -> void:
	for can: Node3D in $Cans.get_children():
		can.visible = false
		_cans.append(NeonCan.new(can))

func poke(_point: Vector3) -> void:
	place.sfx("prop.robot", global_position, {"pan": 0.6, "pitch": 0.95 + _random.randf() * 0.15})
	_lean.v += 3.4 if _random.randf() < 0.5 else -3.4
	_hop.v += 3.6
	_shocked = 0.9
	_neon.power.value[NeonPower.ROBOT] = 2.4
	var jackpot := _served % JACKPOT == JACKPOT - 1
	for i in (6 if jackpot else 1): place.after(0.12 + i * 0.1, _serve)
	if jackpot: ($Jackpot as Burst).fire()

func _serve() -> void:
	var way := (global_basis * Vector3(_random.randf_range(-0.4, 0.4), 0, 1)) * _random.randf_range(0.9, 1.6)
	way.y = 2.6 + _random.randf() * 1.2
	var spin := Vector3(_random.randf_range(-14, 14), _random.randf_range(-6, 6), _random.randf_range(-14, 14))
	_cans[_served % _cans.size()].launch(_slot.global_position, way, spin)
	_served += 1

func _process(delta: float) -> void:
	for can in _cans:
		var hit := can.step(delta)
		if hit > 1.2: place.sfx("prop.lantern", global_position, {"pan": 0.6, "gain": minf(0.6, hit * 0.12), "pitch": 1.7 + _random.randf() * 0.3})
	var t := place.time
	var lean := _lean.step(delta)
	var hop := maxf(0.0, _hop.step(delta))
	_body.position.y = hop * 0.3 + sin(t * 2.2) * 0.006
	_body.rotation.z = lean * 0.09
	_look.target = sin(t * 0.43) + sin(t * 0.91) * 0.6
	_neck.rotation = Vector3(0.0, _look.step(delta) * 0.34, -lean * 0.13)
	_neck.position.y = 1.25 + hop * 0.12 + sin(t * 2.2 + 0.7) * 0.008
	_blink -= delta
	_shocked -= delta
	if _blink < 0.0: _blink = 2.4 + absf(sin(t * 9.0)) * 2.6
	var wide := 1.5 if _shocked > 0.0 else (0.12 if _blink < 0.12 else 1.0)
	_gaze.scale = Vector3(NeonKit.damp(_gaze.scale.x, 1.15 if _shocked > 0.0 else 1.0, 20.0, delta), NeonKit.damp(_gaze.scale.y, wide, 30.0, delta), 1.0)
