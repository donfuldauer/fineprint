# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Bloom
extends Prop
## A bud as big as a shield. It bursts, then grows back.

const GOLDEN_ANGLE := 2.39996

## How far the petals open at rest.
@export var rest := 0.72

var _bare := false
@onready var _open := Spring.new(rest, 55.0, 7.0)
@onready var _size := Spring.new(1.0, 60.0, 8.0)
@onready var _petals: MultiMesh = ($Petals as MultiMeshInstance3D).multimesh

func poke(_point: Vector3) -> void:
	if _bare:
		_open.v += 3.0
		$Shimmer.fire()
		return
	_open.target = 0.05
	place.sfx("prop.petal", global_position, {"pitch": 1.3, "gain": 0.5})
	place.after(0.28, _burst)

func flutter() -> void: _open.v += 1.6

func _burst() -> void:
	_bare = true
	_size.x = 0.0
	_size.v = 0.0
	_size.target = 0.0
	place.sfx("prop.petal", global_position)
	$Spray.fire()
	$Pollen.fire()
	await get_tree().create_timer(3.2, false).timeout
	_bare = false
	_open.x = 0.0
	_open.target = 0.0
	_size.target = 1.0
	await get_tree().create_timer(1.5, false).timeout
	_open.target = rest
	place.sfx("prop.petal", global_position, {"pitch": 1.4, "gain": 0.5})

func _process(delta: float) -> void:
	var k := _open.step(delta) + 0.03 * sin(place.time * 0.8) + place.gust * 0.1
	var size := maxf(0.0001, _size.step(delta))
	var sway := sin(place.time * 0.7) * 0.04
	for i in _petals.instance_count:
		var layer := float(i) / _petals.instance_count
		var yaw := i * GOLDEN_ANGLE + sway
		var pitch := PI / 2.0 * (0.98 - k * (1.02 - layer * 0.78))
		var turn := Basis.from_euler(Vector3(pitch - PI / 2.0, yaw + PI, 0.0)).scaled_local(Vector3.ONE * size * (1.02 - layer * 0.42))
		_petals.set_instance_transform(i, Transform3D(turn, Vector3(sin(yaw) * 0.09 * size, 0.02, cos(yaw) * 0.09 * size)))
