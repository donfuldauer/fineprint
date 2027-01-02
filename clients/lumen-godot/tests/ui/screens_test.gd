# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Opens every screen of the menus and the HUD at several window sizes, drives them with the keyboard
## and a pad, and checks signals, names for screen readers and that nothing leaves the window.
## godot --headless --path . --script res://tests/ui/screens_test.gd

const ROOMS: Array[Vector2i] = [Vector2i(1280, 720), Vector2i(390, 844), Vector2i(844, 390), Vector2i(1024, 768), Vector2i(3840, 2160)]
var _failed := 0
var _count := 0
var _got: Array = []

func check(what: String, ok: bool, more: Variant = "") -> void:
	_count += 1
	if ok: return
	_failed += 1
	print("FAIL ", what, " ", more)

func settle(frames := 3) -> void: for i in frames: await process_frame

func key(code: Key) -> void:
	for down: bool in [true, false]:
		var e := InputEventKey.new()
		e.keycode = code
		e.physical_keycode = code
		e.pressed = down
		root.push_input(e)
	await settle(1)

func pad(button: JoyButton) -> void:
	for down: bool in [true, false]:
		var e := InputEventJoypadButton.new()
		e.button_index = button
		e.pressed = down
		root.push_input(e)
	await settle(1)

## Every control that takes the focus has a name and stays inside the window from left to right.
func inspect(where: String, node: Node) -> void:
	var wide := root.get_visible_rect().size.x
	for b in UiKit.buttons(node):
		if not b.is_visible_in_tree(): continue
		check("name " + where, b.accessibility_name != "" or (b as Button).text != "", b.get_path())
		var r := b.get_global_rect()
		var inside := b.get_parent()
		while inside and not (inside is ScrollContainer and (inside as ScrollContainer).horizontal_scroll_mode != ScrollContainer.SCROLL_MODE_DISABLED): inside = inside.get_parent()
		if inside == null: check("inside " + where, r.position.x >= -2 and r.end.x <= wide + 2, [node.get_path_to(b), r, wide])

func _initialize() -> void:
	await process_frame
	UiKit.still = true
	UiKit.glyph = func(_s: String, _n: int) -> Texture2D: return null
	UiKit.portrait = func(_f: CardFace, _w: int) -> Texture2D: return null
	await _menus()
	await _choices()
	await _hud()
	print("ALL PASS (%d checks)" % _count if _failed == 0 else "%d of %d checks failed" % [_failed, _count])
	# A lambda in a static variable must not outlive this script.
	UiKit.portrait = Callable()
	UiKit.glyph = Callable()
	quit(mini(_failed, 1))

func _open_menus(state: UiTypes.MenuState) -> Menus:
	var menus := (load("res://ui/menus.tscn") as PackedScene).instantiate() as Menus
	root.add_child(menus)
	state.settings.reduced_motion = true
	menus.show_screen("home", state)
	return menus

