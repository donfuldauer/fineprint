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
func _wall() -> CardWall: return _page().get_node("%Wall")
func _report() -> String: return _page().get_node("%Report").text
func _saves() -> bool: return not (_page().get_node("%Save") as Button).disabled

## Presses the button with this name for screen readers, below `from` or anywhere in the menus.
func _named(label: String, from: Node = _menus) -> bool:
	for b in UiKit.buttons(from): if b.accessibility_name == label and not b.is_queued_for_deletion():
		b.pressed.emit()
		return true
	return false

## Changes wait for the end of the frame, because they replace the row that was pressed.
func _click(label: String) -> void:
	_check(_named(label), "There is a button: " + label)
	await process_frame
	await process_frame

func _sheet() -> UiSheet:
	for c in _menus.get_children(): if c is UiSheet and not c.is_queued_for_deletion(): return c
	return null

func _ready_report() -> void:
	for i in 600:
		await process_frame
		if _report() != "Checking deck…": return
	_check(false, "Engine check timed out")

func _find(text: String) -> void:
	var search := _page().get_node("%Search") as SearchField
	search.text = text
	search.typed.emit(text)

func _initialize() -> void:
	await process_frame
	_catalog()
	SaveFile.path = "user://builder-test-%d" % OS.get_process_id()
	root.size = Vector2i(1280, 800)
	var collection := Collection.new()
	await collection.open_showcase(root)
	if collection.problem:
		print(collection.problem)
		return quit(1)
	_check(collection.formats.all(func(f: UiTypes.FormatInfo) -> bool: return f.size > 0), "Formats tell their deck size")
	var state := MenuWriter.write(collection, SaveFile.restore(), false)
	state.settings.reduced_motion = true
	_menus = (load("res://ui/menus.tscn") as PackedScene).instantiate() as Menus
	root.add_child(_menus)
	_menus.show_screen("gallery", state)
	_check(_page().get_node("%Wall").get_child_count() <= 96, "Bounded gallery")
	_press("BuildDeck")
	_check(_menus.screen == "decks", "The gallery leads to the decks")
	var preset := collection.pack.decks[0].deck
	var first := collection.pack.printed(preset.main[0].cardDefId)
	var number := DeckCatalog.total(preset.main)
	var main := "Remove one %s from the main deck" % first.name
	await _click("Edit a copy of " + state.decks[0].name)
	await _ready_report()
	_check(_menus.screen == "builder" and _saves() and _report().begins_with("Ready to play"), "Preset validates " + _report())
	_check(_wall().results.size() > 100 and _wall().get_child(0).get_child_count() < 60, "One wall with only the visible cards")

	# Undo and redo.
	await process_frame
	var top: float = _page().get_node("%List").global_position.y
	await _click(main)
	await _ready_report()
	await process_frame
	_check(_page().get_node("%List").global_position.y == top, "The rows stay under the pointer")
	_check(DeckCatalog.total(_page()._deck.main) == number - 1 and _report().begins_with("Not ready to play"), "Removing a copy is checked " + _report())
	_check(_page().get_node("%More").visible, "Every finding has a line")
	_press("Undo")
	_check(DeckCatalog.total(_page()._deck.main) == number and _page().get_node("%Undo").disabled, "Undo")
	_press("Redo")
	_check(DeckCatalog.total(_page()._deck.main) == number - 1, "Redo")
	_press("Undo")

	# Sideboard, by a click and by dragging.
	_find(first.name)
	_check(_wall().results[0].face.name == first.name, "The card itself comes first")
	await _click("Sideboard · 0")
	await _click("Add %s to the sideboard" % first.name)
	_check(_page()._count(first.id, "sideboard") == 1, "Sideboard addition")
	var data := {"deck_card": first.id, "from": "main"}
	_check(_page()._accepts(Vector2.ZERO, data, "sideboard") and not _page()._accepts(Vector2.ZERO, data, "main"), "The sideboard takes a dragged card")
	_page()._drop(Vector2.ZERO, data, "sideboard")
	await process_frame
	_check(_page()._count(first.id, "sideboard") == 2 and DeckCatalog.total(_page()._deck.main) == number - 1, "Dragging moves one copy")
	_page()._drop(Vector2.ZERO, {"deck_card": first.id, "from": "sideboard"}, "catalog")
	await process_frame
	_check(_page()._count(first.id, "sideboard") == 1, "Dragging to the collection removes one copy")
	_press("Suggest")
	await _ready_report()
	_check(_report().begins_with("Ready to play"), "Suggested lands fill the deck up " + _report())
	_page()._show_piles(true)
	_check(_page().get_node("%Piles").visible and not _wall().visible, "Deck as pictures")
	_page()._show_piles(false)
	_press("Hand")
	_check(_sheet() != null and _sheet().find_children("*", "CardPicture", true, false).size() == 7, "Sample hand")
	await _click("Draw a card")
	_check(_sheet().find_children("*", "CardPicture", true, false).size() == 8, "Draw a card")
	_sheet().dismiss()

	# The draft survives leaving, resizing and a new start.
	root.size = Vector2i(390, 844)
	await process_frame
	_press("Draft")
	_check(_page()._count(first.id, "sideboard") == 1, "Resize preserves the draft")
	root.size = Vector2i(1280, 800)
	_page().get_node("%NameEdit").text = "Kept draft"
	_press("Cancel")
	await process_frame
	_check(_menus.screen == "decks" and collection.pack.read_draft().name == "Kept draft", "Leaving keeps the draft")
	var again := CardPack.parse(FileAccess.get_file_as_string(Collection.PACK))
	again.load_decks(collection.pack.local_path)
	_check(again.read_draft() != null and DeckCatalog.total(again.read_draft().deck.sideboard) == 1, "The draft survives a restart")
	await _click("New deck")
	_check(_menus.screen == "decks" and _sheet() != null, "Another deck asks about the draft first")
	await _click("Discard it")
	_check(_menus.screen == "builder" and _page()._is_empty() and not _saves(), "New deck is empty")

	# Import.
	_press("Import")
	var page := _page()
	var paste := page.get_node("%Paste") as TextEdit
	var dialog := page.get_node("%Importer") as ConfirmationDialog
	paste.text = "1 Missing-card-test"
	dialog.confirmed.emit()
	_check(dialog.visible and dialog.ok_button_text == "Preview", "Invalid imports leave the deck intact")
	var text: String = DeckCatalog.of(state.cards).deck_text("Listed", preset, false)
	var path := SaveFile.path + ".txt"
	var file := FileAccess.open(path, FileAccess.WRITE)
	file.store_16(0xfeff)
	file.store_buffer(text.to_utf16_buffer())
	file.close()
	(page.get_node("%Picker") as FileDialog).file_selected.emit(path)
	DirAccess.remove_absolute(path)
	_check(dialog.ok_button_text == "Use deck list", "UTF-16 file preview " + page.get_node("%Summary").text)
	_check(page._is_empty(), "Preview has no side effects")
	paste.text = text
	paste.text_changed.emit()
	dialog.confirmed.emit()
	dialog.confirmed.emit()
	await _ready_report()
	_check(not dialog.visible and _report().begins_with("Ready to play") and page.get_node("%NameEdit").text == "Listed", "The copied list comes back as the same deck " + _report())
	_check(DeckCatalog.total(page._deck.main) == number, "With every card")

	# Saving.
	page.get_node("%NameEdit").text = "Custom deck"
	var initial: int = collection.pack.decks_for("core-duel").decks.size()
	_press("Save")
	for i in 60: if _menus.screen == "builder": await process_frame
	_check(_menus.screen == "decks" and collection.pack.read_draft() == null, "Saving returns to the decks")
	_check(_named("Play Custom deck") and _menus.screen == "play" and _menus.plan.seats[0].deck == initial, "Saved deck selected in setup")
	var loaded := CardPack.parse(FileAccess.get_file_as_string(Collection.PACK))
	loaded.load_decks(collection.pack.local_path)
	var decks: Array = loaded.decks_for("core-duel").decks
	_check(decks.size() == initial + 1 and decks.back().name == "Custom deck" and decks.back().local and decks.back().key != "" and decks.back().cover != "", "Saved copy survives reload")
	_press("BuildDeck")
	_check(_menus.screen == "builder" and _page().get_node("%NameEdit").text == "Custom deck", "Play edits the chosen deck")
	await _click(main)
	_press("Save")
	for i in 60: if _menus.screen == "builder": await process_frame
	decks = collection.pack.decks_for("core-duel").decks
	_check(_menus.screen == "play" and decks.size() == initial + 1 and decks.back().unfinished and _menus.plan.seats[0].deck != initial, "An unfinished deck is saved but not played")
	_check((_page().get_node("%Shelf").get_child(initial) as Button).disabled, "And can't be chosen")
	_menus.go("decks")
	await _click("Delete Custom deck")
	await _click("Delete")
	_check(collection.pack.decks_for("core-duel").decks.size() == initial, "Delete leaves supplied decks")

	# A leader stays in the main deck while the command zone changes.
	var leader: UiTypes.DeckListing = collection.pack.decks_for("leader").decks[0]
	var crowned: String = leader.deck.commandZone[0]
	_menus.edit(Menus.Opening.new("leader", leader))
	await _ready_report()
	await _click("Remove one %s from the command zone" % collection.pack.printed(crowned).name)
	_check(_page()._deck.commandZone.is_empty() and _page()._count(crowned, "main") == 1, "The leader steps down")
	_page()._change(_page()._put.bind(crowned, "commandZone"))
	await _ready_report()
	_check(_page()._deck.commandZone.size() == 1 and _report().begins_with("Ready to play"), "And comes back " + _report())
	collection.pack.keep_draft(null)
	DirAccess.remove_absolute(collection.pack.local_path)
	_menus.queue_free()
	collection.close()
	await process_frame
	print("Deck builder checks failed: ", _failed)
	quit(mini(_failed, 1))

