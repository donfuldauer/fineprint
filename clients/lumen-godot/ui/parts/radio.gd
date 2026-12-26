# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Radio
extends Node
## Turns the buttons of a container into one choice: a single stop for Tab, and the arrow keys or the
## pad move through it. Add it as a child of the container.

signal chosen(index: int)

var _buttons: Array[UiButton] = []
var _group := ButtonGroup.new()

func _init(buttons: Array[UiButton], now: int, run: Callable) -> void:
	_buttons = buttons
	for i in buttons.size():
		var b := buttons[i]
		b.toggle_mode = true
		b.button_group = _group
		b.sfx = "ui.toggle"
		b.pressed.connect(func() -> void: _pick(i))
		b.gui_input.connect(_keys.bind(i))
	mark(now)
	chosen.connect(run)

func mark(now: int) -> void:
	for i in _buttons.size():
		_buttons[i].button_pressed = i == now
		_buttons[i].focus_mode = Control.FOCUS_ALL if i == now or (now < 0 and i == 0) else Control.FOCUS_CLICK

func _pick(i: int) -> void:
	mark(i)
	chosen.emit(i)

## Up and down leave the group where nothing lies above or below.
func _keys(event: InputEvent, i: int) -> void:
	var step := 0
	if event.is_action_pressed(&"ui_right", true): step = 1
	elif event.is_action_pressed(&"ui_left", true): step = -1
	elif event.is_action_pressed(&"ui_down", true): step = _across(i, 1)
	elif event.is_action_pressed(&"ui_up", true): step = _across(i, -1)
	if step == 0: return
	var next := posmod(i + step, _buttons.size())
	_buttons[next].accept_event()
	mark(next)
	_buttons[next].grab_focus()
	UiKit.sfx("ui.toggle")
	chosen.emit(next)

func _across(i: int, by: int) -> int:
	var from := _buttons[i].get_global_rect()
	var best := 0
	var least := INF
	for j in _buttons.size():
		var to := _buttons[j].get_global_rect()
		if (to.position.y - from.position.y) * by < from.size.y * 0.5: continue
		var far := absf(to.get_center().x - from.get_center().x) + absf(to.position.y - from.position.y) * 4.0
		if far < least:
			least = far
			best = j - i
	return best
