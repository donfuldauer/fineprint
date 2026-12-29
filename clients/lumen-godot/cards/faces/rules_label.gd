# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name RulesLabel
extends PrintPart
## Rules text and flavor in a box, at the largest size that fits. Flavor is dropped when it would push
## the rules below a comfortable size. On cards with a plaque, lines that reach below `notch_from` are
## only `notch_width` wide, so that text flows around it.

enum Rule { ORNAMENT, DOTS, LINE }

const KEYWORDS := "(?i)\\b(flying|deathtouch|lifelink|indestructible|hexproof|shroud|first strike|double strike|trample|haste|vigilance|menace|reach|defender|ward|flash|prowess|enters|tap)\\b"

## Texts that would leave the box at `smallest` go down to this size.
const TINY := 9.0
## Characters that a card prints at most. The detail view shows all of them.
const MOST := 1600

@export var font: Font
@export var font_strong: Font
@export var font_italic: Font
@export var font_strong_italic: Font
@export var largest := 38.0
@export var smallest := 17.0
@export var leading := 1.2
@export var centered := true
@export_group("Color")
@export var color := Color.WHITE
## Keywords take a color of this table, mixed with `strong_with`. Pale hues need more of it.
@export_enum("mana", "metal", "paper_dark") var strong_from := "metal"
@export var strong_with := Color.WHITE
@export var strong_amount := 0.35
@export var strong_amount_pale := 0.35
@export var blur := 0.0
@export var blur_color := Color(0, 0, 0, 0.9)
@export_group("Plaque")
@export var notch_width := 372.0
@export var notch_from := 184.0
@export_group("Between rules and flavor")
@export var rule := Rule.ORNAMENT
@export_enum("own", "metal", "paper_ink") var rule_tint := "own"
@export var rule_color := Color.WHITE

## Word, gem or bold passage. Widths are for font size 1.
class Word:
	var text := ""
	var gem := false
	var bold := false
	var italic := false
	## Joined to the word before it.
	var glue := false
	var font: Font
	var width := 0.0
	var space := 0.0

class Line:
	var words: Array[Word] = []
	var width := 0.0
	var gap := 0.0

## How a card is set: what it says, at which size, and how high that is.
class Setting:
	var size := 0.0
	var small := 0.0
	var rules: Array[Line] = []
	var flavor: Array[Line] = []
	var height := 0.0

var _setting: Setting
var _strong := Color.WHITE
var _rule_color := Color.WHITE
var _notched := false

func show_face(face: CardFace, _status: CardStatus) -> void:
	var hue := CardPalette.hues(face)[0]
	var palette := CardPalette.shared()
	var table: Dictionary[String, Color] = palette.get(strong_from)
	_strong = table[hue].lerp(strong_with, strong_amount_pale if hue in ["C", "W"] else strong_amount)
	_rule_color = _middle(face) if rule_tint == "metal" else Color(CardPalette.ink(hue), 0.5) if rule_tint == "paper_ink" else rule_color
	_notched = face.has_stats or face.loyalty >= 0
	_setting = arrange(face.text, face.flavor, _notched)
	queue_redraw()

## Metal at the middle of a frame that fades from color to color.
func _middle(face: CardFace) -> Color:
	var hues := CardPalette.bands(face)
	var metal := CardPalette.shared().metal
	return metal[hues[(hues.size() - 1) / 2]].lerp(metal[hues[hues.size() / 2]], 0.5)

