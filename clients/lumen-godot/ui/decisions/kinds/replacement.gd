# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Several effects want to change the same event. One goes first.

func _build() -> void:
	title("Which applies first?")
	origin()
	note(payload.event, &"RichProse")
	var box := list("Effects")
	for i: int in payload.effects.size(): box.add_child(row(option(payload.effects[i], submit.bind({"selectReplacement": {"index": i}}), "", "spell")))