func _menus() -> void:
	for scale: float in [1.0, 1.4]: for room in ROOMS:
		root.size = room
		var state := UiSamples.menu()
		state.settings.text_scale = scale
		state.resumable = true
		var menus := _open_menus(state)
		for id: String in Menus.PAGES:
			menus.go(id)
			await settle()
			inspect("%s %s x%.1f" % [id, room, scale], menus)
			if id != "play": continue
			# The format for the most players has a long row of numbers.
			(menus.find_child("Formats", true, false) as Segments).buttons[1].pressed.emit()
			await settle()
			inspect("many players %s x%.1f" % [room, scale], menus)
		menus.queue_free()
	await settle(4)
	root.size = ROOMS[0]
	var menus := _open_menus(UiSamples.menu())
	await settle()
	menus.previewed.connect(func(what: Dictionary) -> void: _got.append(what))
	menus.start_requested.connect(func(setup: UiTypes.MatchSetup) -> void: _got.append(setup))
	menus.loadout_changed.connect(func(l: UiTypes.Loadout) -> void: _got.append(l))
	menus.settings_changed.connect(func(s: UiTypes.Settings) -> void: _got.append(s))
	# Home: the first line has the focus, arrows and Enter work.
	check("home focus", root.gui_get_focus_owner() is MenuChoice and (root.gui_get_focus_owner() as MenuChoice).title == "Play")
	await key(KEY_DOWN)
	check("home down", (root.gui_get_focus_owner() as MenuChoice).title == "Gallery")
	await pad(JOY_BUTTON_DPAD_UP)
	check("home pad up", (root.gui_get_focus_owner() as MenuChoice).title == "Play")
	await pad(JOY_BUTTON_A)
	check("open play", menus.screen == "play", menus.screen)
	check("play focus", root.gui_get_focus_owner() is PrimaryButton)
	await _play(menus)
	menus.go("settings")
	await settle()
	var row: SlideRow = menus.find_child("Music", true, false)
	_got.clear()
	(row.get_node(^"%Bar") as HSlider).value = 0.35
	check("volume", _got.size() == 1 and is_equal_approx((_got[0] as UiTypes.Settings).volumes.music, 0.35), _got)
	_got.clear()
	var resolution: Segments = menus.find_child("Resolution", true, false)
	check("sizes on a full screen", resolution.texts[0] == "Auto" and resolution.texts[-1] == "Native", resolution.texts)
	(menus.find_child("Display", true, false) as Segments).buttons[2].pressed.emit()
	(menus.find_child("Display", true, false) as Segments).buttons[2].button_pressed = true
	await settle()
	check("windowed", not _got.is_empty() and (_got[-1] as UiTypes.Settings).display == "window", _got)
	check("sizes of a window", "Native" not in resolution.texts, resolution.texts)
	# The stops that are off at first.
	for pair: Array in [["OrderGraveyard", "order_graveyard"], ["StopOwnSpell", "stop_own_spell"], ["StopEndStep", "stop_end_step"]]:
		check("off at first " + pair[1], menus.state.settings.get(pair[1]) == false)
		_got.clear()
		(menus.find_child(pair[0], true, false) as BaseButton).button_pressed = true
		check("toggle " + pair[1], not _got.is_empty() and (_got[-1] as UiTypes.Settings).get(pair[1]) == true, _got)
	await _import(menus)
	await key(KEY_ESCAPE)
	check("escape", menus.screen == "home")
	menus.exit_requested.connect(func() -> void: _got.append("exit"))
	var exit := menus.find_children("*", "MenuChoice", true, false).filter(func(c: MenuChoice) -> bool: return c.title == "Exit")
	check("exit in the menu", exit.size() == 1)
	if exit: (exit[0] as MenuChoice).pressed.emit()
	check("exit asked", _got[-1] is String, _got)
	await _gallery(menus)
	await _unread(menus)
	menus.go("cosmetics")
	await settle()
	_got.clear()
	var friends: Node = menus.find_child("Companions", true, false).get_node(^"%Grid")
	(friends.get_child(4) as UiButton).pressed.emit()
	check("no companion", (_got[0] as UiTypes.Loadout).companion == "" and _got[1].companion == "" and _got[1].screen == "cosmetics", _got)
	_portraits(menus)
	menus.error("Something [b]went[/b] wrong")
	check("error", (menus.get_node(^"%Error") as Control).visible)
	menus.hide_menus()
	check("hidden", not menus.visible)
	menus.queue_free()
	await settle(4)

