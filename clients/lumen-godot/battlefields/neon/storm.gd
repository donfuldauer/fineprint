# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonStorm
extends Node3D
## Rain, and lightning far behind the towers.

const FLICKER: PackedFloat32Array = [1.0, 0.15, 0.8, 0.4, 0.2, 0.0]

@export var power: NeonPower
@export var city: NeonCity
## Seconds until the first distant flash, and between two of them.
@export var first := 14.0
@export var pause := Vector2(22, 40)

var _next := 0.0
var _random := RandomNumberGenerator.new()
@onready var _place := Place.of(self)
@onready var _bolt: MeshInstance3D = $Bolt
@onready var _rain: Drift = $Rain

func _ready() -> void:
	_random.seed = 5
	_next = first

func _process(_delta: float) -> void:
	_rain.visible = not NeonKit.is_calm(self)
	if _place.time < _next or NeonKit.is_calm(self): return
	_next = _place.time + _random.randf_range(pause.x, pause.y)
	strike(0.35)

func strike(force: float) -> void:
	if NeonKit.is_calm(self): force *= 0.2
	_bolt.position.x = _random.randf_range(-22.0, 22.0)
	(_bolt.material_override as ShaderMaterial).set_shader_parameter(&"shape", _random.randf() * 100.0)
	for i in FLICKER.size(): _place.after(i * 0.05, _flicker.bind(FLICKER[i] * force))
	_place.flash(0.35 * force, Color(0.6, 0.75, 1.0))

func _flicker(force: float) -> void:
	_bolt.visible = force > 0.0
	(_bolt.material_override as ShaderMaterial).set_shader_parameter(&"force", force)
	power.value[NeonPower.LIGHTNING] = force * 2.2
	city.flare(force * 0.8)
