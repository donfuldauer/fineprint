# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## Imported cards: steps, cancelling, waiting for a match or a draft, and what the next start opens.
## The showcase database serves as the file of the player.
## Covers REQ-NFR-003, REQ-API-002, REQ-ING-008 and REQ-CORE-004.

func test() -> void:
	haste = 4.0
	await open_game()
	await _steps()
	await _cancel()
	await _match_first()
	await _draft_first()
	await _unread()
	await _restart()
	await _update()
	await _skip()
	await _damage()
	await _whole()
	await _no_room()

func database() -> String: return ProjectSettings.globalize_path(Collection.DATABASE)
func decks() -> String: return ProjectSettings.globalize_path(Collection.PACK)
func part(name: String) -> Node: return game.menus.find_child(name, true, false)
func shown(name: String) -> bool: return (part(name) as Control).is_visible_in_tree()
func engines() -> int: return game.get_children().filter(func(n: Node) -> bool: return n is LumenHost and not n.is_queued_for_deletion()).size()

## REQ-NFR-003. The steps come in order, with their list, and the page stays as it is.
func _steps() -> void:
	game.menus.go("settings")
	check(shown("Database") and shown("Import") and not shown("Progress"), "the settings offer the files")
	var told: Array[UiTypes.ImportProgress] = []
	var page := game.menus.get_child(0)
	var note := func() -> void: if game.menus.importing != null and game.menus.importing not in told: told.append(game.menus.importing)
	get_tree().process_frame.connect(note)
	game.import(database(), decks())
	check(shown("Progress") and shown("Cancel") and not shown("Database") and not shown("Import") and (part("Restore") as Button).disabled, "an import takes the place of the files")
	check("Step 1 of 7: Reading the files" in words(game.menus) and "Trying out the cards" in words(game.menus) and "Checking your decks" in words(game.menus), "and lists all steps")
	check(game.menus.get_child(0) == page, "without building the page again")
	await until(func() -> bool: return not game.collection.showcase, "the new cards")
	get_tree().process_frame.disconnect(note)
	var at := told.map(func(p: UiTypes.ImportProgress) -> int: return Array(Collection.WORDS.values()).find(p.steps[p.current]) if p.current > 0 and p.current < p.steps.size() - 1 else -1 if p.current == 0 else 99)
	var sorted := at.duplicate()
	sorted.sort()
	check(told.size() > 1 and at == sorted, "the steps come in order: %s" % [at])
	check(CardStore.exists() and not shown("Progress") and shown("Database") and not (part("Restore") as Button).disabled, "the cards are remembered and the files are back")
	game.menus.restore_requested.emit()
	check(game.collection.showcase and not CardStore.exists() and engines() == 1, "the showcase set forgets them")

## REQ-NFR-003. Cancelling shows at once, and the engine that was being filled goes away.
func _cancel() -> void:
	game.import(database(), decks())
	await until(func() -> bool: return engines() == 2, "a second engine")
	(part("Cancel") as Button).pressed.emit()
	check(shown("Import") and not shown("Progress") and game.menus.importing == null, "cancelling shows at once")
	await until(func() -> bool: return engines() == 1, "the end of the second engine")
	check(game.collection.showcase and game.collection.host.is_inside_tree() and not CardStore.exists(), "the cards before stay in use")

## REQ-NFR-003. A match goes on with its cards, whatever the player does except leaving it.
func _match_first() -> void:
	await game.start(setup("core-duel", 5, [0, 1], [0]))
	await until(has_choice, "the first choice")
	await game.import(database(), decks())
	check(game.collection.showcase and flow() != null and not CardStore.exists(), "a match keeps its cards")
	check("when you leave the match" in words(game.hud), "and says so")
	game.pause_to_menu()
	game.menus.go("settings")
	check("The new cards will be used when you leave the match." in words(game.menus) and shown("Cancel") and game.collection.showcase, "the settings say what they wait for")
	(part("Cancel") as Button).pressed.emit()
	check(engines() == 1 and shown("Import"), "waiting cards can be cancelled")
	game.resume()
	await game.import(database(), decks())
	game.rematch()
	await until(has_choice, "the rematch")
	check(game.collection.showcase and flow() != null, "a rematch keeps the cards")
	game.leave()
	check(not game.collection.showcase and CardStore.exists() and engines() == 2 and game.menus.importing == null, "leaving the match brings the new ones")
	check(game.menus.visible and game.menus.screen == "home", "and opens the menu")
	game.restore()

