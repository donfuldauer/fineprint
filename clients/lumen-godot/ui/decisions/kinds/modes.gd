# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Which options of a spell or ability apply.

var _chosen: Array[int] = []
var _repeats := false
var _picture: CardPicture
var _split: BoxContainer
var _box: VBoxContainer

func _layout() -> String: return "wide"

func _build() -> void:
	title("Choose one" if low == 1 and high == 1 else span(low, high))
	var labels: Array = payload.labels
	if ctx.mode.is_valid(): labels = range(labels.size()).map(func(i: int) -> String: return ctx.mode.call(source, payload.labels, i))
	_repeats = payload.get("repeatsAllowed", false)
	_split = BoxContainer.new()
	_split.alignment = BoxContainer.ALIGNMENT_CENTER
	_split.add_theme_constant_override(&"separation", 48)
	body.add_child(_split)
	var face := face_of(source) if source else null
	# The picture tells what the card says.
	origin(face == null)
	if face:
		_picture = CardPicture.new(face, 240)
		_picture.size_flags_horizontal = SIZE_SHRINK_CENTER
		_picture.size_flags_vertical = SIZE_SHRINK_CENTER
		_split.add_child(_picture)
	_box = VBoxContainer.new()
	_box.accessibility_name = "Modes"
	_box.size_flags_vertical = SIZE_SHRINK_CENTER
	_box.add_theme_constant_override(&"separation", 13)
	_split.add_child(_box)
	var rows: Array[OptionRow] = []
	for i in labels.size():
		var o := option(labels[i], _press.bind(i), "", "spell")
		o.style = &"RichOption"
		o.glyph_size = 17
		var costs: Array = payload.get("modeCosts", [])
		if i < costs.size() and costs[i]: o.sub = "Extra cost " + cost_text(costs[i])
		var r := (preload("res://ui/decisions/mode_row.tscn").instantiate() as OptionRow).fill(o)
		r.pressed.connect(o.press)
		rows.append(r)
		_box.add_child(r)
		if is_inside_tree(): UiKit.enter(r, i * 0.08)
	if _repeats:
		var tally := note("")
		tally.accessibility_live = AccessibilityServer.LIVE_POLITE
		var undo := extra("Undo last", func() -> void:
			_chosen.pop_back()
			refresh())
		watch(func() -> void:
			undo.disabled = _chosen.is_empty()
			var text := "In order: " + ", then ".join(_chosen.map(func(i: int) -> String: return labels[i])) if _chosen else "The same option can be chosen more than once."
			UiKit.write(tally, text, 15))
	watch(func() -> void: for i in rows.size(): rows[i].mark(_chosen.count(i) if _repeats else _chosen.find(i) + 1, _repeats or high != 1))

func _fit() -> void:
	super()
	var room := get_viewport_rect().size
	_split.vertical = UiKit.phone(self)
	_box.custom_minimum_size.x = minf(496.0, room.x - 40.0 - (0.0 if _split.vertical or not _picture else minf(240.0, room.x * 0.32) + 80.0))
	if _picture: _picture.card_width = minf(room.x * 0.38, room.y * 0.24) if _split.vertical else minf(minf(240.0, room.y * 0.44), room.x * 0.32)

func _press(i: int) -> void:
	if not _repeats and i in _chosen: _chosen.erase(i)
	elif high == 1: _chosen = [i]
	elif _chosen.size() >= high: return fail(span(low, high) + ".")
	else: _chosen.append(i)
	refresh()

func _main() -> Dictionary:
	return {"text": "Confirm" if _chosen or low == 0 else "Choose an option", "hint": "%d of %d" % [_chosen.size(), high] if high > 1 else "", "ready": _chosen.size() >= low and _chosen.size() <= high}
func _submit() -> void: submit({"selectModes": {"modes": _chosen}})