func _play(menus: Menus) -> void:
	menus.save_loadout({"battlefield": "auto"})
	_got.clear()
	var decks: Node = menus.find_child("Shelf", true, false)
	(decks.get_child(2) as UiButton).grab_focus()
	await key(KEY_RIGHT)
	check("deck by arrow", (decks.get_child(3) as UiButton).button_pressed and menus.plan.seats[0].deck == 3 and menus.state.loadout.deck == 3)
	check("deck preview", _got.any(func(w: Variant) -> bool: return w is Dictionary and w.get("battlefield") == "meridian"), _got)
	var level: Segments = menus.find_child("Seats", true, false).get_child(0).get_node(^"%Level")
	level.buttons[2].pressed.emit()
	var edit: LineEdit = menus.find_child("Seed", true, false).get_node(^"%Edit")
	var start: PrimaryButton = menus.find_child("Start", true, false)
	edit.text = "12x"
	edit.text_changed.emit("12x")
	check("bad seed", start.disabled)
	edit.text = "9223372036854775807"
	edit.text_changed.emit(edit.text)
	check("large seed", not start.disabled)
	_got.clear()
	start.pressed.emit()
	var setup := _got[0] as UiTypes.MatchSetup
	check("start", setup.format == "core-duel" and setup.seed == 9223372036854775807 and setup.seats.size() == 2 and setup.seats[0].human and setup.seats[0].deck == 3 and not setup.seats[1].human and setup.seats[1].difficulty == "archmage" and setup.battlefield == "auto", inst_to_dict(setup))
	check("one game at first", setup.best_of == 1)
	(menus.find_child("Length", true, false) as Segments).buttons[1].pressed.emit()
	_got.clear()
	start.pressed.emit()
	check("best of three", menus.state.loadout.best_of == 3 and (_got[0] as UiTypes.MatchSetup).best_of == 3)
	var formats: Segments = menus.find_child("Formats", true, false)
	formats.buttons[1].pressed.emit()
	await settle()
	check("format", menus.plan.format == "core-free-for-all" and menus.plan.seats.size() == 3 and menus.plan.seats[0].deck == 3 and menus.plan.seats[1].difficulty == "archmage")
	check("no match length for three", not (menus.find_child("LengthRow", true, false) as Control).visible)
	(menus.find_child("Players", true, false) as Segments).buttons[1].pressed.emit()
	await settle()
	check("players", menus.plan.seats.size() == 4 and menus.find_child("Seats", true, false).get_child_count() == 3)

## What the labels of a part say.
func _words(of: Node) -> String:
	return "\n".join(of.find_children("*", "Label", true, false).filter(func(l: Label) -> bool: return l.is_visible_in_tree()).map(func(l: Label) -> String: return l.text))

## REQ-NFR-003. Steps, numbers and the way out of an import, without building the page again.
func _import(menus: Menus) -> void:
	var page := menus.get_child(0)
	var now := UiTypes.ImportProgress.new()
	now.steps = ["Reading the files", "Reading the cards", "Checking your decks"]
	now.current = 1
	now.unit = "cards"
	UiKit.by_keyboard = true
	(menus.find_child("Import", true, false) as Button).disabled = false
	(menus.find_child("Import", true, false) as Button).grab_focus()
	menus.show_import(now)
	var bar: ProgressBar = menus.find_child("ImportBar", true, false)
	var cancel: Button = menus.find_child("Cancel", true, false)
	check("import shows", bar.is_visible_in_tree() and cancel.has_focus() and "Step 2 of 3: Reading the cards" in _words(page), _words(page))
	check("import bar has a name", bar.accessibility_name != "")
	# Less motion is on.
	check("import without motion", not bar.indeterminate and bar.value == 0)
	UiKit.still = false
	menus.show_import(now)
	check("import of unknown length", bar.indeterminate)
	UiKit.still = true
	var row: Node = menus.find_child("Steps", true, false).get_child(0)
	now.done = 12345
	now.total = 36668
	menus.show_import(now)
	check("import counts", "12,345 of 36,668 cards" in _words(page) and bar.value == 12345 and bar.max_value == 36668, _words(page))
	check("import keeps the page", menus.get_child(0) == page and is_instance_valid(row) and row.is_inside_tree() and cancel.has_focus())
	for room in ROOMS:
		root.size = room
		await settle()
		inspect("import %s" % room, menus)
	root.size = ROOMS[0]
	await settle()
	menus.import_cancelled.connect(func() -> void: _got.append("cancel"))
	(menus.find_child("Cancel", true, false) as Button).pressed.emit()
	check("import cancels", _got[-1] is String and _got[-1] == "cancel", _got)
	# Another visit shows it again.
	menus.go("home")
	menus.go("settings")
	check("import is still there", (menus.find_child("Progress", true, false) as Control).visible)
	menus.import_finished("A made-up problem", "A made-up note")
	check("no update for the showcase set", not (menus.find_child("Update", true, false) as Control).visible)
	menus.state.imported = true
	menus.state.aside = 1446
	menus.update_state(menus.state)
	menus.import_finished("", "", UiWords.changes({"replaced": 1446, "added": 1}))
	check("import takes updates", (menus.find_child("Update", true, false) as Control).visible and "1,446 cards need a card update" in _words(menus) and "1,446 cards updated, 1 new card added." in _words(menus), _words(menus))
	for room in ROOMS:
		root.size = room
		await settle()
		inspect("update %s" % room, menus)
	root.size = ROOMS[0]
	await settle()
	menus.state.imported = false
	menus.state.aside = 0
	menus.update_state(menus.state)
	menus.import_finished("A made-up problem", "A made-up note")
	check("import ends", not (menus.find_child("Progress", true, false) as Control).visible and "A made-up problem" in _words(menus) and "A made-up note" in _words(menus) and not (menus.find_child("Restore", true, false) as Button).disabled)