## REQ-NFR-003. An unsaved draft of the deck builder survives.
func _draft_first() -> void:
	game.menus.go("builder")
	var builder := game.menus.get_child(0)
	var name := part("NameEdit") as LineEdit
	name.text = "Unsaved draft"
	name.text_changed.emit(name.text)
	await game.import(database(), decks())
	check(game.collection.showcase and game.menus.get_child(0) == builder and name.text == "Unsaved draft", "the draft survives an import")
	check("The new cards will be used when you leave the deck builder." in words(game.menus), "and the builder says what the cards wait for")
	(part("Stop") as Button).pressed.emit()
	check(game.menus.importing == null and engines() == 1 and not shown("Incoming"), "waiting cards can be cancelled there")
	await game.import(database(), decks())
	game.menus.go("home")
	check(not game.collection.showcase and CardStore.exists(), "leaving the builder brings the new cards")
	game.restore()
	var kept := game.collection.pack.read_draft()
	check(kept != null and kept.name == "Unsaved draft", "the draft is still there with its cards")
	game.collection.pack.keep_draft(null)
	game.menus.go("builder")
	await game.import(database(), decks())
	check(not game.collection.showcase, "without a draft nothing waits")
	game.restore()

## REQ-ING-008, REQ-CORE-004. The enlarged card names its unread lines, but never of a hidden card.
func _unread() -> void:
	await game.start(setup("core-duel", 5, [0, 1], [0]))
	await until(has_choice, "the first choice")
	var state := flow().state
	check(state.gaps.is_empty(), "the showcase set is fully read")
	var id := table().hand[0]
	var c := state.card(id)
	state.gaps = {c.cardDefId: {"status": "PARTIAL", "residue": [{"line": 0, "text": "Made-up line", "tokens": []}]}}
	flow().detail(id)
	await wait(0.6)
	check("Not read: “Made-up line”" in words(game.hud), "the enlarged card names the line")
	await key(KEY_ESCAPE)
	await wait(0.4)
	var covered := c.duplicate(true)
	covered.status = {"faceDown": true}
	check(state.unread(c).size() == 2 and state.unread(covered).is_empty() and state.unread({"objectId": "OBJ_999"}).is_empty(), "a face-down or hidden card tells nothing")
	game.leave()
	await wait(0.5)

## REQ-API-002. The next start opens the cards again, with the receipt.
func _restart() -> void:
	await game.import(database(), decks())
	var receipt := game.collection.receipt
	check(receipt != "" and CardStore.read().get("receipt") == receipt, "the receipt is kept")
	await close_game()
	await open_game()
	check(not game.collection.showcase and game.collection.label == "Lumen" and game.collection.formats.size() > 3, "the cards are there again after a restart")
	check("CHECK" not in game.collection._steps and "TRY" not in game.collection._steps and game.collection.receipt == receipt, "and were not checked again")

## REQ-ING-017. A card update renews the cards, and their saved decks stay, also at the next start.
func _update() -> void:
	game.restore()
	game.menus.go("settings")
	check(not shown("Update"), "the showcase set takes no update")
	await game.import(extra("earlier.fpdb"), decks())
	check(shown("Update") and not shown("Aside"), "imported cards do")
	var pack := game.collection.pack
	var deck := UiTypes.DeckListing.new()
	deck.name = "Kept deck"
	deck.key = "kept"
	deck.local = true
	deck.deck = pack.decks[0].deck
	check(pack.store_deck("core-duel", null, deck) == "", "a deck is saved")
	await game.update_cards(decks())
	check(shown("Problem") and "not a card update" in (part("Problem") as Label).text and not game.collection.showcase, "another file is refused: " + (part("Problem") as Label).text)
	await game.update_cards(extra("lumen.fpup"))
	check(shown("News") and (part("News") as Label).text == "1 card updated." and not shown("Problem"), "the settings say what the update did")
	check(game.collection.label == "Earlier" and CardStore.read().get("database") != FileAccess.get_file_as_bytes(extra("earlier.fpdb")), "the updated database is kept")
	check("Kept deck" in saved(), "with the saved decks")
	await close_game()
	await open_game()
	check(not game.collection.showcase and "Kept deck" in saved(), "and they are there after a restart")
	game.menus.go("settings")
	await game.update_cards(extra("lumen.fpup"))
	check(shown("Problem") and "already have this update" in (part("Problem") as Label).text, "a second time nothing happens")