## Splits text into words, gems and emphasis. The input is untrusted and only ever measured and drawn.
func _parse(text: String, flavor: bool) -> Array:
	var paragraphs := []
	var strong := RegEx.create_from_string(KEYWORDS)
	var parts := RegEx.create_from_string("\\{[^{}\\s]{1,6}\\}|[^\\s{]+|\\{")
	for paragraph in (text if text.length() <= MOST else text.left(MOST).strip_edges() + "…").split("\n", false):
		if paragraph.strip_edges().is_empty(): continue
		var bold := strong.search_all(paragraph)
		var words: Array[Word] = []
		var aside := false
		var end := 0
		for m in parts.search_all(paragraph):
			var w := Word.new()
			var at := m.get_start()
			w.text = m.get_string()
			if w.text.begins_with("("): aside = true
			w.gem = w.text.length() > 2 and w.text.begins_with("{") and w.text.ends_with("}")
			w.bold = bold.any(func(b: RegExMatch) -> bool: return at >= b.get_start() and at < b.get_end())
			w.italic = aside or flavor
			w.glue = at == end and at > 0
			if ")" in w.text: aside = false
			end = m.get_end()
			w.font = (font_strong_italic if w.italic else font_strong) if w.bold else font_italic if w.italic else font
			w.width = 0.94 if w.gem else PrintText.width(w.font, w.text)
			w.space = (0.06 if w.gem else 0.0) if w.glue else PrintText.width(w.font, " ")
			words.append(w)
		paragraphs.append(words)
	return paragraphs

## Room for a line that ends at `y`, which counts from the top of the box.
func _room(y: float) -> float:
	return notch_width if _notched and y > notch_from else size.x

func _lay(paragraphs: Array, px: float, top: float) -> Array[Line]:
	var lines: Array[Line] = []
	var tall := px * leading
	var down := 0.0
	var room := _room(top + tall)
	for index in paragraphs.size():
		var line := Line.new()
		line.gap = px * 0.42 if index else 0.0
		for w: Word in paragraphs[index]:
			var own := w.width * px
			var space := w.space * px if line.words else 0.0
			if line.width + space + own > room and line.words and not w.glue:
				lines.append(line)
				down += tall + line.gap
				room = _room(top + down + tall)
				line = Line.new()
				space = 0.0
			line.words.append(w)
			line.width += space + own
		lines.append(line)
		down += tall + line.gap
		room = _room(top + down + tall * 1.4)
	return lines

func _tall(lines: Array[Line], px: float) -> float:
	var sum := 0.0
	for line in lines: sum += px * leading + line.gap
	return sum

## Where each line is drawn in the control.
func boxes(s: Setting) -> Array[Rect2]:
	var all: Array[Rect2] = []
	var y := maxf(0, (size.y - s.height) / 2)
	for lines: Array[Line] in [s.rules, s.flavor]:
		var quote := is_same(lines, s.flavor)
		var tall := (s.small if quote else s.size) * leading
		if quote and s.rules and s.flavor: y += s.size * 1.05
		for line in lines:
			y += line.gap
			all.append(Rect2((_room(y + tall) - line.width) / 2 if centered else 0.0, y, line.width, tall))
			y += tall
	return all

## Whether every line has room at the height where it will be drawn.
func fits(s: Setting) -> bool:
	if not _notched: return true
	for box in boxes(s): if box.size.x > _room(box.end.y) + 0.5: return false
	return true

func arrange(text: String, flavor: String, notched: bool) -> Setting:
	_notched = notched
	var body := _parse(text, false)
	var quote := _parse(flavor, true)
	var s := Setting.new()
	for use: bool in [true, false] if quote else [false]:
		var first_fit := 0.0
		var floor_size := smallest if use else TINY
		s.size = largest
		while s.size >= floor_size:
			s.small = maxf(smallest, s.size * 0.86)
			# Where the block starts depends on its height, so settle in passes. Close to the plaque they
			# can alternate between two answers. Then the one that has room counts.
			var good := false
			var kept := Setting.new()
			var top := 0.0
			for turn in 3:
				s.rules = _lay(body, s.size, top)
				var above := _tall(s.rules, s.size) + (s.size * 1.05 if use and s.rules else 0.0)
				s.flavor = _lay(quote if use else [], s.small, top + above)
				s.height = above + _tall(s.flavor, s.small)
				if fits(s):
					good = true
					kept.rules = s.rules
					kept.flavor = s.flavor
					kept.height = s.height
				elif turn == 2 and good:
					s.rules = kept.rules
					s.flavor = kept.flavor
					s.height = kept.height
				top = maxf(0, (size.y - s.height) / 2)
			if s.height <= size.y and (good or s.size <= floor_size):
				# Give up a little size to avoid one word alone on the last line.
				if not (_lone(s.rules) or _lone(s.flavor)): break
				if first_fit == 0: first_fit = s.size
				if first_fit - s.size > 4: break
			s.size -= 1
		if not use or s.size >= maxf(smallest, largest * 0.7): break
	s.size = maxf(s.size, TINY)
	_cut(s)
	return s

