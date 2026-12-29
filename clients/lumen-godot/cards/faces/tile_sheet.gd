# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name TileSheet
extends PrintSheet
## Name ribbon, numbers, counters and keyword pips of the battlefield tile, on 512 x 512.

const TINT: Dictionary[String, Color] = {
	"DEATHTOUCH": Color("#8dff6a"), "LIFELINK": Color("#ffd978"), "INDESTRUCTIBLE": Color("#ffe9b0"), "HEXPROOF": Color("#8fd4ff"),
	"SHROUD": Color("#b9c8ff"), "FIRST_STRIKE": Color("#f2f6ff"), "DOUBLE_STRIKE": Color("#ffe2c4"), "TRAMPLE": Color("#e7b98a"),
	"HASTE": Color("#ffb066"), "VIGILANCE": Color("#fff2b8"), "MENACE": Color("#ff8d8d"), "FLYING": Color("#cfeaff"),
	"REACH": Color("#b8f0a8"), "DEFENDER": Color("#d3dae4"), "WARD": Color("#d9b8ff"),
}

@export var title: FitLabel
@export var stats: StatsLabel
@export var pips: Array[KeywordPip] = []
@export var counters: Array[CounterMark] = []
@export var land_gem: Control
@export var kind_mark: TextureRect

## States that no number tells, written over everything else.
var _states: Control
var _state_words := PackedStringArray()
var _state_left := 0.0

func show_face(face: CardFace, status := CardStatus.new()) -> void:
	var hues := CardPalette.bands(face)
	var land := "LAND" in face.types
	var loyal := face.loyalty >= 0
	var unit := loyal or face.has_stats
	var drawing := "loyalty" if loyal else "unit" if unit else "land" if land else "spell"
	_show_frame(drawing + ("_token" if face.token else ""), face)
	# Here both bands are plain: metal of the last color, and of the first one.
	_plain(&"band_r", hues[-1])
	_plain(&"band_g", hues[0])

	var inset := 89.0 if face.token else 41.0
	title.position.x = inset
	title.size.x = 512 - inset * 2
	stats.size.x = 208.0 if face.token else 242.0
	stats.position = Vector2((329.0 if face.token else 354.0) - stats.size.x / 2, 350 - (14.0 if loyal else 0.0))
	for part: PrintPart in find_children("*", "PrintPart"): part.show_face(face, status)

	land_gem.visible = land and not unit
	kind_mark.visible = not land and not unit
	if kind_mark.visible:
		var kind := "ENCHANTMENT"
		for type in ["LUMINARY", "ENCHANTMENT", "ARTIFACT"]: if type in face.types: kind = type
		kind_mark.texture = CardGlyphs.mark(kind)
		kind_mark.modulate = CardPalette.shared().metal[hues[-1]].lerp(Color.WHITE, 0.3)

	_state_words.clear()
	_state_left = inset
	if status.flipped: _state_words.append("Flipped")
	if status.phased_out: _state_words.append("Phased out")
	if _states == null and _state_words:
		_states = Control.new()
		_states.mouse_filter = MOUSE_FILTER_IGNORE
		_states.draw.connect(_draw_states)
		add_child(_states)
	if _states: _states.queue_redraw()

	# Keyword pips climb the left edge from the bottom, counters hang from the upper right.
	var words := PackedStringArray()
	for word in status.keywords: if word in TINT and word not in words and words.size() < 5: words.append(word)
	var radius := 32.0 if words.size() > 4 else 36.0
	for i in pips.size():
		pips[i].visible = i < words.size()
		if pips[i].visible:
			pips[i].show_mark(CardGlyphs.mark(words[i]), TINT[words[i]], radius)
			pips[i].position = Vector2(26 + radius, (402.0 if face.token else 470.0) - radius - i * (radius * 2 + 4))
	var names := status.counters.keys().filter(func(name: String) -> bool: return status.counters[name] > 0).slice(0, 3)
	for i in counters.size():
		counters[i].visible = i < names.size()
		if counters[i].visible:
			counters[i].show_counter(names[i], status.counters[names[i]])
			counters[i].position = Vector2(428 if face.token else 442, 132 + i * 74)

func _draw_states() -> void:
	for i in _state_words.size():
		var width := PrintText.width(title.font, _state_words[i]) * 32.0
		var pill := StyleBoxFlat.new()
		pill.bg_color = Color(0.035, 0.035, 0.063, 0.9)
		pill.border_color = Color("#cfd8ff")
		pill.set_border_width_all(3)
		pill.set_corner_radius_all(22)
		_states.draw_style_box(pill, Rect2(_state_left, 104 + i * 50, width + 32, 44))
		PrintText.draw(_states, title.font, Vector2(_state_left + 16, 137 + i * 50), _state_words[i], 32.0, Color("#eef1ff"))

func _plain(uniform: StringName, hue: String) -> void:
	var c := CardPalette.shared().metal[hue]
	var v := Vector3(c.r, c.g, c.b)
	(frame.material as ShaderMaterial).set_shader_parameter(uniform, PackedVector3Array([v, v, v]))