func extra(name: String) -> String: return ProjectSettings.globalize_path("res://").path_join("../lumen/tests/data").path_join(name)
func saved() -> String: return "\n".join(game.collection.pack.saved_decks().map(func(row: Array) -> String: return row[1].name))

## REQ-NFR-003. Starting without the remembered cards keeps them for the next time.
func _skip() -> void:
	await close_game()
	game = (load("res://game/main.tscn") as PackedScene).instantiate()
	get_tree().root.add_child(game)
	Engine.time_scale = haste
	if not await until(func() -> bool: return game._opening != null, "the opening of the cards"): return
	game.loading.offer_skip()
	check((game.loading.get_node("%Import") as Control).visible and (game.loading.get_node("%Skip") as Control).visible, "the loading screen shows how far it is and offers the showcase set")
	(game.loading.get_node("%Skip") as Button).pressed.emit()
	await until(func() -> bool: return not game._booting, "the menu")
	check(game.collection.showcase and CardStore.exists(), "the game starts with the showcase set and keeps the cards")
	game.restore()
	check(not CardStore.exists(), "the showcase set forgets them although it is in use")

## REQ-API-002, REQ-NFR-003. Whatever is wrong with the kept files, the game starts and says so.
func _damage() -> void:
	for what: String in ["no index", "no receipt", "another deck file", "a changed database", "an index that leads elsewhere"]:
		await game.import(database(), decks())
		await close_game()
		var folder := CardStore.folder()
		var file := func(ending: String) -> String: return folder.path_join(Array(DirAccess.get_files_at(folder)).filter(func(f: String) -> bool: return f.ends_with(ending) and f != CardStore.INDEX)[0])
		match what:
			"no index": DirAccess.remove_absolute(folder.path_join(CardStore.INDEX))
			"no receipt": DirAccess.remove_absolute(file.call(".receipt"))
			"another deck file": _write(file.call(".json"), "{}".to_utf8_buffer())
			"a changed database":
				var bytes := FileAccess.get_file_as_bytes(file.call(".fpdb"))
				bytes[-1] ^= 1
				_write(file.call(".fpdb"), bytes)
			_: _write(folder.path_join(CardStore.INDEX), JSON.stringify({"label": "x", "database": "../".repeat(21) + "a", "decks": 3, "receipt": null}).to_utf8_buffer())
		await open_game()
		check(game.collection.showcase and not CardStore.exists(), "%s: the showcase set opens" % what)
		check((game.menus.get_node("%Error") as Control).visible and "Import the files again" in (game.menus.get_node("%Message") as Label).text, "and the player is told")

## REQ-ING-014. Cards that are whole but don't open may open another time.
func _whole() -> void:
	await game.import(database(), decks())
	await close_game()
	var index: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(CardStore.folder().path_join(CardStore.INDEX)))
	index.decks = CardStore._hash("{}".to_utf8_buffer())
	_write(CardStore.folder().path_join(index.decks + ".json"), "{}".to_utf8_buffer())
	_write(CardStore.folder().path_join(CardStore.INDEX), JSON.stringify(index).to_utf8_buffer())
	await open_game()
	check(game.collection.showcase and CardStore.exists(), "cards that are whole stay on the device")
	check("still on this device" in (game.menus.get_node("%Message") as Label).text, "and the player is told")
	game.restore()

## REQ-API-002. Cards that can't be kept are used all the same.
func _no_room() -> void:
	# A file where the folder should be.
	_write(CardStore.folder(), PackedByteArray([1]))
	game.menus.go("settings")
	await game.import(database(), decks())
	check(not game.collection.showcase and not CardStore.exists(), "cards that can't be kept are used")
	check(shown("Kept") and "Import them again" in (part("Kept") as Label).text and not shown("Problem"), "and the settings say so")
	DirAccess.remove_absolute(CardStore.folder())

func _write(path: String, bytes: PackedByteArray) -> void:
	var file := FileAccess.open(path, FileAccess.WRITE)
	file.store_buffer(bytes)
	file.close()
