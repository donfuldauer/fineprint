# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name ShareRow
extends PanelContainer
## One recipient of a divided value.

func fill(label: String, face: CardFace, least: int) -> ShareRow:
	(%Name as Label).text = label
	(%Least as Label).text = "At least %d" % least
	(%Least as Label).visible = least > 0
	(%Lead as Control).tree_entered.connect(func() -> void: if UiKit.room(self).x <= 1000: (%Lead as Control).custom_minimum_size = Vector2(35, 35))
	OptionRow.lead(%Lead, face, "" if face else "person")
	return self
