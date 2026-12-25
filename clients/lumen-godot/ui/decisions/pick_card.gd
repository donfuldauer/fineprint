# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PickCard
extends UiButton
## A large card in a sheet that can be chosen.

var picture: CardPicture
var _lift: Tween

func fill(o: ChoicePanel.Option, plain := false) -> PickCard:
	accessibility_name = o.label
	accessibility_description = o.sub
	picture = CardPicture.new(o.face, 180)
	(%Slot as Control).add_child(picture)
	(%Name as Label).text = o.label
	(%Name as Label).visible = not plain
	(%Sub as Label).text = o.sub
	(%Sub as Label).visible = o.sub != ""
	# A hand that cannot be chosen from is a row of pictures, not of buttons.
	if plain:
		focus_mode = FOCUS_ACCESSIBILITY
		mouse_default_cursor_shape = CURSOR_ARROW
		hover_sfx = ""
	else:
		mouse_entered.connect(func() -> void: _raise(-12.0 if button_pressed else -8.0))
		mouse_exited.connect(func() -> void: _raise(-12.0 if button_pressed else 0.0))
	picture.follow_pointer(self)
	return self

func set_width(width: float) -> void:
	picture.card_width = width
	(%Name as Label).custom_minimum_size.x = width

func mark(order: int, numbered: bool) -> void:
	toggle_mode = true
	set_pressed_no_signal(order > 0)
	picture.chosen = order > 0
	OptionRow.show_mark(%Mark, %Number, %Check, order, numbered)
	accessibility_description = "" if order == 0 else "Chosen, number %d" % order if numbered else "Chosen"
	_raise(-12.0 if order > 0 else 0.0)

func _pressed() -> void:
	if toggle_mode: set_pressed_no_signal(not button_pressed)
	super()

func _raise(to: float) -> void:
	offset_transform_enabled = true
	if _lift: _lift.kill()
	if UiKit.still or not is_inside_tree():
		offset_transform_position.y = to
		return
	_lift = create_tween().set_trans(Tween.TRANS_EXPO).set_ease(Tween.EASE_OUT)
	_lift.tween_property(self, ^"offset_transform_position:y", to, 0.3)
