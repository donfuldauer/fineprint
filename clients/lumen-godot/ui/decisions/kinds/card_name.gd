# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## A name from the loaded cards, or any other, typed.

const SHOWN := 40
var _field: SearchField
var _names: Array[String] = []
var _box: VBoxContainer

func _build() -> void:
	title("Name a card")
	origin()
	_field = SEARCH.instantiate()
	_field.setup("Card name", "Search, or type any name")
	_field.typed.connect(func(_t: String) -> void:
		_sift()
		refresh())
	_field.submitted.connect(confirm)
	body.add_child(_field)
	if ctx.card_names.is_valid(): _names.assign(ctx.card_names.call())
	if _names.is_empty(): return
	_box = list("Matching cards")
	_sift()

## Names that begin with the text come first. A name outside the list stays allowed.
func _sift() -> void:
	if _box == null: return
	UiKit.clear(_box)
	var want := _name().to_lower()
	var first: Array[String] = []
	var later: Array[String] = []
	for n in _names:
		var at := n.to_lower().find(want)
		if at == 0 or want == "": first.append(n)
		elif at > 0: later.append(n)
	first.append_array(later)
	for n: String in first.slice(0, SHOWN): _box.add_child(row(option(n, _take.bind(n), "", "library")))
	if first.size() > SHOWN: _box.add_child(UiKit.label("And %d more. Type more letters." % (first.size() - SHOWN), &"Small", true))
	elif first.is_empty(): _box.add_child(UiKit.label("No loaded card has this name. You can still name it.", &"Small", true))

func _take(text: String) -> void:
	_field.text = text
	# Not while the row that was pressed is still at work.
	_sift.call_deferred()
	refresh()

func _name() -> String: return _field.text.strip_edges()
func _main() -> Dictionary: return {"text": "Name it", "hint": _name() if _name() else "Type a name first", "ready": _name() != ""}
func _submit() -> void: submit({"submitCardName": {"name": _name()}})
