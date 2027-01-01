# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name ShareRow
extends PanelContainer
## One recipient of a divided value.

func fill(label: String, face: CardFace, least: int, avatar := "") -> ShareRow:
	(%Name as Label).text = label
	(%Least as Label).text = "At least %d" % least
	(%Least as Label).visible = least > 0
	tree_entered.connect(_shrink)
	OptionRow.lead(%Lead, face, "" if face else "person", false, avatar)
	return self

func _shrink() -> void:
	if UiKit.room(self).x > 1000: return
	(%Lead as Control).custom_minimum_size = Vector2(35, 35)
	for picture in %Lead.get_children(): if picture is CardPicture: (picture as CardPicture).crop(Vector2(35, 35))
	(%Line as Control).add_theme_constant_override(&"separation", 6)
	(%Stepper as Stepper).small()
