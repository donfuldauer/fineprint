# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Forks
extends Node3D
## The row of tuning crystals. Whoever plays all five wakes the chart of the sky.

signal solved

var _heard: Dictionary[Fork, bool] = {}

func _ready() -> void:
	for fork: Fork in get_children(): fork.played.connect(_on_played.bind(fork))

func _on_played(fork: Fork) -> void:
	_heard[fork] = true
	if _heard.size() < get_child_count(): return
	_heard.clear()
	# The whole row answers as a chord, then the chart lights.
	var place := Place.of(self)
	for i in get_child_count(): place.after(0.55 + i * 0.09, (get_child(i) as Fork).strike.bind(0.7))
	place.after(1.1, solved.emit)
