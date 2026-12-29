# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Exercise the public menu controls against the bundled database and rules worker.

var _failed := 0
var _menus: Menus

func _check(ok: bool, message: String) -> void:
	if ok: return
	print("FAIL ", message)
	_failed += 1

func _page() -> Node: return _menus.get_child(0)
func _press(button: String) -> void: (_page().get_node("%" + button) as Button).pressed.emit()

func _ready_report() -> void:
	for i in 600:
		await process_frame
		if _page().get_node("%Report").text != "Checking deck…": return
	_check(false, "Engine check timed out")

func _initialize() -> void:
	await process_frame
	SaveFile.path = "user://builder-test-%d" % OS.get_process_id()
	var collection := Collection.new()
	await collection.open_showcase(root)
	if collection.problem:
		print(collection.problem)
		return quit(1)
	var state := MenuWriter.write(collection, SaveFile.restore(), false)
	state.settings.reduced_motion = true
	_menus = (load("res://ui/menus.tscn") as PackedScene).instantiate() as Menus
	root.add_child(_menus)
	_menus.show_screen("gallery", state)
	_check(_page().get_node("%Wall").get_child_count() <= 96, "Bounded gallery")
	_press("BuildDeck")
	await _ready_report()
	var page := _page()
	_check(_menus.screen == "builder" and not page.get_node("%Save").disabled, "Preset validates")
	_check(page.get_node("%Cards").get_child_count() == 12, "Bounded catalog")
	_press("Next")
	_check(not page.get_node("%Prev").disabled, "Next page")
	_press("New")
	await _ready_report()
	_check(page.get_node("%Save").disabled and page.get_node("%Report").text != "", "Empty deck reports issues")
	_check(page.get_node("%Findings").visible and page.get_node("%Findings").get_child_count() > 0, "Every finding has a line")
	_check(page.get_node("%Preset").text.begins_with("Rules preset: ") and page.get_node("%Preset").text.ends_with("Ban list: not checked"), "Names the preset")
	var preset := collection.pack.decks[0].deck
	var first := collection.pack.printed(preset.main[0].cardDefId)
	var search := page.get_node("%Search") as LineEdit
	search.text = first.name
	search.text_changed.emit(first.name)
	_check(page.get_node("%Cards").get_child_count() == 1, "Search by name")
	_press("Sideboard")
	var add := page.get_node("%Cards").get_child(0).get_child(1) as Button
	add.pressed.emit()
	_check(page.get_node("%Sideboard").text == "Side 1", "Sideboard addition")
	var row := page.get_node("%Rows").get_child(0)
	(row.get_child(1) as Button).pressed.emit()
	_check(page.get_node("%Sideboard").text == "Side 0", "Remove copy")
	_press("Command")
	add.pressed.emit()
	_check(page.get_node("%Command").text == "Cmd 1" and page.get_node("%Main").text == "Main 1", "Command choice in main")
	root.size = Vector2i(390, 844)
	await process_frame
	_press("Draft")
	_check(page.get_node("%Command").text == "Cmd 1", "Resize preserves draft")
	_press("Import")
	var paste := page.get_node("%Paste") as TextEdit
	var dialog := page.get_node("%Importer") as ConfirmationDialog
	paste.text = "1 Missing-card-test"
	dialog.confirmed.emit()
	_check(dialog.visible and dialog.ok_button_text == "Preview", "Invalid imports leave draft intact")
	var entries := PackedStringArray()
	for entry: Dictionary in preset.main:
		entries.append("%d %s" % [int(entry.count), collection.pack.printed(entry.cardDefId).name])
	var text := "\n".join(entries)
	var path := SaveFile.path + ".txt"
	var file := FileAccess.open(path, FileAccess.WRITE)
	file.store_16(0xfeff)
	file.store_buffer(text.to_utf16_buffer())
	file.close()
	(page.get_node("%Picker") as FileDialog).file_selected.emit(path)
	DirAccess.remove_absolute(path)
	_check(dialog.ok_button_text == "Replace draft", "UTF-16 file preview " + page.get_node("%Summary").text)
	_check(page.get_node("%Command").text == "Cmd 1", "Preview has no side effects")
	paste.text = text
	paste.text_changed.emit()
	dialog.confirmed.emit()
	dialog.confirmed.emit()
	await _ready_report()
	_check(not dialog.visible and not page.get_node("%Save").disabled, "Pasted deck validates " + page.get_node("%Report").text)
	page.get_node("%NameEdit").text = "Custom deck"
	var initial: int = collection.pack.decks_for("core-duel").decks.size()
	_press("Save")
	await process_frame
	_check(_menus.screen == "play" and _menus.plan.seats[0].deck == initial, "Saved deck selected in setup")
	var loaded := CardPack.parse(FileAccess.get_file_as_string(Collection.PACK))
	loaded.load_decks(collection.pack.local_path)
	var decks: Array = loaded.decks_for("core-duel").decks
	_check(decks.size() == initial + 1 and decks.back().name == "Custom deck" and decks.back().local, "Saved copy survives reload")
	_press("BuildDeck")
	_press("Main")
	(_page().get_node("%Rows").get_child(0).get_child(1) as Button).pressed.emit()
	_press("Cancel")
	_check(_page().get_node("%Confirm").visible, "Confirm discard")
	(_page().get_node("%Confirm") as ConfirmationDialog).confirmed.emit()
	_check(_menus.screen == "play", "Cancel returns to setup")
	_press("BuildDeck")
	_press("Delete")
	(_page().get_node("%Confirm") as ConfirmationDialog).confirmed.emit()
	_check(collection.pack.decks_for("core-duel").decks.size() == initial, "Delete leaves supplied decks")
	DirAccess.remove_absolute(collection.pack.local_path)
	_menus.queue_free()
	collection.close()
	await process_frame
	print("Deck builder checks failed: ", _failed)
	quit(mini(_failed, 1))
