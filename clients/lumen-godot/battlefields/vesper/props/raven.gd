# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Raven
extends Prop
## A raven with opinions. It leaves in a huff along the path "Flight" and always returns.

## Seconds of a round.
@export var round_time := 5.6

var _flying := 0.0
var _look := 0.0
var _look_to := 0.0
var _next := 0.0
var _hop := 0.0
@onready var _bird: Node3D = $Bird
@onready var _perch := _bird.position
@onready var _facing := _bird.rotation
@onready var _flight: Curve3D = ($Flight as Path3D).curve
@onready var _neck: Node3D = $Bird/Model/Raven/Neck
@onready var _folded: Node3D = $Bird/Model/Raven/Folded
@onready var _wings: Array[Node3D] = [$Bird/Model/Raven/WingL, $Bird/Model/Raven/WingR]

func _ready() -> void: _spread(false)

func poke(_point: Vector3) -> void: fly()

func fly() -> void:
	if _flying > 0.0: return
	_flying = 0.0001
	_spread(true)
	place.sfx("companion.surprise", _perch, {"pitch": 0.55})
	place.after(0.1, func() -> void: place.sfx("prop.petal", _perch, {"pitch": 0.8}))
	$Feathers.fire()

func _process(delta: float) -> void:
	if _flying > 0.0: _fly_on(delta)
	else: _sit(delta)

func _fly_on(delta: float) -> void:
	_flying += delta / round_time
	if _flying >= 1.0:
		_flying = 0.0
		_hop = 0.5
		_bird.position = _perch
		_bird.rotation = _facing
		_spread(false)
		place.sfx("companion.chirp", _perch, {"pitch": 0.5, "gain": 0.5})
		return
	# Leaves and lands slowly.
	var k := pow(_flying, 1.25) * 1.19 if _flying < 0.5 else 1.0 - pow(1.0 - _flying, 1.25) * 1.19
	var length := _flight.get_baked_length()
	var at := _flight.sample_baked(clampf(k, 0.0, 1.0) * length)
	var way := _flight.sample_baked(clampf(k + 0.012, 0.0, 1.0) * length) - at
	_bird.position = at
	if way.length_squared() > 1e-6:
		_bird.rotation = Vector3(-atan2(way.y, Vector2(way.x, way.z).length()) * 0.8, atan2(way.x, way.z), sin(_flying * 9.0) * 0.3)
	var gliding := 0.15 if sin(_flying * 14.0) > 0.55 else 1.0
	var flap := sin(place.time * 17.0) * 0.85 * gliding + 0.18
	_wings[0].rotation.z = -flap
	_wings[1].rotation.z = flap

func _sit(delta: float) -> void:
	var time := place.time
	if time > _next:
		_next = time + 0.6 + absf(sin(time * 5.3)) * 1.9
		_look_to = sin(time * 12.7)
		if sin(time * 3.3) > 0.75: _hop = 0.28
	_look += (_look_to - _look) * minf(1.0, delta * 14.0)
	_hop = maxf(0.0, _hop - delta)
	_neck.rotation = Vector3(sin(time * 1.3) * 0.08, _look, _look * 0.2)
	_bird.position.y = _perch.y + absf(sin(_hop * 11.0)) * 0.05
	_folded.rotation.z = sin(time * 30.0) * 0.05 if _hop > 0.0 else 0.0

func _spread(open: bool) -> void:
	_folded.visible = not open
	for wing in _wings: wing.visible = open
