# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PlaceholderCanvas
extends Node2D
## Paints polygons in order. Colors are premultiplied, so a color without alpha adds light.

class Stroke:
	var points: PackedVector2Array
	var color := Color.WHITE
	var uvs := PackedVector2Array()
	var texture: Texture2D

var strokes: Array[Stroke] = []:
	set(value):
		strokes = value
		queue_redraw()

func _draw() -> void:
	for s in strokes:
		if not Geometry2D.triangulate_polygon(s.points).is_empty(): draw_polygon(s.points, [s.color], s.uvs, s.texture)