## REQ-ING-008. Unread cards of the chosen decks, and the lines on the enlarged card.
func _unread(menus: Menus) -> void:
	var one := menus.state.cards[0]
	var two := menus.state.cards[1]
	var gap := {"status": "PARTIAL", "residue": [{"line": 0, "text": "[b]Made-up[/b] {G}\nline"}]}
	var calls: Array[PackedInt32Array] = []
	menus.state.card_gaps = func(ids: PackedStringArray) -> Dictionary: return {one.id: gap} if one.id in ids else {}
	# The answer for the first choice is the slowest.
	menus.state.deck_gaps = func(_format: String, choices: PackedInt32Array) -> Dictionary:
		calls.append(choices)
		if calls.size() > 1: return {one.id: gap}
		await settle(6)
		return {one.id: gap, two.id: gap}
	menus.go("play")
	menus.plan.seats[0].deck = 0 if menus.plan.seats[0].deck else 1
	menus.get_child(0).call(&"_say")
	await settle(10)
	var note: UiButton = menus.find_child("Unread", true, false)
	check("asked for both choices", calls.size() == 2 and calls[0] != calls[1], calls)
	check("one unread card", note.is_visible_in_tree() and _words(note).begins_with("1 card in these decks is not fully read."), _words(note))
	check("unread cards hold nothing up", not (menus.find_child("Start", true, false) as Button).disabled)
	for room in ROOMS:
		root.size = room
		await settle()
		inspect("unread %s" % room, menus)
	root.size = ROOMS[0]
	await settle()
	(menus.find_child("Unread", true, false) as UiButton).pressed.emit()
	await settle()
	var sheet := menus.get_child(-1)
	check("list of unread cards", sheet is GapSheet and one.name in _words(sheet) and "Not read: “[b]Made-up[/b] {G}\nline”" in _words(sheet), _words(sheet))
	inspect("list of unread cards", sheet)
	await key(KEY_ESCAPE)
	calls.clear()
	menus.state.deck_gaps = func(_format: String, _choices: PackedInt32Array) -> Dictionary: return {one.id: gap, two.id: gap}
	menus.render("play")
	check("two unread cards", _words(menus.find_child("Unread", true, false)) == "2 cards in these decks are not fully read. Those lines do nothing.", _words(menus))
	# The gallery asks for each card that it opens.
	var faces: Array[CardFace] = [one, two]
	menus.filter = Menus.Filter.new()
	menus.go("gallery")
	menus.open_card(one.id)
	var detail := menus.get_child(-1) as DetailSheet
	check("unread lines in the gallery", "Made-up" in _words(detail) and "Not fully read" in _words(detail) and "Right now" not in _words(detail), _words(detail))
	detail.dismiss()
	var browse := DetailSheet.show_card(menus, one, [], faces, 0, false, func(face: CardFace) -> PackedStringArray: return ["Made-up"] if face == one else [])
	check("a card with unread lines", "Made-up" in _words(browse))
	browse.step(1)
	check("the next card has its own", "Made-up" not in _words(browse), _words(browse))
	browse.dismiss()
	menus.state.card_gaps = Callable()
	menus.state.deck_gaps = Callable()

