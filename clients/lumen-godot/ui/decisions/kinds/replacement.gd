# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Several effects want to change the same event. One goes first.

func _build() -> void:
	title("Which applies first?")
	origin()
	note(UiWords.happening(payload.event) if RegEx.create_from_string("^[A-Z_]+$").search(payload.event) else CardReading.named(payload.event, ctx.label), &"RichProse")
	var box := list("Effects")
	var texts: Array = payload.effects.map(func(text: String) -> PackedStringArray: return ctx.effect.call(text) if ctx.effect.is_valid() else PackedStringArray([text, ""]))
	for i in texts.size():
		var o := option(texts[i][0] + (" · %d" % (i + 1) if texts.count(texts[i]) > 1 else ""), submit.bind({"selectReplacement": {"index": i}}), "", "spell")
		o.sub = texts[i][1]
		box.add_child(row(o))
