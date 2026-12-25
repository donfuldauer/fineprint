# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonSigns
extends Node3D
## The three signs you can reach. When each has been touched, they agree on one picture.

signal agreed

## The picture that they agree on.
@export_range(0, 15) var secret := 5

var _touched: Dictionary[NeonSign, bool] = {}

func _ready() -> void: for item: NeonSign in get_children(): item.answered.connect(_on_answered)

func _on_answered(item: NeonSign) -> void:
	_touched[item] = true
	if _touched.size() < get_child_count(): return
	_touched.clear()
	Place.of(self).after(0.7, func() -> void:
		for other: NeonSign in get_children(): other.show_picture(secret)
		agreed.emit())
