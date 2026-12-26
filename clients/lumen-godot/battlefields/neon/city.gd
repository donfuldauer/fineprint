# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonCity
extends Node3D
## The skyline: towers, signs, streets, traffic and a giant fish of light. It flares, hurries and fails with the match.

## Materials whose shader includes haze.gdshaderinc.
@export var materials: Array[ShaderMaterial] = []

## Brightness of clouds and haze. Fades by itself.
var surge := 0.0
var is_dark := false
## After a defeat the haze stays red, after a victory it stays bright.
var mourning := false
var rejoicing := false
var _dark := 0.0
var _warm := 0.0
var _haze := 0.0
var _speed := 1.0
var _hurry := 0.0
var _travelled := 0.0
@onready var _place := Place.of(self)
@onready var _lanes := ($Traffic as Drift).process_material as ShaderMaterial
@onready var _giant: Node3D = $GiantFish
@onready var _signs := ($Signs as MultiMeshInstance3D).multimesh

func flare(amount: float) -> void: surge = maxf(surge, amount)
func hurry(amount: float) -> void: _hurry += amount
## Turns the haze red, or back.
func embarrass(amount: float) -> void: _warm = clampf(_warm + amount, -1.0, 1.0)

## Another picture on one of the signs. The first three are those at the deck.
func show_picture(index: int, picture: int) -> void:
	var look := _signs.get_instance_custom_data(index)
	look.b = picture
	_signs.set_instance_custom_data(index, look)

func _ready() -> void:
	# The pictures change, and the resource stays as it is.
	_signs = _signs.duplicate() as MultiMesh
	($Signs as MultiMeshInstance3D).multimesh = _signs

func _process(delta: float) -> void:
	_hurry = NeonKit.damp(_hurry, 0.0, 1.4, delta)
	_speed = NeonKit.damp(_speed, 1.0 + _hurry, 3.0, delta)
	_travelled += delta * _speed
	_lanes.set_shader_parameter(&"travelled", _travelled)
	surge = NeonKit.damp(surge, 0.35 if rejoicing else 0.0, 1.7, delta)
	_dark = NeonKit.damp(_dark, 0.94 if is_dark else 0.04, 9.0 if is_dark else 1.6, delta)
	_warm = NeonKit.damp(_warm, 0.8 if mourning else 0.0, 0.25, delta)
	_haze = NeonKit.damp(_haze, maxf(0.0, _warm), 2.0, delta)
	for material in materials:
		material.set_shader_parameter(&"surge", surge)
		material.set_shader_parameter(&"warm", _haze)
		material.set_shader_parameter(&"dark", _dark)
	var g := _place.time * 0.045 + 0.9
	_giant.position = Vector3(cos(g) * 40.0, 9.0 + sin(_place.time * 0.2) * 1.5, -66.0 + sin(g) * 22.0)
	_giant.rotation.y = -g - PI / 2.0
