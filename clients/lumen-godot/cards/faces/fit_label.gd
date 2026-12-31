# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name FitLabel
extends PrintPart
## One line that shrinks, and then is cut, to fit. The baseline is the lower edge of the control.

@export_enum("name", "type_line") var field := "name"
@export var font: Font
@export var font_size := 37.0
@export var smallest := 18.0
@export var color := Color.WHITE
## The color is the ink of the card's paper instead.
@export var in_paper_ink := false
@export var uppercase := false
@export var centered := false
## Lean and rise of the line, as in a comic.
@export var slant := Vector2.ZERO
@export_group("Edge")
## Width of the pen that draws the outline.
@export var pen := 0.0
@export var pen_color := Color.BLACK
@export var blur := 0.0
@export var blur_color := Color(0, 0, 0, 0.9)
@export var blur_offset := Vector2(0, 1.4)
## The shadow takes the color of the card's mana.
@export var blur_in_mana := false
@export_group("Cost")
## The line keeps clear of these gems.
@export var cost: CostRow
@export var cost_gap := 0.0

var _text := "Card name"

func show_face(face: CardFace, _status: CardStatus) -> void:
	var lines := RegEx.create_from_string("\\s+")
	# A card with two sides has room for the name of its front only.
	_text = lines.sub(DeckCatalog.front_name(face.name) if field == "name" else String(face.get(field)), " ", true).left(120)
	if uppercase: _text = _text.to_upper()
	if in_paper_ink: color = CardPalette.ink(CardPalette.hues(face)[0])
	if blur_in_mana: blur_color = Color(CardPalette.shared().mana[CardPalette.hues(face)[0]], blur_color.a)
	queue_redraw()

func text() -> String:
	return _text

## Room for the line, from x to y.
func span() -> Vector2:
	var room := Vector2(0, size.x)
	if cost != null and cost.count() > 0:
		var edge := cost.position.x + cost.edge() - position.x
		if cost.right_aligned: room.y = minf(room.y, edge - cost_gap)
		else: room.x = maxf(room.x, edge + cost_gap)
	return room

## The text as it is printed, and its size.
func fit(line: String, room: float) -> Array:
	var px := font_size
	var full := PrintText.width(font, line)
	if full * px > room: px = maxf(smallest, room / full)
	while line.length() > 2 and PrintText.width(font, line) * px > room + 0.5:
		line = line.trim_suffix("…").left(-1) + "…"
	return [line, px]

func _draw() -> void:
	if font == null: return
	var room := span()
	var fitted := fit(_text, room.y - room.x)
	var line: String = fitted[0]
	var px: float = fitted[1]
	var at := Vector2(room.x, size.y)
	if centered: at.x += (room.y - room.x - PrintText.width(font, line) * px) / 2
	var lean := Transform2D(Vector2(1, slant.y), Vector2(slant.x, 1), Vector2.ZERO)
	if blur > 0: PrintText.shadow(self, font, at + blur_offset, line, px, blur, blur_color, lean)
	if pen > 0: PrintText.outline(self, font, at, line, px, pen, pen_color, lean)
	PrintText.draw(self, font, at, line, px, color, lean)
