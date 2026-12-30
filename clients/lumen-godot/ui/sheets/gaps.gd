# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name GapSheet
extends UiSheet
## The cards of the chosen decks that the engine doesn't fully know, with the lines that do nothing.

## `gaps` is by card id, and `faces` holds the names.
static func show_gaps(host: Control, gaps: Dictionary, faces: Array[CardFace]) -> GapSheet:
	var sheet := (load("res://ui/sheets/gaps.tscn") as PackedScene).instantiate() as GapSheet
	(sheet.get_node(^"%Count") as Label).text = UiKit.plural(gaps.size(), "card")
	(sheet.get_node(^"%Close") as UiButton).pressed.connect(sheet.dismiss)
	var names := {}
	for f in faces: if f.id in gaps: names[f.id] = f.name
	for id: String in gaps:
		var entry := VBoxContainer.new()
		entry.add_child(UiKit.label(names.get(id, CardPack.words(id)), &"Strong", true))
		entry.add_child(UiKit.gap_list(UiWords.gap_lines(gaps[id])))
		sheet.get_node(^"%List").add_child(entry)
	sheet.open(host)
	return sheet
