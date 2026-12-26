# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Gargoyle
extends Prop
## A gargoyle that is only mostly stone.

## Where it looks at rest, and then in turn when it is clicked: pitch and yaw in radians.
@export var rest := Vector2(0.1, 0.25)
@export var looks: Array[Vector2] = [Vector2(-0.25, 0.0), Vector2(-0.05, -0.62), Vector2(0.05, 0.75)]
@export var startled := Vector2(-0.3, -0.1)

var _yaw := Spring.new(rest.y, 26.0, 7.5)
var _pitch := Spring.new(rest.x, 30.0, 8.0)
var _open := Spring.new(0.0, 30.0, 9.0)
var _chin := Spring.new(0.0, 160.0, 13.0)
var _sleep_in := -1.0
var _turn := 0
@onready var _head: Node3D = $Model/Gargoyle/Head
@onready var _jaw: Node3D = _head.get_node(^"Jaw")
@onready var _ember := (_head.get_node(^"EyeL") as MeshInstance3D).get_active_material(0) as StandardMaterial3D
@onready var _halo: Halo = $Halo
@onready var _light: OmniLight3D = $Light

func _ready() -> void: _head.rotation_order = EULER_ORDER_XYZ

func poke(_point: Vector3) -> void:
	if _open.target > 0.0: _growl()
	_wake(6.0)
	_turn = (_turn + 1) % looks.size()
	_look(looks[_turn])
	place.after(0.35, func() -> void: place.sfx("prop.stone", _halo.global_position, {"pitch": 0.5, "gain": 0.6}))

func startle() -> void:
	_wake(3.5)
	_look(startled)

func _look(at: Vector2) -> void:
	_pitch.target = at.x
	_yaw.target = at.y

func _growl() -> void:
	_chin.v += 13.0
	place.sfx("companion.surprise", _halo.global_position, {"pitch": 0.45, "gain": 0.7})
	place.shake(0.1)
	var mouth := _head.to_global(Vector3(0, -0.05, 0.6))
	$Breath.fire(mouth)
	$Fumes.fire(mouth)

func _wake(seconds: float) -> void:
	if _open.target == 0.0:
		place.sfx("prop.stone", _halo.global_position, {"pitch": 0.6})
		$Dust.fire()
		$Chips.fire()
	_open.target = 1.0
	_sleep_in = seconds

func _process(delta: float) -> void:
	if _sleep_in > 0.0:
		_sleep_in -= delta
		if _sleep_in <= 0.0:
			_open.target = 0.0
			_look(rest)
			place.sfx("prop.stone", _halo.global_position, {"pitch": 0.75, "gain": 0.5})
	_head.rotation = Vector3(_pitch.step(delta), _yaw.step(delta), sin(place.time * 0.9) * 0.03 * _open.x)
	var k := clampf(_open.step(delta), 0.0, 1.0)
	_ember.emission_energy_multiplier = k * (3.2 + sin(place.time * 7.0) * 0.5)
	_halo.level = k * 0.7
	_light.light_energy = k * 0.91 / PI
	_light.visible = k > 0.001
	_jaw.rotation.x = maxf(0.0, _chin.step(delta)) * 0.5
