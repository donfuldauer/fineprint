# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardGlyphs
extends RefCounted
## Mana gems and keyword marks. The drawings are cards/glyphs/*.svg. Symbols without a drawing of
## their own, such as numbers, become text in a grey gem.

const FOLDER := "res://cards/glyphs/"
const TEXT_GEM := """<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100"><defs>
<radialGradient id="gem" cx="0.38" cy="0.3" r="0.72"><stop offset="0" stop-color="#dfe3e8"/><stop offset="0.55" stop-color="#b9c2cd"/><stop offset="1" stop-color="#888e97"/></radialGradient>
<linearGradient id="geme" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#eef0f3"/><stop offset="0.45" stop-color="#4a5461"/><stop offset="1" stop-color="#c7ced7"/></linearGradient></defs>
<circle cx="50" cy="50" r="49" fill="url(#geme)"/><circle cx="50" cy="50" r="44" fill="url(#gem)"/><path fill="#12171e" d="%s"/></svg>"""

static var _gems := {}
## Kept, because a canvas does not hold the textures that it draws.
static var _marks := {}

## Mana gem that is `size` pixels high in 2D and stays sharp at every scale of the window. `symbol`
## is "W", "{2}", "T", "W/U", ... Unknown input is shown as text.
static func gem(symbol: String, size: float) -> Texture2D:
	var name := symbol.replace("{", "").replace("}", "").to_upper().left(4)
	var key := "%s %.1f" % [name, size]
	if key in _gems: return _gems[key]
	var file: String = FOLDER + "gem_" + {"TAP": "t"}.get(name, name.to_lower().replace("/", "")) + ".svg"
	var texture: DPITexture
	if name.is_valid_filename() or "/" in name:
		if ResourceLoader.exists(file): texture = (load(file) as DPITexture).duplicate()
	if texture == null: texture = DPITexture.create_from_string(TEXT_GEM % _outline(name if name else "?"))
	texture.base_scale = size / 100.0
	if _gems.size() > 400: _gems.clear()
	_gems[key] = texture
	return texture

## White drawing of a keyword, a card type or a mana letter. Null when there is none.
static func mark(name: String) -> Texture2D:
	if name not in _marks:
		var file := FOLDER + "mark_" + name.to_lower() + ".svg"
		if not name.is_valid_filename() or not ResourceLoader.exists(file): return null
		_marks[name] = load(file)
	return _marks[name]

## Gem with its drop shadow, centred on `at`.
static func draw(on: CanvasItem, symbol: String, at: Vector2, radius: float) -> void:
	on.draw_circle(at + Vector2(0, radius * 0.09), radius * 1.06, Color(0, 0, 0, 0.55), true, -1, true)
	var half := Vector2.ONE * radius * 50.0 / 49.0
	on.draw_texture_rect(gem(symbol, ceilf(half.x * 2)), Rect2(at - half, half * 2), false)

## Text in the middle of a 100 x 100 box as an SVG path.
static func _outline(text: String) -> String:
	var font := (preload("res://ui/fonts/print/ui_extrabold.tres") as Font).get_rids()[0]
	var server := TextServerManager.get_primary_interface()
	var size := 34 if text.length() > 2 else 54 if text.length() > 1 else 68
	var path := ""
	var x := 0.0
	var box := Rect2()
	for letter in text:
		var glyph := server.font_get_glyph_index(font, size, letter.unicode_at(0), 0)
		var shape := server.font_get_glyph_contours(font, size, glyph)
		var points: PackedVector3Array = shape.get("points", PackedVector3Array())
		var from := 0
		for last: int in shape.get("contours", PackedInt32Array()):
			var n := last - from + 1
			for i in n + 1:
				var p := points[from + i % n]
				var at := Vector2(x + p.x, p.y)
				box = box.expand(at) if path else Rect2(at, Vector2.ZERO)
				if i == 0: path += "M%.2f %.2f" % [at.x, at.y]
				elif p.z == TextServer.CONTOUR_CURVE_TAG_ON: path += "L%.2f %.2f" % [at.x, at.y]
				else:
					# Two control points in a row have a point of the curve halfway between them.
					var next := points[from + (i + 1) % n]
					var end := Vector2(x + next.x, next.y)
					path += "Q%.2f %.2f %.2f %.2f" % ([at.x, at.y] + ([end.x, end.y] if next.z == TextServer.CONTOUR_CURVE_TAG_ON else [(at.x + end.x) / 2, (at.y + end.y) / 2]))
			path += "Z"
			from = last + 1
		x += server.font_get_glyph_advance(font, size, glyph).x
	return "%s\" transform=\"translate(%.2f %.2f)" % [path, 50 - box.get_center().x, 50 - box.get_center().y]
