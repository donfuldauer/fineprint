# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MatchLog
extends GlassPanel
## What happened, line by line.

signal close_pressed

const KEEP := 400
var _last := -1

func _ready() -> void:
	(%Close as UiButton).pressed.connect(close_pressed.emit)
	# Lines know their height only after they were laid out once.
	(%Lines as Control).minimum_size_changed.connect(_fit)

func fill(rows: Array[Dictionary]) -> void:
	var lines := %Lines as VBoxContainer
	var scroll := %Scroll as ScrollContainer
	if _last >= 0 and rows and not rows.any(func(r: Dictionary) -> bool: return r.id == _last):
		UiKit.clear(lines)
		_last = -1
	var near := scroll.scroll_vertical + scroll.size.y > lines.size.y - 40.0
	for r in rows:
		if r.id <= _last: continue
		_last = r.id
		var line := PanelContainer.new()
		line.theme_type_variation = {"mine": &"LogMine", "theirs": &"LogTheirs"}.get(r.tone, &"LogSystem")
		line.add_child(UiKit.rich(r.text, &"RichLogSystem" if r.tone == "system" else &"RichLog", 14))
		lines.add_child(line)
	while lines.get_child_count() > KEEP: lines.get_child(0).free()
	_fit()
	if near: to_end()

## Only as tall as its lines, up to `most`.
var most := 400.0: set = _set_most
func _set_most(v: float) -> void:
	most = v
	_fit()
func _fit() -> void:
	if not is_inside_tree(): return
	_measure.call_deferred()

func _measure() -> void:
	var lines := (%Lines as Control).get_combined_minimum_size().y
	size.y = minf(most, get_combined_minimum_size().y - (%Scroll as Control).get_combined_minimum_size().y + lines)

func to_end() -> void:
	if not is_inside_tree(): return
	await get_tree().process_frame
	await get_tree().process_frame
	(%Scroll as ScrollContainer).scroll_vertical = 1_000_000

func take_focus() -> void: (%Scroll as Control).grab_focus()
