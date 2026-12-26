# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ObjectChoice
## Cards that begin the game in a special way.

func _layout() -> String: return "wide"

func _build() -> void:
	title("Before the first turn")
	note(span(low, high, "card") + " to begin with, or continue without.")
	sel = Selection.new(payload.eligible, low, high)
	numbered = high > 1
	objects("Eligible cards")

func _main() -> Dictionary: return {"text": "Reveal %d" % sel.chosen.size() if sel.chosen else "Continue", "ready": sel.complete()}
func _submit() -> void: submit({"submitPregame": {"objects": sel.values()}})
