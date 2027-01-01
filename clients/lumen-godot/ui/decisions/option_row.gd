# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name OptionRow
extends UiButton
## One line of a docked list: picture or icon, words, an end and the mark of a chosen option.

func fill(o: ChoicePanel.Option) -> OptionRow:
	accessibility_name = o.label
	accessibility_description = o.sub
	var words := %Words as VBoxContainer
	words.add_child(UiKit.rich(o.rich if o.rich else o.label, o.style, o.glyph_size))
	if o.sub: words.add_child(UiKit.rich(o.sub, &"RichSmall", 13))
	if o.end:
		(%End as Control).show()
		(%End as Control).add_child(UiKit.rich(o.end, &"RichStrong", 16, true))
	lead(%Lead, o.face, o.icon, o.style == &"RichOption", o.avatar)
	# Without a picture the words keep their distance from the frame. Only the plain row needs help.
	var gap := get_node_or_null(^"%Gap") as Control
	if gap: gap.visible = not (%Lead as Control).visible
	toggle_mode = false
	return self

## A thumbnail of a card, or an icon.
static func lead(into: PanelContainer, face: CardFace, icon_name: String, large := false, avatar := "") -> void:
	into.visible = face != null or icon_name != "" or avatar != ""
	if face:
		into.add_child(CardPicture.new(face).crop(into.custom_minimum_size))
		_rim(into)
	elif avatar:
		var picture := ArtPicture.new().portrait()
		picture.radius = 4.0
		picture.slug = avatar
		into.add_child(picture)
		_rim(into)
	elif icon_name:
		into.theme_type_variation = &"PlainBox" if large else &"GlyphBox"
		var icon := UiIcon.new(icon_name, 21 if large else 17, UiKit.color(&"gold"))
		icon.size_flags_horizontal = SIZE_SHRINK_CENTER
		into.add_child(icon)

static func _rim(into: Control) -> void:
	var rim := Panel.new()
	rim.theme_type_variation = &"RimThumb"
	rim.mouse_filter = MOUSE_FILTER_IGNORE
	into.add_child(rim)

## `order` counts from 1. 0 means not chosen.
func mark(order: int, numbered: bool) -> void:
	set_pressed_look(order > 0)
	show_mark(%Mark, %Number, %Check, order, numbered)
	accessibility_description = "" if order == 0 else "Chosen, number %d" % order if numbered else "Chosen"

func set_pressed_look(on: bool) -> void:
	toggle_mode = true
	set_pressed_no_signal(on)

func _pressed() -> void:
	# The panel decides what is chosen, so the click itself never flips the look.
	if toggle_mode: set_pressed_no_signal(not button_pressed)
	super()

static func show_mark(box: Control, number: Label, check: Control, order: int, numbered: bool) -> void:
	box.visible = order > 0
	number.visible = numbered
	number.text = str(order)
	check.visible = not numbered
	check.size_flags_horizontal = SIZE_SHRINK_CENTER