## What is still too tall at the smallest size ends with "…", so that nothing leaves the frame.
func _cut(s: Setting) -> void:
	if s.height <= size.y or s.rules.is_empty(): return
	s.flavor.clear()
	while s.rules.size() > 1 and _tall(s.rules, s.size) > size.y: s.rules.pop_back()
	s.height = _tall(s.rules, s.size)
	var last := s.rules[-1]
	var dots := Word.new()
	dots.text = "…"
	dots.font = font
	dots.glue = true
	dots.width = PrintText.width(font, dots.text)
	while last.words.size() > 1 and last.width + dots.width * s.size > (notch_width if _notched else size.x):
		var gone: Word = last.words.pop_back()
		last.width -= (gone.width + gone.space) * s.size
	last.words.append(dots)
	last.width += dots.width * s.size

func _lone(lines: Array[Line]) -> bool:
	return lines.size() > 1 and lines[-1].words.size() == 1 and lines[-1].gap == 0

func _draw() -> void:
	if _setting == null: return
	var y := maxf(0, (size.y - _setting.height) / 2)
	for line in _setting.rules:
		if y < size.y: y = _draw_line(line, y, _setting.size, 1.0)
	if _setting.flavor.is_empty(): return
	if _setting.rules:
		_draw_rule(y + _setting.size * 0.52)
		y += _setting.size * 1.05
	for line in _setting.flavor: y = _draw_line(line, y, _setting.small, 0.82)

func _draw_line(line: Line, y: float, px: float, see: float) -> float:
	y += line.gap
	var x := (_room(y + px * leading) - line.width) / 2 if centered else 0.0
	for i in line.words.size():
		var w := line.words[i]
		if i: x += w.space * px
		if w.gem: CardGlyphs.draw(self, w.text, Vector2(x + w.width * px / 2, y + px * (leading * 0.5 + 0.02)), px * 0.45)
		else:
			var at := Vector2(x, y + px * (leading * 0.5 + 0.31))
			if blur > 0: PrintText.shadow(self, w.font, at + Vector2(0, 1.4), w.text, px, blur, Color(blur_color, blur_color.a * see))
			PrintText.draw(self, w.font, at, w.text, px, Color(_strong if w.bold else color, see))
		x += w.width * px
	return y + px * leading

func _draw_rule(y: float) -> void:
	var middle := size.x / 2
	match rule:
		Rule.ORNAMENT:
			var light := Color(1, 0.94, 0.82, 0.75)
			var none := Color(light, 0)
			for side: float in [-1.0, 1.0]:
				var points: PackedVector2Array = [Vector2(middle, y - 0.8), Vector2(middle + 180 * side, y - 0.8), Vector2(middle + 180 * side, y + 0.8), Vector2(middle, y + 0.8)]
				draw_polygon(points, [light, none, none, light])
			draw_texture_rect(preload("res://cards/faces/diamond.svg"), Rect2(middle - 8, y - 6, 16, 12), false, _rule_color)
		Rule.DOTS:
			for i in range(-3, 4): draw_circle(Vector2(middle + i * 15, y), 2.6, rule_color, true, -1, true)
		Rule.LINE:
			draw_rect(Rect2(0, y, size.x, 1.4), _rule_color)
