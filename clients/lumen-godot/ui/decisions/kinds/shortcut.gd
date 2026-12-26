# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Accepts a proposed sequence, or stops it at a step.

func _build() -> void:
	title("Shortcut proposed")
	note("Accept the whole sequence, or stop at a step to act there.")
	var options: Variant = q.get("options")
	var menu: Variant = options.get("enumerated") if options is Dictionary else null
	var allowed: Array[int] = []
	if menu is Array: for entry: Variant in menu: if entry is Dictionary and entry.get("number") is int: allowed.append(entry.number)
	var box := list("Steps")
	# Positions refer to the original sequence, so a filtered list keeps its numbers.
	for at: int in payload.sequence.size():
		if menu != null and at not in allowed: continue
		var o := option("Stop at " + payload.sequence[at], submit.bind({"shorten": {"at_index": at}}), "", "flag")
		o.sub = "Step %d" % (at + 1)
		box.add_child(row(o))
	foldable(box.get_child_count())

func _main() -> Dictionary: return {"text": "Accept", "hint": UiKit.plural(payload.sequence.size(), "step"), "ready": true}
func _submit() -> void: submit("accept")
