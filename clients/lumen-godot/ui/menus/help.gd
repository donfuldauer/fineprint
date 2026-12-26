# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage

func build() -> void:
	for id: String in UiWords.KEYWORDS:
		var box := VBoxContainer.new()
		box.add_theme_constant_override(&"separation", 0)
		var title := UiKit.label(UiWords.KEYWORDS[id][0], &"StepTitle")
		title.add_theme_color_override(&"font_color", UiKit.color(&"gold"))
		box.add_child(title)
		box.add_child(UiKit.label(UiWords.KEYWORDS[id][1], &"WordText", true))
		%Words.add_child(box)

func fit() -> void:
	super()
	(%Columns as AutoGrid).columns = 1 if UiKit.narrow(self) else 2
