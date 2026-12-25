# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Any card name, typed.

var _field: SearchField

func _build() -> void:
	title("Name a card")
	origin()
	_field = SEARCH.instantiate()
	_field.setup("Card name", "Exact card name")
	_field.typed.connect(func(_t: String) -> void: refresh())
	_field.submitted.connect(confirm)
	body.add_child(_field)

func _name() -> String: return _field.text.strip_edges()
func _main() -> Dictionary: return {"text": "Name it", "hint": _name() if _name() else "Type a name first", "ready": _name() != ""}
func _submit() -> void: submit({"submitCardName": {"name": _name()}})
