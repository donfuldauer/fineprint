# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ObjectChoice
## Not everything untaps this time.

func _build() -> void:
	title("Choose what untaps")
	origin()
	sel = Selection.new(payload.permanents, low, high)
	if sel.items.size() <= high: sel.chosen.assign(range(sel.items.size()))
	note(span(low, high) + ".")
	objects("Permanents")
	foldable(sel.items.size())

func _main() -> Dictionary: return {"text": "Untap %d" % sel.chosen.size() if sel.chosen else "Untap nothing", "ready": sel.complete()}
func _submit() -> void: submit({"submitSet": {"objects": sel.values()}})
