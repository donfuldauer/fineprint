# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Yes or no.

var _yes := true
## A short description is the deed itself, such as "Pay 2 life".
var _deed := ""

func _build() -> void:
	title("Use this ability?")
	var described: String = payload.get("description", "")
	var known: bool = ctx.trigger.is_valid() and ctx.trigger.call(described) != null
	var said := trigger(described).line() if described else ""
	if not known and said and said.length() <= 28 and said.right(1) not in [".", "?", "!"]: _deed = said
	origin(not known and (said == "" or _deed != ""))
	if _deed: title(_deed + "?")
	elif "701.44a" in str((q.get("reason", {}) as Dictionary).get("cr", "")):
		title("Put the revealed card into the graveyard?")
		note("Otherwise it stays on top of the library.", &"RichProse")
	elif said: note(said, &"RichProse")
	var menu: Variant = (q.get("options") as Dictionary).get("enumerated") if q.get("options") is Dictionary else null
	_yes = not menu is Array or "yes" in menu
	if _yes: extra("Don’t" if _deed else "No", submit.bind("no"), "ui.back")

func _main() -> Dictionary: return {"text": (_deed if _deed else "Yes") if _yes else "No", "hint": "" if _yes else "It cannot be used now", "ready": true}
func _submit() -> void: submit("yes" if _yes else "no")
