# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Urn
extends Prop
## A painted urn on the pier. It shatters for real and puts itself back together.

const SEED := 17

var _broken := false
var _flying := false
var _random := RandomNumberGenerator.new()
var _shards: Array[Tumbler] = []
var _homes: Array[Vector3] = []
var _wet: Dictionary[int, bool] = {}
@onready var _whole: Node3D = $Model/Whole
var _water: Water:
	get: return (place as Ziggurat).water

func _ready() -> void:
	_random.seed = SEED
	for i in 15:
		var shard := get_node("Model/Shard%d" % i) as Node3D
		_homes.append(shard.position)
		_shards.append(Tumbler.new(shard, 0.07, 0.45))
	_show_shards(false)

func poke(_point: Vector3) -> void: if not _broken: _shatter()

func rattle() -> void: if not _broken: ($Motion as AnimationPlayer).play(&"wobble")

func _shatter() -> void:
	_broken = true
	_flying = true
	_wet.clear()
	_show_shards(true)
	place.sfx("prop.crystal", global_position, {"pitch": 0.55})
	place.sfx("prop.stone", global_position, {"pitch": 1.5, "gain": 0.7})
	for i in 15:
		var piece := _shards[i].node
		piece.transform = Transform3D(Basis.IDENTITY, _homes[i])
		var out := (_homes[i] * Vector3(1, 0, 1)).normalized() * _random.randf_range(1.0, 2.4)
		out.y = _random.randf_range(1.4, 3.6)
		_shards[i].launch(out + Vector3(-0.2, 0, 0.4), Vector3(_random.randf_range(-9, 9), _random.randf_range(-7, 7), _random.randf_range(-9, 9)))
	# It was full of seeds and light.
	$Seeds.fire()
	$Crumbs.fire()
	$Dust.fire()
	place.after(4.2, _reform)

func _reform() -> void:
	_flying = false
	place.sfx("prop.crystal", global_position, {"pitch": 1.25, "gain": 0.6})
	$Gather.fire()
	var from: Array[Transform3D] = []
	for shard in _shards: from.append(shard.node.transform)
	place.glide(1.15, func(k: float) -> void:
		for i in 15:
			var t := ease(clampf(k * 1.5 - i / 15.0 * 0.5, 0.0, 1.0), -3.0)
			var at := from[i].origin.lerp(_homes[i], t) + Vector3(0, sin(t * PI) * 0.8, 0)
			_shards[i].node.transform = Transform3D(Basis(from[i].basis.get_rotation_quaternion().slerp(Quaternion.IDENTITY, t)), at)
	).finished.connect(_restore)

func _restore() -> void:
	_show_shards(false)
	_broken = false
	rattle()
	place.sfx("prop.stone", global_position, {"pitch": 1.3, "gain": 0.5})
	$Mended.fire()

func _process(delta: float) -> void:
	if not _flying: return
	for i in 15:
		var piece := _shards[i].node
		var hit := _shards[i].step(delta, _ground)
		var at := piece.global_position
		if at.y < _water.height and not _wet.has(i):
			_wet[i] = true
			_water.ripple(at.x, at.z, 0.6)
			$Drops.fire(Vector3(at.x, _water.height + 0.03, at.z))
			if _wet.size() < 4: place.sfx("prop.water", global_position, {"gain": 0.4, "pitch": 1.3})
			_shards[i].v *= 0.35
		elif hit > 1.2 and i % 4 == 0: place.sfx("prop.stone", global_position, {"gain": 0.25, "pitch": 1.8})

## Pier, rim of the table, table, far bank or the bed of the channel, relative to the urn.
func _ground(x: float, z: float) -> float:
	if absf(x) < 0.5 and absf(z) < 0.5: return 0.0
	var side := x + position.x
	if side < 9.24: return (0.24 if side > 8.6 else 0.0) - position.y
	return (-0.1 if side > 11.0 else _water.height - 0.45) - position.y

func _show_shards(broken: bool) -> void:
	_whole.visible = not broken
	for shard in _shards: shard.node.visible = broken
