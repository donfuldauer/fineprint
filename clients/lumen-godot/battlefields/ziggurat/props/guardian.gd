# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Guardian
extends Prop
## A stone head that wakes, looks about and dozes off. The animation "awake" moves its gaze.

@export_range(-1, 1) var gaze := 0.0 ## Where the eyes look, sideways, in radians.
@export_range(0, 1) var blink := 0.0

var _open := Spring.new(0.0, 90.0, 13.0)
var _chin := Spring.new(0.0, 220.0, 15.0)
var _sleep_in := -1.0
@onready var _head: Node3D = $Model/Idol
@onready var _jaw: Node3D = _head.get_node(^"Chin")
@onready var _balls: Array[Node3D] = [_head.get_node(^"SocketL/BallL"), _head.get_node(^"SocketR/BallR")]
@onready var _upper: Array[Node3D] = [_head.get_node(^"SocketL/LidUpperL"), _head.get_node(^"SocketR/LidUpperR")]
@onready var _lower: Array[Node3D] = [_head.get_node(^"SocketL/LidLowerL"), _head.get_node(^"SocketR/LidLowerR")]
@onready var _eyes := (_head.get_node(^"SocketL/BallL/EyeL") as MeshInstance3D).get_active_material(0) as ShaderMaterial
@onready var _light: OmniLight3D = $Light
@onready var _halo: Halo = $Halo

func poke(_point: Vector3) -> void:
	if not _open.target: return wake(7.0)
	# Already awake: it grumbles and coughs out moths of light.
	_chin.v += 9.0
	place.sfx("prop.stone", _head.global_position, {"pitch": 0.42})
	place.shake(0.12)
	$Moths.fire()
	_sleep_in = 7.0

func wake(seconds: float) -> void:
	if not _open.target:
		place.sfx("prop.stone", _head.global_position, {"pitch": 0.55, "gain": 1.1})
		place.sfx("prop.crystal", _head.global_position, {"pitch": 0.6, "gain": 0.7, "delay": 0.25})
		$Dust.fire()
		$Chips.fire()
	_open.target = 1.0
	_sleep_in = seconds

func startle() -> void:
	if _open.target: _sleep_in = maxf(_sleep_in, 3.0)
	else: wake(3.0)

func _process(delta: float) -> void:
	if _sleep_in > 0.0:
		_sleep_in -= delta
		if _sleep_in <= 0.0:
			_open.target = 0.0
			place.sfx("prop.stone", _head.global_position, {"pitch": 0.7, "gain": 0.5})
	var k := clampf(_open.step(delta), 0.0, 1.0)
	var shut := blink * 0.6 * _open.target
	for ball in _balls: ball.rotation = Vector3(0.12, gaze * k, 0.0)
	for lid in _upper: lid.rotation.x = 1.3 - maxf(0.0, k - shut) * 1.75
	for lid in _lower: lid.rotation.x = PI - 0.27 + (k - shut) * 0.75
	_eyes.set_shader_parameter(&"power", k * (1.25 + 0.3 * sin(place.time * 3.0) + place.surge * 2.0))
	_halo.level = k * 0.9
	_light.light_energy = k * 9.0 / PI
	_light.visible = k > 0.001
	_jaw.position.y = -_chin.step(delta) * 0.12
