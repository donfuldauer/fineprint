# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Yes or no.

var _yes := true

func _build() -> void:
	title("Use this ability?")
	origin()
	note(trigger(payload.description).line(), &"RichProse")
	var menu: Variant = (q.get("options") as Dictionary).get("enumerated") if q.get("options") is Dictionary else null
	_yes = not menu is Array or "yes" in menu
	if _yes: extra("No", submit.bind("no"), "ui.back")

func _main() -> Dictionary: return {"text": "Yes" if _yes else "No", "hint": "" if _yes else "It cannot be used now", "ready": true}
func _submit() -> void: submit("yes" if _yes else "no")
