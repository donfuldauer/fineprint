# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## Settings survive a restart, damaged files are refused, a match survives a mistake, and the table
## follows the shape of the window.

func test() -> void:
	haste = 4.0
	await open_game()
	await _settings()
	await _damage()
	await _collections()
	await _mistakes()
	await _shapes()

func _settings() -> void:
	game.menus.go("cosmetics")
	var field: LineEdit = game.menus.find_child("YourName", true, false).get_node("%Edit")
	field.text = "Tester"
	game.menus.go("home")
	game.menus.save_loadout({"companion": "", "sleeve": "tidal", "deck": 2})
	var volumes := {"master": 0.3, "music": 0.0, "effects": 1.0, "ambience": 0.25}
	game.menus.save_settings({"volumes": volumes, "speed": 1.4, "text_scale": 1.1, "auto_tap": false, "reduced_motion": true, "display": "window", "window_height": 900, "picture_height": 1080})
	await close_game()
	await restart()
	check(game.save.loadout.name == "Tester" and game.save.loadout.companion == "" and game.save.loadout.sleeve == "tidal" and game.save.loadout.deck == 2, "the loadout survives a restart")
	check(game.save.settings.volumes == volumes and is_equal_approx(game.save.settings.speed, 1.4) and not game.save.settings.auto_tap and game.stage.reduced_motion, "the settings survive a restart")
	check(game.save.settings.display == "window" and game.save.settings.window_height == 900 and game.save.settings.picture_height == 1080, "so do the display and its sizes")
	check("Tester" in words(game.menus) or _reads("Tester"), "the menu greets the player")
	game.menus.save_settings({"text_scale": 1.0, "reduced_motion": false})

func _reads(text: String) -> bool: return game.menus.find_children("*", "LineEdit", true, false).any(func(l: LineEdit) -> bool: return text in l.text) or button(text) != null

func restart() -> void:
	game = (load("res://game/main.tscn") as PackedScene).instantiate()
	game.save = SaveFile.restore()
	get_tree().root.add_child(game)
	Engine.time_scale = haste
	await game.started

func _damage() -> void:
	var good := FileAccess.get_file_as_string(SaveFile.path)
	for bad: String in ["", "{", "[]", "null", '{"loadout": 3, "settings": []}',
			'{"loadout": {"name": 7, "battlefield": "x", "companion": null, "avatar": "../../etc", "styles": {"a": "zzz", "b": "glass"}, "foils": [1], "deck": 1e99}, "settings": {"volumes": {"master": -4, "music": "loud"}, "quality": "best", "text_scale": 99, "speed": null, "auto_pass": 1}}']:
		_write(SaveFile.path, bad.to_utf8_buffer())
		var read := SaveFile.restore()
		var l := read.loadout
		var s := read.settings
		check(l.name == "Wayfarer" and l.battlefield == "auto" and l.avatar == "ixaru" and l.deck in [0, 99] and l.styles in [{}, {"b": "glass"}] and l.foils == {} \
			and s.quality == "auto" and s.speed == 1.0 and s.text_scale in [1.0, 1.4] and s.auto_pass and s.volumes.music == 0.55, "a damaged file gives defaults: " + bad.left(30))
	_write(SaveFile.path, good.to_utf8_buffer())

func _collections() -> void:
	game.menus.go("settings")
	var folder := OS.get_user_data_dir()
	var broken := folder.path_join("broken_%d.fpdb" % OS.get_process_id())
	var list := folder.path_join("broken_%d.json" % OS.get_process_id())
	_write(broken, "nope".to_utf8_buffer())
	for text: String in ["{", '{"decks": []}', '{"decks": [{"name": "A"}]}', '{"decks": [{"name": "A", "deck": {"main": [{"cardDefId": "a", "count": -1}], "sideboard": []}}]}',
			'{"decks": [{"name": "A", "deck": {"main": [{"cardDefId": "a", "count": 60}], "sideboard": []}}]}']:
		_write(list, text.to_utf8_buffer())
		await game.import(broken, list)
		check(game.collection.showcase and (game.menus.find_child("Problem", true, false) as Label).text != "", "refused: " + (game.menus.find_child("Problem", true, false) as Label).text)
	await game.import(folder.path_join("nowhere.fpdb"), list)
	check(game.collection.showcase, "a missing file is refused")
	await game.import(ProjectSettings.globalize_path(Collection.DATABASE), ProjectSettings.globalize_path(Collection.PACK))
	check(not game.collection.showcase and game.collection.label == "Lumen" and game.collection.formats.size() > 3, "an own collection opens")
	check(game.collection.formats.any(func(f: UiTypes.FormatInfo) -> bool: return f.id == "subgame"), "with every format that takes its decks")
	game.menus.restore_requested.emit()
	check(game.collection.showcase and game.collection.host.is_inside_tree(), "and the showcase set comes back")
	for path in [broken, list]: DirAccess.remove_absolute(path)

func _mistakes() -> void:
	await game.start(setup("raid-boss", 1, [0, 1], [0]))
	await game.start(setup("multiplayer", 1, [0, 1], [0]))
	check(game.menus.visible and (game.menus.get_node("%Error") as Control).visible, "a match that cannot start explains itself: " + (game.menus.get_node("%Message") as Label).text)
	await game.start(setup("core-duel", 5, [0, 1], [0]))
	await until(has_choice, "the first choice")
	expected.append("The match stopped")
	flow().decision.confirm()
	await until(has_choice, "the next choice")
	flow()._send({"nonsense": 1})
	await wait(0.3)
	await until(has_choice, "the same choice again")
	check(not flow().state.over, "a refused answer asks again")
	flow()._break("A made-up failure")
	await wait(1.0)
	check(flow().state.over and "The rules engine stopped" in words(game.hud), "a failure of the engine ends the match with a word")
	await push("Main menu")
	await wait(0.5)
	check(game.menus.visible, "and the menu is there")

func _shapes() -> void:
	await game.start(setup("core-duel", 5, [0, 1], [0]))
	await until(has_choice, "the first choice")
	var window := get_tree().root
	window.size = Vector2i(390, 844)
	await wait(0.6)
	check(table().tall and table().layout.shape == table().narrow, "a tall window gets the tall table")
	window.size = Vector2i(1280, 720)
	await wait(0.6)
	check(not table().tall and table().layout.shape == table().wide, "and a wide one the wide table")

func _write(path: String, bytes: PackedByteArray) -> void:
	var file := FileAccess.open(path, FileAccess.WRITE)
	file.store_buffer(bytes)
	file.close()
