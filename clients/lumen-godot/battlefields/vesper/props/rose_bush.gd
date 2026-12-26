# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name RoseBush
extends Prop
## A rose bush that lets go of everything at once and blooms again.

var _bare := false
var _size := Spring.new(1.0, 45.0, 6.5)
var _homes: Array[Transform3D] = []
var _roses: MultiMesh
@onready var _bush: Node3D = $Model

func _ready() -> void:
	# The roses move, so the file must stay as it is.
	var crowd := $Roses as MultiMeshInstance3D
	_roses = crowd.multimesh.duplicate() as MultiMesh
	crowd.multimesh = _roses
	for i in _roses.instance_count: _homes.append(_roses.get_instance_transform(i))

func poke(_point: Vector3) -> void:
	if not _bare: return shed()
	_bush.rotation.y += 0.05
	place.sfx("prop.petal", global_position, {"gain": 0.3})

func shed() -> void:
	if _bare: return
	_bare = true
	_size.x = 0.0
	_size.v = 0.0
	_size.target = 0.0
	place.sfx("prop.petal", global_position)
	place.after(0.08, func() -> void: place.sfx("prop.petal", global_position, {"pitch": 0.7}))
	$Petals.fire()
	$Ashes.fire()
	place.after(4.0, func() -> void:
		_bare = false
		_size.target = 1.0
		place.sfx("prop.petal", global_position, {"pitch": 1.5, "gain": 0.5}))

func _process(delta: float) -> void:
	var k := maxf(0.0001, _size.step(delta))
	for i in _homes.size():
		var grown := clampf(k * 1.6 - float(i) / _homes.size() * 0.6, 0.0, 1.0) * (1.0 + 0.02 * sin(place.time * 1.3 + i))
		_roses.set_instance_transform(i, Transform3D(_homes[i].basis * maxf(0.0001, grown), _homes[i].origin))
