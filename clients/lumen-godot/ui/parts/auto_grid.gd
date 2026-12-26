# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name AutoGrid
extends Container
## Equal columns, as many as fit, like a CSS grid with auto-fit or auto-fill.

@export var least_width := 160.0: set = _set_least
@export var gap := Vector2(16, 16): set = _set_gap
## Exact number of columns, or 0 to fit as many as there is room for.
@export var columns := 0: set = _set_columns
## Keeps the size of a cell when a row is not full, instead of stretching the cells.
@export var fill := false: set = _set_fill

var _height := 0.0

func _set_least(v: float) -> void: least_width = v; queue_sort()
func _set_gap(v: Vector2) -> void: gap = v; queue_sort()
func _set_columns(v: int) -> void: columns = v; queue_sort()
func _set_fill(v: bool) -> void: fill = v; queue_sort()

func shown() -> Array[Control]:
	var out: Array[Control] = []
	for c in get_children():
		if c is Control and (c as Control).visible and not (c as Control).top_level: out.append(c)
	return out

func _notification(what: int) -> void:
	if what == NOTIFICATION_SORT_CHILDREN: _sort()

func _sort() -> void:
	var cells := shown()
	if cells.is_empty() or size.x <= 0: return _grow(0.0)
	var n := columns
	if n <= 0:
		n = maxi(1, floori((size.x + gap.x) / (least_width + gap.x)))
		if not fill: n = mini(n, cells.size())
	# Whole pixels, so that a cell that asks for its rounded size settles at once.
	var width := floorf((size.x - gap.x * (n - 1)) / n)
	var y := 0.0
	for start in range(0, cells.size(), n):
		var row := cells.slice(start, start + n)
		var height := 0.0
		for c: Control in row:
			if c.size.x != width: c.size.x = width
			height = maxf(height, c.get_combined_minimum_size().y)
		for i in row.size(): fit_child_in_rect(row[i], Rect2(i * (width + gap.x), y, width, height))
		y += height + gap.y
	_grow(y - gap.y)

func _grow(height: float) -> void:
	if is_equal_approx(height, _height): return
	_height = height
	update_minimum_size()

func _get_minimum_size() -> Vector2:
	var widest := 0.0
	for c in shown(): widest = maxf(widest, c.get_combined_minimum_size().x)
	return Vector2(widest * columns + gap.x * maxi(columns - 1, 0) if columns > 0 else widest, _height)
