# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name BlackHole
extends Prop
## A black hole in three claws. Motes spiral in and stretch before they vanish.

const GONE := Transform3D(Vector3.ZERO, Vector3.ZERO, Vector3.ZERO, Vector3.ZERO)

## Seconds between two motes when nobody touches it.
@export var trickle := 1.7

class Mote:
	var away := 0.0
	var around := 0.0
	var tilt := 0.0
	var size := 0.0

var _feed := 0.0
var _wait := 0.0
var _next := 0
var _motes: Array[Mote] = []
var _random := RandomNumberGenerator.new()
@onready var _disk: Node3D = $Disk
@onready var _look := ($Disk as MeshInstance3D).material_override as ShaderMaterial
@onready var _swarm: MultiMesh = ($Motes as MultiMeshInstance3D).multimesh.duplicate()

func _ready() -> void:
	_random.seed = 12
	($Motes as MultiMeshInstance3D).multimesh = _swarm
	for i in _swarm.instance_count:
		_motes.append(Mote.new())
		_swarm.set_instance_transform(i, GONE)

func poke(_point: Vector3) -> void:
	place.sfx("prop.crystal", global_position, {"pan": 0.65, "pitch": 0.4})
	place.sfx("exile", global_position, {"pan": 0.65, "pitch": 1.4, "gain": 0.35})
	_toss(16, 1.5)
	_feed = minf(2.2, _feed + 1.3)
	var meridian := place as Meridian
	meridian.power[Meridian.Power.HOLE] = 1.35
	meridian.table.pulse(global_position * Vector3(0.88, 0, 1), Meridian.VIOLET, 1.0)

func _toss(count: int, far: float) -> void:
	for k in count:
		var mote := _motes[_next % _motes.size()]
		_next += 1
		mote.away = _random.randf_range(far * 0.7, far)
		mote.around = _random.randf() * TAU
		mote.tilt = _random.randf_range(-0.5, 0.5)
		mote.size = _random.randf_range(0.05, 0.12)

func _process(delta: float) -> void:
	_feed = Meridian.damp(_feed, 0.0, 1.1, delta)
	_disk.position.y = sin(place.time * 0.7) * 0.03
	_wait -= delta
	if _wait < 0.0:
		_wait = trickle
		_toss(1, 1.0)
	for i in _motes.size(): if _motes[i].away > 0.0: _swarm.set_instance_transform(i, _fall(_motes[i], delta))
	_look.set_shader_parameter(&"feed", _feed)
	_look.set_shader_parameter(&"power", (place as Meridian).power[Meridian.Power.HOLE])

## Swallows whatever comes too close.
func _fall(mote: Mote, delta: float) -> Transform3D:
	mote.away -= delta * (0.16 + 0.22 / maxf(0.12, mote.away))
	mote.around += delta * 1.3 / pow(maxf(0.1, mote.away), 1.1)
	if mote.away < 0.2:
		mote.away = 0.0
		_feed = minf(2.2, _feed + 0.12)
		return GONE
	var at := Vector3(cos(mote.around), sin(mote.around + mote.tilt) * 0.35 * (1.0 + mote.tilt), sin(mote.around)) * mote.away
	var pull := minf(3.0, 0.5 / mote.away)
	var size := mote.size * minf(1.0, (mote.away - 0.18) * 6.0)
	var thin := size / sqrt(pull + 1.0)
	var turn := Quaternion(Vector3.UP, Vector3(-sin(mote.around), 0, cos(mote.around)))
	return Transform3D(Basis(turn).scaled_local(Vector3(thin, size * (1.2 + pull), thin)), at)