## Lumen's own faces are offered, whatever cards are loaded.
func _portraits(menus: Menus) -> void:
	var names := Portraits.names()
	var faces: Array[Node] = menus.find_child("Portraits", true, false).find_children("*", "Ware", true, false)
	check("every portrait", names.size() > 40 and faces.map(func(w: Ware) -> String: return w.accessibility_name) == names.values(), faces.size())
	check("painted", faces.all(func(w: Ware) -> bool: return (w.get_node(^"%Picture") as ArtPicture).texture != null))
	_got.clear()
	(faces[names.keys().find("ember_fox")] as Ware).pressed.emit()
	check("portrait chosen", (_got[0] as UiTypes.Loadout).avatar == "ember_fox", _got)
	check("free faces", Portraits.pick_free(["ixaru", "ash_smith"], []) == "ixaru" and Portraits.pick_free(["ixaru", "ash_smith"], ["ixaru"]) == "ash_smith" \
		and Portraits.pick_free(["", "gone"], names.keys().slice(0, 3)) == names.keys()[3])
	for id in (load("res://game/match/seats.tres") as MatchSeats).faces: check("face " + id, Portraits.has(id))

func _gallery(menus: Menus) -> void:
	menus.go("gallery")
	await settle(5)
	var wall: Node = menus.find_child("Wall", true, false)
	(menus.find_child("Search", true, false) as SearchField).typed.emit("trample")
	var shown := wall.get_children().filter(func(c: Control) -> bool: return c.visible)
	check("search", shown.size() > 0 and shown.size() < menus.state.cards.size(), shown.size())
	_got.clear()
	var face := (shown[0] as WallCell).face
	(shown[0] as WallCell).pressed.emit()
	await settle()
	var sheets := menus.get_children().filter(func(c: Node) -> bool: return c is DetailSheet)
	check("detail", sheets.size() == 1 and _got[0].card == face)
	inspect("detail", sheets[0])
	(sheets[0] as DetailSheet)._apply("comic", true)
	check("treatment", menus.state.loadout.styles[face.id] == "comic" and menus.state.loadout.foils[face.id] == true)
	await key(KEY_ESCAPE)
	check("close detail", menus.screen == "gallery" and not menus.get_children().any(func(c: Node) -> bool: return c is DetailSheet) and _got[-1].card == null, _got.back())

## Every kind of choice in the smallest and largest rooms: the main button has room for its words and the panel fits the window.
func _choices() -> void:
	for scale: float in [1.0, 1.4]: for room in ROOMS:
		root.size = room
		UiKit.text_scale = scale
		var hud := (load("res://ui/hud.tscn") as PackedScene).instantiate() as Hud
		root.add_child(hud)
		hud.update_state(UiSamples.table(1))
		for kind: String in UiSamples.data.samples:
			var panel := ChoicePanel.create(UiSamples.request(kind), UiSamples.context(func(_a: Variant) -> void: pass))
			hud.decision(panel)
			await settle()
			var where := "%s %s x%.1f" % [kind, room, scale]
			inspect(where, panel)
			var primary := panel.part("Primary") as PrimaryButton
			if primary.is_visible_in_tree():
				var text := primary.get_node(^"%Text") as Label
				check("words " + where, text.get_theme_font(&"font").get_string_size(text.text, HORIZONTAL_ALIGNMENT_LEFT, -1, text.get_theme_font_size(&"font_size")).x <= text.size.x + 1, [text.text, text.size])
				var view := root.get_visible_rect().size
				check("below " + where, primary.get_global_rect().end.y <= view.y + 1 and primary.get_global_rect().position.y >= 0, primary.get_global_rect())
			hud.decision(null)
		hud.queue_free()
		await settle()

func _press(node: Node, label: String) -> void:
	for b in UiKit.buttons(node): if b.accessibility_name == label or (b is Button and (b as Button).text == label):
		b.pressed.emit()
		return
	check("button " + label, false)

