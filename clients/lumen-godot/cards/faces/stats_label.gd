# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name StatsLabel
extends PrintPart
## Power and toughness, each number in its own tone, or loyalty. Centred in the control.

@export var font: Font
@export var font_size := 56.0
## Numbers that are as printed, raised and lowered or damaged.
@export var even := Color("#fffaf0")
@export var up := Color("#93ffa6")
@export var down := Color("#ff8a74")
## The even tone is the dark ink of the card's paper instead.
@export var even_in_paper_ink := false
@export var outline := Color(0, 0, 0, 0.85)
@export var blur := 0.0
@export var blur_color := Color.BLACK
@export var blur_offset := Vector2(0, 2)

var _texts := PackedStringArray(["2", "/", "2"])
var _tones := PackedColorArray([Color.WHITE, Color.WHITE, Color.WHITE])

func show_face(face: CardFace, status: CardStatus) -> void:
	visible = face.has_stats or face.loyalty >= 0
	if even_in_paper_ink: even = CardPalette.ink(CardPalette.hues(face)[0])
	if face.loyalty >= 0:
		_texts = [str(face.loyalty)]
		_tones = [even]
	else:
		_texts = [str(face.power), "/", str(face.toughness - status.damage)]
		_tones = [_tone(face.power, face.base_power), even, down if status.damage > 0 else _tone(face.toughness, face.base_toughness)]
	queue_redraw()

func _tone(now: int, printed: int) -> Color:
	return even if now == printed else up if now > printed else down

## Widths at font size 1. The slash is smaller than the numbers.
func _widths() -> PackedFloat32Array:
	var widths := PackedFloat32Array()
	for t in _texts: widths.append(PrintText.width(font, t) * (0.72 if t == "/" else 1.0))
	return widths

static func _sum(widths: PackedFloat32Array) -> float:
	var total := 0.0
	for w in widths: total += w
	return total

func printed_width() -> float:
	var total := _sum(_widths())
	return total * minf(font_size, size.x / total)

func _draw() -> void:
	var widths := _widths()
	var total := _sum(widths)
	var px := minf(font_size, size.x / total)
	var base := size.y / 2 + PrintText.digit_middle(font) * px
	# Edges first, so that no number lies under the edge of the next one.
	for layer in 3:
		var x := (size.x - total * px) / 2
		for i in _texts.size():
			var slash := _texts[i] == "/"
			var s := px * (0.72 if slash else 1.0)
			var at := Vector2(x, base - (px * 0.04 if slash else 0.0))
			var see := 0.75 if slash else 1.0
			if layer == 0 and blur > 0: PrintText.shadow(self, font, at + blur_offset, _texts[i], s, blur, Color(blur_color, blur_color.a * see))
			if layer == 1 and outline.a > 0: PrintText.outline(self, font, at, _texts[i], s, px * 0.16, Color(outline, outline.a * see))
			if layer == 2: PrintText.draw(self, font, at, _texts[i], s, Color(_tones[i], see))
			x += widths[i] * px
