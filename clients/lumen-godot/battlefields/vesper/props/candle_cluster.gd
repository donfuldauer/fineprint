# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CandleCluster
extends Prop
## A few candles on an iron plate. Every flame lights, flares and goes out on its own.

const CALM := Color(1.0, 0.86, 0.70)
const COLD := Color(0.35, 0.8, 1.6)

@export var warm_halo := Color(0.34, 0.145, 0.04)
@export var cold_halo := Color(0.08, 0.30, 0.62)
## Intensity of the lamp above a calm cluster.
@export var light := 4.54

var out := false
## Mean of the flames, 1 is calm.
var brightness := 1.0

var _lit := PackedFloat32Array()
var _flames: Array[Flame] = []
@onready var _candles: Candles = get_parent()
@onready var _halo: Flame = $Halo
@onready var _lamp: OmniLight3D = $Lamp

func _ready() -> void:
	for node in $Flames.get_children(): _flames.append(node as Flame)
	_lit.resize(_flames.size())
	_lit.fill(1.0)

func poke(_point: Vector3) -> void: _candles.touch(self)

## Goes out, flame by flame, and lights again after some seconds.
func snuff(hold: float) -> void:
	out = true
	for i in _flames.size():
		place.after(i * 0.05, func() -> void:
			_lit[i] = 0.0
			$Smoke.fire(_flames[i].global_position))
	place.after(hold, func() -> void: if not _candles.vigil: relight())

func relight() -> void:
	if not out: return
	out = false
	for i in _flames.size():
		place.after(i * 0.11, func() -> void:
			_lit[i] = 1.9
			$Sparks.fire(_flames[i].global_position)
			if i == 0: place.sfx("prop.lantern", _flames[0].global_position, {"pitch": 1.4, "gain": 0.5}))

## The flames return in a cold color.
func haunt() -> void:
	out = false
	_halo.color = cold_halo
	_color_flames(COLD, 0.08, 2.2)

func calm() -> void:
	_halo.color = warm_halo
	_color_flames(CALM, 0.1, 1.7)

func flare(strength: float) -> void:
	for i in _lit.size(): if _lit[i] > 0.0: _lit[i] = strength

func _color_flames(color: Color, step: float, strength: float) -> void:
	for i in _flames.size():
		place.after(i * step, func() -> void:
			_lit[i] = strength
			_flames[i].color = color)

func _process(delta: float) -> void:
	var sum := 0.0
	var duck := minf(0.55, place.gust * 0.35)
	for i in _flames.size():
		# Flares relax to a steady flame. A gust makes everything duck.
		if _lit[i] > 0.0: _lit[i] += (1.0 - _lit[i]) * minf(1.0, delta * 2.6)
		sum += _flames[i].burn(_lit[i] * (1.0 - duck * (0.6 + 0.4 * sin(place.time * 23.0 + _flames[i].size * 900.0))) * (1.0 + place.surge * 0.5), place.time)
	brightness = sum / _flames.size()
	_halo.burn(brightness, place.time)
	_lamp.light_color = Candles.WARM.lerp(Candles.GHOST, _candles.cold).linear_to_srgb()
	_lamp.light_energy = brightness * light / PI
	_lamp.visible = brightness > 0.002
