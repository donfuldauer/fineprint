# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxBrush
extends RefCounted
## How a ribbon is drawn.

enum Style { ENERGY, FIRE, SHADE, WATER, VINE, GLYPH }

var style := Style.ENERGY
var color: Color
## Second color: tail, rim or fissures.
var tint: Color
var width: float
## Width at the end of the line.
var end: float
var alpha := 1.0
## Alpha at the start of the line, below zero for the same.
var start_alpha := -1.0
var seed := 0.0

func _init(kind: Style, main: Color, from_width: float, to_width := from_width, second := main) -> void:
	style = kind
	color = main
	width = from_width
	end = to_width
	tint = second
func faded(a: float) -> VfxBrush:
	alpha = a
	return self
func rooted(start := 0.0) -> VfxBrush:
	start_alpha = start
	return self
func seeded(value: float) -> VfxBrush:
	seed = value
	return self