## Cards change places between two games, and only a legal deck goes on.
func _sideboard(hud: Hud) -> void:
	for scale: float in [1.0, 1.4]: for room in ROOMS:
		root.size = room
		UiKit.text_scale = scale
		hud.sideboard(UiSamples.sideboard())
		await settle(4)
		inspect("sideboard %s x%.1f" % [room, scale], hud)
		_press(hud, "Leave the match")
		await settle()
	root.size = ROOMS[0]
	UiKit.text_scale = 1.0
	_got.clear()
	var ask := UiSamples.sideboard()
	ask.check = func(deck: Dictionary) -> Dictionary: return {"valid": deck.sideboard.size() == 2, "errors": [{"code": "SIZE", "message": "one more"}]}
	var run := func() -> void: _got.append(await hud.sideboard(ask))
	run.call()
	await settle()
	var sheet: SideboardSheet = hud.get_children().filter(func(c: Node) -> bool: return c is SideboardSheet)[0]
	var start: PrimaryButton = sheet.get_node(^"%Start")
	var moth := UiSamples.face("mourning_moth").name
	_press(sheet, "Move one %s to the sideboard" % moth)
	await settle()
	check("not legal", start.disabled and "one more" in _words(sheet), _words(sheet))
	_press(sheet, "Reset to original deck")
	await settle()
	check("legal again", not start.disabled and "Main deck · 20" in _words(sheet), _words(sheet))
	var spare := UiSamples.face("kaida_nine").name
	_press(sheet, "Move one %s to the main deck" % spare)
	await settle()
	(sheet.get_node(^"%Who") as Segments).buttons[1].pressed.emit()
	start.pressed.emit()
	await settle()
	check("answer", _got.size() == 1 and _got[0].first == false and _got[0].deck.main.size() == 6 and {"cardDefId": "kaida_nine", "count": 1} in _got[0].deck.sideboard, _got)
	# Two people share the device.
	_got.clear()
	ask.cover = true
	run.call()
	await settle()
	check("covered", "Main deck" not in _words(hud))
	for b in UiKit.buttons(hud): if b is PrimaryButton and (b as PrimaryButton).title == "Show my deck": b.pressed.emit()
	await settle()
	check("uncovered", "Main deck" in _words(hud))
	_press(hud, "Leave the match")
	await settle()
	check("left", _got == [{}], _got)

