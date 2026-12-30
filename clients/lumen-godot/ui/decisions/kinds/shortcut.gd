# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Accepts a proposed sequence, or stops it at a step.

func _build() -> void:
	title("Shortcut proposed")
	note("Everyone passes until the end of the turn. Accept, or stop at a step to do something else there." if _whole_turn() else "Accept the whole sequence, or stop at a step to act there.")
	var options: Variant = q.get("options")
	var menu: Variant = options.get("enumerated") if options is Dictionary else null
	var allowed: Array[int] = []
	if menu is Array: for entry: Variant in menu: if entry is Dictionary and entry.get("number") is int: allowed.append(entry.number)
	var box := list("Steps")
	# Positions refer to the original sequence, so a filtered list keeps its numbers.
	for at: int in payload.sequence.size():
		if menu != null and at not in allowed: continue
		var o := option("Stop at " + _words(payload.sequence[at]), submit.bind({"shorten": {"at_index": at}}), "", "flag")
		o.sub = "Step %d" % (at + 1)
		box.add_child(row(o))
	foldable(box.get_child_count())

## A step reads "player:choice" in the engine's own words.
func _words(text: String) -> String:
	var found := RegEx.create_from_string("^\\D*(\\d+)\\D*:(.+)$").search(text)
	if found == null: return CardReading.named(text, ctx.label)
	var what := found.get_string(2)
	if RegEx.create_from_string("^\\w+$").search(what): what = UiKit.words(what)
	return "%s: %s" % [ctx.label.call(player_key(found.get_string(1).to_int())), CardReading.named(what, ctx.label)]

func _whole_turn() -> bool: return payload.get("until") == "END_OF_TURN"
func _main() -> Dictionary: return {"text": "Accept", "hint": "Until the end of the turn" if _whole_turn() else UiKit.plural(payload.sequence.size(), "step"), "ready": true}
func _submit() -> void: submit("accept")
