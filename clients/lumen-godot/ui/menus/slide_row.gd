# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SlideRow
extends HBoxContainer
## A named slider with its value.

signal changed(value: float)

@export var label := ""
var _text: Callable

func setup(from: float, to: float, step: float, now: float, text: Callable) -> SlideRow:
	var bar := %Bar as HSlider
	(%Label as Label).text = label
	bar.min_value = from
	bar.max_value = to
	bar.step = step
	bar.value = now
	_text = text
	_say(now)
	bar.value_changed.connect(func(v: float) -> void:
		_say(v)
		changed.emit(v))
	return self

func _notification(what: int) -> void:
	if what == NOTIFICATION_THEME_CHANGED or what == NOTIFICATION_READY: %BarBox.custom_minimum_size.y = maxf(26.0, UiKit.finger(self))

func _say(v: float) -> void:
	(%Value as Label).text = _text.call(v)
	(%Bar as Control).accessibility_name = label
	(%Bar as Control).accessibility_description = _text.call(v)
