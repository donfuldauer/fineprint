# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Runes
extends Node3D
## Five runes on the left bank. Waking them all wakes the sun disc.

signal solved

## How long a rune stays lit while the others sleep.
@export var patience := 16.0

var _solved := false
@onready var _place := Place.of(self)
@onready var _runes: Array[Rune] = [$Rune0, $Rune1, $Rune2, $Rune3, $Rune4]

func _ready() -> void:
	for rune in _runes: rune.poked.connect(_on_poked)

func _process(delta: float) -> void:
	if _solved: return
	for rune in _runes:
		if rune.left > 0.0:
			rune.left -= delta
			if rune.left <= 0.0: rune.sleep()

## A new turn runs a shimmer over the sleeping ones.
func flicker() -> void:
	for i in 5: if _runes[i].left < 0.0: _place.after(i * 0.08, _runes[i].glimmer.bind(0.8, 0.8))

func _on_poked(rune: Rune) -> void:
	if _solved: return rune.wake()
	rune.left = patience
	rune.wake()
	# A lit rune nudges its neighbors, which hints at the pattern.
	var i := _runes.find(rune)
	for n: int in [i - 1, i + 1]:
		if n >= 0 and n < 5 and _runes[n].left < 0.0: _place.after(0.22, _runes[n].glimmer.bind(0.7, 0.5))
	if _runes.all(func(r: Rune) -> bool: return r.left > 0.0):
		_solved = true
		_place.after(0.7, _celebrate)

func _celebrate() -> void:
	for i in 5: _place.after(i * 0.13, func() -> void:
		_runes[i].wake()
		_place.sfx("prop.crystal", _runes[i].global_position, {"pitch": 1.0 + i * 0.125, "gain": 0.8}))
	_place.after(0.8, solved.emit)
	_place.after(12.0, func() -> void: for rune in _runes: rune.sleep())
	_place.after(14.0, func() -> void: _solved = false)