func _hud() -> void:
	for scale: float in [1.0, 1.4]: for room in ROOMS:
		root.size = room
		for foes: int in [1, 2, 3]:
			UiKit.text_scale = scale
			var hud := (load("res://ui/hud.tscn") as PackedScene).instantiate() as Hud
			root.add_child(hud)
			var state := UiSamples.table(foes)
			state.stack = UiSamples.stack()
			hud.update_state(state)
			hud.decision(ChoicePanel.create(UiSamples.request("CHOOSE_TARGETS"), UiSamples.context(func(_a: Variant) -> void: pass)))
			await settle(4)
			var where := "hud %s x%.1f %d foes" % [room, scale, foes]
			inspect(where, hud)
			var view := root.get_visible_rect().size
			var dock := (hud.get_node(^"%Dock") as Control).get_global_rect()
			check("dock " + where, dock.position.y >= 0 and dock.end.y <= view.y + 1, dock)
			var gap := hud.insets()
			check("insets " + where, gap.right > 0 or gap.bottom > 0, gap)
			for s in state.seats:
				var at := hud.anchor(s.id)
				check("anchor " + where, Rect2(Vector2.ZERO, view).has_point(at), [s.id, at])
			hud.queue_free()
	await settle(4)
	root.size = ROOMS[0]
	UiKit.text_scale = 1.0
	var hud := (load("res://ui/hud.tscn") as PackedScene).instantiate() as Hud
	root.add_child(hud)
	var state := UiSamples.table(1)
	hud.update_state(state)
	await settle()
	for s: Signal in [hud.menu_requested, hud.concede_requested, hud.reveal_requested, hud.rematch_requested]: s.connect(func() -> void: _got.append(s.get_name()))
	for s: Signal in [hud.auto_pass_requested, hud.player_pressed, hud.emote_requested]: s.connect(func(v: Variant) -> void: _got.append([s.get_name(), v]))
	hud.zone_pressed.connect(func(p: String, z: String) -> void: _got.append([p, z]))
	_got.clear()
	await key(KEY_L)
	check("log key", (hud.get_node(^"%Log") as Control).visible)
	await key(KEY_ESCAPE)
	check("log escape", not (hud.get_node(^"%Log") as Control).visible)
	var foe: PlayerPlate = hud.get_node(^"%Foes").get_child(0)
	(foe.get_node(^"%Face") as UiButton).pressed.emit()
	(foe.get_node(^"%Graveyard") as UiButton).pressed.emit()
	(hud.get_node(^"%Wheel").get_child(2) as UiButton).pressed.emit()
	(hud.get_node(^"%Auto") as UiButton).pressed.emit()
	check("signals", _got == [[&"player_pressed", foe.seat.id], [foe.seat.id, "graveyard"], [&"emote_requested", "gasp"], [&"auto_pass_requested", not state.auto_pass]], _got)
	state.seats[1].life -= 5
	hud.update_state(state)
	check("life in place", (foe.get_node(^"%LifeText") as Label).text == str(state.seats[1].life))
	# REQ-CORE-004. The replay holds every hidden card, so only the end of the match offers it.
	hud.replay_requested.connect(func() -> void: _got.append("replay"))
	hud.open_menu()
	await settle()
	check("no replay during a match", not UiKit.buttons(hud).any(func(b: BaseButton) -> bool: return b is Button and (b as Button).text == "Save replay"))
	await key(KEY_ESCAPE)
	var result := UiTypes.GameOver.new()
	result.title = "Victory"
	hud.game_over(result)
	await settle()
	_got.clear()
	for b in UiKit.buttons(hud): if b is Button and (b as Button).text == "Save replay": b.pressed.emit()
	check("replay after a match", _got == ["replay"], _got)
	hud.game_over(null)
	await settle()
	result.score = "You lead 1–0"
	result.goes_on = true
	hud.game_over(result)
	await settle()
	check("next game", "You lead 1–0" in _words(hud) and UiKit.buttons(hud).any(func(b: BaseButton) -> bool: return b is PrimaryButton and (b as PrimaryButton).title == "Next game"))
	hud.game_over(null)
	await settle()
	await _sideboard(hud)
	# The match menu, and the question before conceding.
	_got.clear()
	hud.open_menu()
	await settle()
	await key(KEY_ESCAPE)
	check("menu closes", not hud.get_children().any(func(c: Node) -> bool: return c is UiSheet))
	state.can_concede = true
	hud.update_state(state)
	hud.open_menu()
	(hud.get_child(-1).get_node(^"%Concede") as UiButton).pressed.emit()
	check("asks first", _got.is_empty() and hud.get_child(-1) is AskSheet)
	(hud.get_child(-1).get_node(^"%Yes") as UiButton).pressed.emit()
	check("concedes", _got == [&"concede_requested"], _got)
	# The cover between two people holds against Escape.
	_got.clear()
	hud.handoff("Tamsin")
	await settle()
	await key(KEY_ESCAPE)
	check("cover stays", hud.get_child(-1) is HandoffSheet)
	await key(KEY_ENTER)
	check("reveal", _got == [&"reveal_requested"] and not hud.get_child(-1) is HandoffSheet, _got)
	# REQ-ING-008. Many notes don't push the unread lines out.
	hud.inspect(UiSamples.face("kaida_nine"), Vector2(400, 300), ["1", "2", "3", "4", "5", "6"], ["Made-up line"])
	check("unread lines beside the pointer", "Made-up line" in _words(hud.get_node(^"%Inspect")), _words(hud.get_node(^"%Inspect")))
	hud.inspect(null)
	hud.detail(UiSamples.face("kaida_nine"), ["Tapped"], ["Made-up line"])
	check("unread lines of the enlarged card", "Made-up line" in _words(hud.get_child(-1)))
	(hud.get_child(-1) as UiSheet).dismiss()
	# Hostile names stay plain text.
	state.log.append({"id": 9999, "text": "[url=x]Bob[/url] casts {G}", "tone": "mine"})
	hud.update_state(state)
	check("no markup", (hud.get_node(^"%TickerText") as RichTextLabel).get_parsed_text().begins_with("[url=x]Bob[/url]"), (hud.get_node(^"%TickerText") as RichTextLabel).get_parsed_text())
	hud.queue_free()
	await settle(4)