## REQ-FMT-001. The same made-up cards and answers as in tests/builder.spec.mjs of the web client.
func _catalog() -> void:
	var cards: Array[CardFace] = []
	for row: Array in [["a", "Ember", "Instant", "{R}"], ["b", "Ember Fox", "Creature — Fox", "{1}{R}", {"power": 2, "toughness": 1}], ["c", "Emberly Grown", "Sorcery", "{G}"],
			["d", "Old Ember", "Artifact", "{4}"], ["e", "Remembered", "Creature — Elf", "{2}{G}{G}", {"power": 4, "toughness": 4, "rarity": "rare"}],
			["f", "Quiet Pool", "Enchantment", "{U}", {"text": "Ember tokens draw a card."}], ["g", "Fire or Ash", "Sorcery", "{B}{R}"], ["h", "Élan Vital // Echo", "Creature — Elf", "{X}{W} // {5}", {"power": 1, "toughness": 1}],
			["m", "Red Rock", "Basic Land — Rock", "", {"land_colors": PackedStringArray(["R"])}], ["n", "Green Rock", "Basic Land — Rock", "", {"land_colors": PackedStringArray(["G"])}]]:
		var face := CardFace.new()
		face.id = row[0]
		face.name = row[1]
		face.type_line = row[2]
		face.cost = row[3]
		for t in row[2].get_slice(" — ", 0).to_upper().split(" "): if t != "BASIC": face.types.append(t)
		for c in DeckCatalog.COLORS: if c in face.cost: face.colors.append(c)
		if row.size() > 4: for key: String in row[4]: face.set(key, row[4][key])
		face.has_stats = face.toughness > 0
		cards.append(face)
	var catalog := DeckCatalog.new(cards)
	catalog.learn({"formats": ["club"], "cards": {"a": "LF", "b": "BF", "c": "RP", "d": "NF", "e": "LU"}})
	var find := func(text: String, more := {}) -> String:
		var filters := DeckCatalog.Filters.new()
		filters.legal = false
		filters.text = text
		for key: String in more:
			if more[key] is Array: filters.get(key).assign(more[key])
			else: filters.set(key, more[key])
		var found := catalog.find(filters, "club")
		return "".join(found.cards.map(func(e: DeckCatalog.Entry) -> String: return e.id)) + ("?" + " ".join(found.odd) if found.odd else "")
	for row: Array in [["ember", "abcdef"], ["t:elf mv<=1", "h"], ["t:creature -t:elf", "b"], ["(t:elf or t:fox) c:g", "e"], ["fire or ash", "g"], ["elan", "h"], ["mv:many ember fox", "b?mv:many"],
			["pow>=4", "e"], ["r>=rare", "e"], ["id:g t:sorcery", "c"], ["banned:club", "b"], ["", "abm", {"colors": ["R"]}], ["", "abgm", {"colors": ["R"], "only": false}],
			["", "ed", {"values": [4]}], ["ember", "ace", {"legal": true}], ["", "g", {"read": true, "types": ["SORCERY"]}]]:
		var got: String = find.call(row[0], row[2] if row.size() > 2 else {})
		_check(got == row[1], "Search %s %s finds %s, not %s" % [row[0], row[2] if row.size() > 2 else "", row[1], got])
	var deck := {"main": [{"cardDefId": "b", "count": 20}, {"cardDefId": "e", "count": 5}], "sideboard": [{"cardDefId": "c", "count": 2}], "commandZone": []}
	_check(str(catalog.findings(deck, "club")) == str([["b", "Banned in this format."], ["c", "Restricted in this format: only one copy."]]), "Legality of a deck")
	_check(catalog.suggest_lands(deck.main, 40) == {"W": 0, "U": 0, "B": 0, "R": 10, "G": 5}, "Suggested lands")
	_check(catalog.basic_lands(deck, "club").keys() == ["R", "G"], "Basic lands")
	_check(catalog.stats_of(deck.main).creatures_at == PackedInt32Array([0, 0, 20, 0, 5, 0, 0, 0]), "Mana curve")
	_check(catalog.deck_text("Test", deck, false) == "Name Test\n\nDeck\n20 Ember Fox\n5 Remembered\n\nSideboard\n2 Emberly Grown\n", "Deck as text")
	_check(catalog.cover_of(deck).id == "e", "Cover")
