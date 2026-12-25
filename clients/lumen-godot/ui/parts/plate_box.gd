# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name PlateBox
extends StyleBox
## A style box built from coats, so that brass, hairlines and glows stay sharp at every size.
## The theme holds one for every button, field and badge.

enum Shape { ROUND, HEX }

@export var shape := Shape.ROUND: set = _set_shape
## Corner radii (top left, top right, bottom right, bottom left). Large values make a pill.
@export var radii := Vector4(6, 6, 6, 6): set = _set_radii
## How far the points of a HEX reach in from the left and right edge.
@export var cut := 10.0: set = _set_cut
## Painted in order, from the bottom.
@export var layers: Array[PlateLayer] = []: set = _set_layers

const ARC := 7
## A blurred edge follows a Gaussian: position across the blur, and coverage there.
const SOFT: Array[Vector2] = [Vector2(-1, 1), Vector2(-.6, .89), Vector2(-.3, .73), Vector2(0, .5), Vector2(.3, .27), Vector2(.6, .11), Vector2(1, 0)]
const HARD: Array[Vector2] = [Vector2(-1, 1), Vector2(1, 0)]

func _set_shape(v: Shape) -> void: shape = v; emit_changed()
func _set_radii(v: Vector4) -> void: radii = v; emit_changed()
func _set_cut(v: float) -> void: cut = v; emit_changed()
func _set_layers(v: Array[PlateLayer]) -> void:
	layers = v
	for layer in layers:
		if layer and not layer.changed.is_connected(emit_changed): layer.changed.connect(emit_changed)
	emit_changed()

func _get_draw_rect(rect: Rect2) -> Rect2:
	var out := rect
	for layer in layers:
		if layer: out = out.merge(Rect2(rect.position + layer.offset, rect.size).grow(layer.blur - layer.inset + 1.0))
	return out

func _draw(item: RID, rect: Rect2) -> void:
	for layer in layers:
		if layer == null or layer.color.a <= 0.0: continue
		var box := Rect2(rect.position + layer.offset, rect.size)
		var half := maxf(layer.blur, 1.0) * 0.5 if layer.blur <= 0.0 else layer.blur
		var steps := SOFT if layer.blur > 0.0 else HARD
		var at: Array[Vector2] = []
		if layer.width > 0.0:
			at.append_array([Vector2(layer.inset + layer.width + 0.5, 0), Vector2(layer.inset + layer.width - 0.5, 1)])
		for s in steps:
			var d := layer.inset - s.x * half
			if layer.width > 0.0 and d > layer.inset + layer.width - 0.5: continue
			if layer.outside and not layer.offset:
				if d > 0.0: continue
				if at.is_empty(): at.append(Vector2(0, 0.5 if layer.inset >= 0.0 else 1.0))
			at.append(Vector2(d, s.y))
		if layer.outside and layer.offset: at.push_front(at[0])
		_paint(item, box, layer, at, layer.width <= 0.0 and not layer.outside, rect)

## `at` lists insets, from the innermost, with the opacity there. A shadow that is moved starts at the edge
## of the shape, `hole`, and no ring of it reaches inside.
func _paint(item: RID, box: Rect2, layer: PlateLayer, at: Array[Vector2], filled: bool, hole: Rect2) -> void:
	var points := PackedVector2Array()
	var colors := PackedColorArray()
	var uvs := PackedVector2Array()
	var indices := PackedInt32Array()
	var frame := box.grow(-layer.inset)
	if frame.size.x <= 0.0 or frame.size.y <= 0.0: return
	var count := 0
	var cut_out := layer.outside and layer.offset != Vector2.ZERO
	var edge := outline(hole, 0.0) if cut_out else PackedVector2Array()
	var mid := hole.get_center()
	for ring in at.size():
		var line := outline(box, at[ring].x)
		count = line.size()
		var tint := Color(layer.color, layer.color.a * at[ring].y)
		for i in line.size():
			var p := line[i]
			if cut_out:
				var q := edge[i]
				p = q if ring == 0 else Vector2(maxf(p.x, q.x) if q.x > mid.x else minf(p.x, q.x), maxf(p.y, q.y) if q.y > mid.y else minf(p.y, q.y))
			points.append(p)
			colors.append(tint)
			uvs.append(((p - frame.position) / frame.size).clampf(0.0, 1.0))
		if ring == 0:
			if filled: for i in range(1, count - 1): indices.append_array([0, i, i + 1])
			continue
		var a := (ring - 1) * count
		var b := ring * count
		for i in count:
			var j := (i + 1) % count
			indices.append_array([a + i, b + i, b + j, a + i, b + j, a + j])
	if indices.is_empty(): return
	RenderingServer.canvas_item_add_triangle_array(item, indices, points, colors, uvs, PackedInt32Array(), PackedFloat32Array(),
		layer.texture.get_rid() if layer.texture else RID())

## The edge of the shape, moved inward by `inset`. Always the same number of points.
func outline(box: Rect2, inset: float) -> PackedVector2Array:
	var r := box.grow(-inset)
	r.size = r.size.max(Vector2(0.01, 0.01))
	var a := r.position
	var b := r.end
	if shape == Shape.HEX:
		var c := minf(cut, r.size.x * 0.5)
		var y := (a.y + b.y) * 0.5
		return PackedVector2Array([Vector2(a.x, y), Vector2(a.x + c, a.y), Vector2(b.x - c, a.y), Vector2(b.x, y), Vector2(b.x - c, b.y), Vector2(a.x + c, b.y)])
	var out := PackedVector2Array()
	var most := minf(r.size.x, r.size.y) * 0.5
	var full := minf(box.size.x, box.size.y) * 0.5
	var corners: Array[Vector2] = [a, Vector2(b.x, a.y), b, Vector2(a.x, b.y)]
	var inward: Array[Vector2] = [Vector2(1, 1), Vector2(-1, 1), Vector2(-1, -1), Vector2(1, -1)]
	for i in 4:
		var own := minf(radii[i], full)
		var k := clampf(own - inset, 0.0, most) if own > 0.0 else 0.0
		var mid := corners[i] + inward[i] * k
		for s in ARC:
			var turn := PI + (i + s / float(ARC - 1)) * PI * 0.5
			out.append(mid + Vector2(cos(turn), sin(turn)) * k)
	return out
