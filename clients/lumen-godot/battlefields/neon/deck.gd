# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonDeck
extends Node3D
## The game table. Its shader mirrors the skyline and the lamps, and light runs through its seams.

const LAMPS := 12
const WAVES := 4
## Edge of the deck: x, z.
const OUTLINE: PackedVector2Array = [
	Vector2(2.5, -6.95), Vector2(3.1, -6.55), Vector2(8.5, -6.55), Vector2(9.9, -5.75), Vector2(9.9, -3.55), Vector2(8.85, -2.85),
	Vector2(8.85, 1.95), Vector2(9.85, 2.55), Vector2(9.85, 4.35), Vector2(8.75, 5.25), Vector2(8.75, 6.3), Vector2(7.9, 7.0),
	Vector2(-7.9, 7.0), Vector2(-8.75, 6.3), Vector2(-8.75, 5.25), Vector2(-9.85, 4.35), Vector2(-9.85, 2.55), Vector2(-8.85, 1.95),
	Vector2(-8.85, -2.85), Vector2(-9.9, -3.55), Vector2(-9.9, -5.75), Vector2(-8.5, -6.55), Vector2(-3.1, -6.55), Vector2(-2.5, -6.95),
]
## The machine bays beside it: from this x and z, this large.
const LEDGE := Rect2(8.9, -2.95, 1.55, 5.0)
const LEDGE_HEIGHT := -0.6

@export var material: ShaderMaterial
@export var power: NeonPower
@export var city: NeonCity
@export var light_left: OmniLight3D
@export var light_right: OmniLight3D

## 1 in my turn, -1 in theirs. The seams of the active side glow brighter.
var tide := 0.0
var _turn := 0.0
var _seams := 1.0
var _lamps: Array[NeonLamp] = []
var _next := 0
var _wave_at := PackedVector4Array()
var _wave_color := PackedVector3Array()
@onready var _place := Place.of(self)

## Height below a point, or -INF over the drop.
static func ground(x: float, z: float) -> float:
	if Geometry2D.is_point_in_polygon(Vector2(x, z), OUTLINE): return 0.0
	return LEDGE_HEIGHT if LEDGE.has_point(Vector2(absf(x), z)) else -INF

func _ready() -> void:
	_wave_at.resize(WAVES)
	_wave_at.fill(Vector4(0, 0, -99, 0))
	_wave_color.resize(WAVES)
	_send_waves()
	var stage := Stage.of(self)
	if stage:
		stage.quality_changed.connect(_use_quality)
		_use_quality()

func adopt_lamps(place: Node) -> void:
	_lamps.clear()
	for lamp: NeonLamp in get_tree().get_nodes_in_group(NeonLamp.GROUP):
		if place.is_ancestor_of(lamp): _lamps.append(lamp)
	if _lamps.size() > LAMPS: push_warning("The deck shows only %d lamps" % LAMPS)

## A ring of light travels over the deck. The color is linear.
func pulse(at: Vector3, color: Color, strength: float) -> void:
	_wave_at[_next] = Vector4(at.x, at.z, _place.time, strength)
	_wave_color[_next] = Vector3(color.r, color.g, color.b)
	_next = (_next + 1) % WAVES
	_send_waves()

func _process(delta: float) -> void:
	_turn = NeonKit.damp(_turn, tide, 1.6, delta)
	_seams = NeonKit.damp(_seams, 0.05, 12.0, delta) if city.is_dark else NeonKit.damp(_seams, 0.8 + city.surge * 0.9, 4.0, delta)
	material.set_shader_parameter(&"turn", _turn)
	material.set_shader_parameter(&"seam_light", _seams)
	var at := PackedVector4Array()
	var color := PackedVector3Array()
	for lamp in _lamps.slice(0, LAMPS):
		var p: Vector3 = lamp.global_position
		var c := NeonKit.light(lamp.color, lamp.gain * power.value[lamp.channel])
		at.append(Vector4(p.x, p.y, p.z, lamp.radius))
		color.append(Vector3(c.r, c.g, c.b))
	at.resize(LAMPS)
	color.resize(LAMPS)
	for i in range(_lamps.size(), LAMPS): at[i] = Vector4(0, -50, 0, 0.1)
	material.set_shader_parameter(&"lamp_at", at)
	material.set_shader_parameter(&"lamp_color", color)
	light_left.light_energy = 15.0 / PI * power.value[NeonPower.SIGN_LEFT] * (1.0 - 0.25 * _turn)
	light_right.light_energy = 13.0 / PI * power.value[NeonPower.SIGN_RIGHT] * (1.0 + 0.25 * _turn)

func _send_waves() -> void:
	material.set_shader_parameter(&"wave_at", _wave_at)
	material.set_shader_parameter(&"wave_color", _wave_color)

func _use_quality() -> void: material.set_shader_parameter(&"rain", Stage.of(self).tier != "low")
