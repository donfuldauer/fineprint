# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name PrintText
extends RefCounted
## Measures and draws one line of type at any size, whole or not. Most print fonts are distance
## fields, so a single glyph cache serves every size and outline. Drawing a letter for the first time
## takes a millisecond, so the import settings of the fonts (Preload) hold the common ones.

const SIZE := 64
const MEASURE := 128
## Size of the letters in soft shadows. One size for all of them needs few glyphs.
const SOFT := 32

static var _widths := {}
static var _middles := {}

## Width at font size 1.
static func width(font: Font, text: String) -> float:
	var known: Dictionary = _widths.get_or_add(font, {})
	if text in known: return known[text]
	if known.size() > 4000: known.clear()
	var found := font.get_string_size(text, HORIZONTAL_ALIGNMENT_LEFT, -1, MEASURE).x / MEASURE
	known[text] = found
	return found

## Height of the middle of a digit above the baseline at font size 1.
static func digit_middle(font: Font) -> float:
	if font not in _middles:
		var server := TextServerManager.get_primary_interface()
		var rid := font.get_rids()[0]
		var shape := server.font_get_glyph_contours(rid, MEASURE, server.font_get_glyph_index(rid, MEASURE, "8".unicode_at(0), 0))
		var low := INF
		var high := -INF
		for p: Vector3 in shape.get("points", PackedVector3Array()):
			low = minf(low, p.y)
			high = maxf(high, p.y)
		_middles[font] = absf(low + high) / 2 / MEASURE
	return _middles[font]

static func draw(on: CanvasItem, font: Font, at: Vector2, text: String, size: float, color: Color, slant := Transform2D.IDENTITY) -> void:
	var drawn := _place(on, font, at, size, slant)
	on.draw_string(font, Vector2.ZERO, text, HORIZONTAL_ALIGNMENT_LEFT, -1, drawn, color, 0, 0, 0, 1)
	on.draw_set_transform_matrix(Transform2D.IDENTITY)

## `width` is that of a pen that follows the edge, as on a canvas.
static func outline(on: CanvasItem, font: Font, at: Vector2, text: String, size: float, pen: float, color: Color, slant := Transform2D.IDENTITY, soft := false) -> void:
	var drawn := _place(on, font, at, size, slant, soft)
	on.draw_string_outline(font, Vector2.ZERO, text, HORIZONTAL_ALIGNMENT_LEFT, -1, drawn, roundi(pen / size * drawn * OUTLINE), color, 0, 0, 0, 1)
	on.draw_set_transform_matrix(Transform2D.IDENTITY)

## A soft shadow, made of outlines that fade.
static func shadow(on: CanvasItem, font: Font, at: Vector2, text: String, size: float, blur: float, color: Color, slant := Transform2D.IDENTITY) -> void:
	const STEPS := 5
	for i in range(STEPS, 0, -1):
		outline(on, font, at, text, size, blur * 1.5 * i / STEPS, Color(color, color.a * SHADOW[i - 1]), slant, true)
	draw(on, font, at, text, size, Color(color, color.a * 0.5), slant)

const OUTLINE := 2.0
const SHADOW: Array[float] = [0.3, 0.22, 0.15, 0.1, 0.05]

## Moves and scales the pen. Returns the font size to draw with. Variable fonts cannot be distance fields,
## because strokes of their letters overlap, so they are drawn at the size they have on the sheet.
static func _place(on: CanvasItem, font: Font, at: Vector2, size: float, slant: Transform2D, soft := false) -> int:
	var drawn := SIZE
	var file := (font as FontVariation).base_font as FontFile
	if file != null and not file.multichannel_signed_distance_field:
		var press := on.get_viewport() as SubViewport
		var zoom := float(press.size.x) / press.size_2d_override.x if press != null and press.size_2d_override.x > 0 else 1.0
		drawn = SOFT if soft else maxi(1, roundi(size * zoom))
	on.draw_set_transform_matrix(Transform2D(0, at) * slant * Transform2D(0, Vector2.ONE * size / drawn, 0, Vector2.ZERO))
	return drawn
