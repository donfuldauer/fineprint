# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name HueMarks
extends PrintPart
## Mana symbols of the card's colors, centred in the control: the gem of a land, or the marks that
## are pressed into an empty rules box.

enum Look { GEM, METAL_MARK, INK_MARK }

@export var look := Look.GEM
@export var radius := 20.0
@export var spacing := 130.0
@export var only_first := true
@export var ink := Color("#2a1c18")
## The ink is that of the card's paper.
@export var in_paper_ink := false
## Shown only when there is nothing to read.
@export var only_without_text := false
## Takes the color of the mana.
@export var glow: CanvasItem

var _hues := PackedStringArray(["C"])

func show_face(face: CardFace, _status: CardStatus) -> void:
	_hues = CardPalette.hues(face)
	if only_first: _hues = _hues.slice(0, 1)
	if in_paper_ink: ink = CardPalette.ink(_hues[0])
	if only_without_text: visible = face.text.strip_edges().is_empty() and face.flavor.is_empty()
	if glow != null: glow.modulate = Color(CardPalette.shared().mana[_hues[0]], glow.modulate.a)
	queue_redraw()

func _draw() -> void:
	for i in _hues.size():
		var letter := CardPalette.glyph_letter(_hues[i])
		var at := size / 2 + Vector2((i - (_hues.size() - 1) / 2.0) * spacing, 0)
		if look == Look.GEM:
			CardGlyphs.draw(self, letter, at, radius)
			continue
		var tone := CardPalette.shared().metal[_hues[i]] if look == Look.METAL_MARK else ink
		draw_texture_rect(CardGlyphs.mark(letter), Rect2(at - Vector2.ONE * radius, Vector2.ONE * radius * 2), false, tone)
