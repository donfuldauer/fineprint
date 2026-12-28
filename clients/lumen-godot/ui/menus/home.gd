# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage

const CHOICE := preload("res://ui/menus/menu_choice.tscn")
var _choices: Array[MenuChoice] = []

func build() -> void:
	var rows: Array[Array] = [["Play", "Choose a deck and take a seat", "swords", menus.go.bind("play")], ["Gallery", UiKit.plural(state.cards.size(), "card") + " in five treatments", "library", menus.go.bind("gallery")],
		["Atelier", "Table, companion, sleeve, portrait", "spark", menus.go.bind("cosmetics")], ["Learn", "Your first turn and every keyword", "book", menus.go.bind("help")], ["Settings", "Sound, picture and comfort", "gear", menus.go.bind("settings")]]
	if state.formats and state.store_deck.is_valid():
		rows.insert(2, ["Deck builder", "Build, import or edit a deck", "library", menus.go.bind("builder")])
	# Phones and browsers close their apps themselves.
	if OS.has_feature("pc"): rows.append(["Exit", "Close the game", "close", menus.exit_requested.emit])
	if state.resumable: rows.push_front(["Resume", "Return to the match in progress", "play", menus.resume_requested.emit])
	for i in rows.size():
		var c := (CHOICE.instantiate() as MenuChoice).fill(rows[i][0], rows[i][1], rows[i][2], i == 0)
		c.pressed.connect(rows[i][3])
		_choices.append(c)
		(%First if i == 0 else %Rest).add_child(c)
		UiKit.enter(c, 0.12 + i * 0.06, Vector2(-26, 0), 0.7)
	for i in rows.size():
		_choices[i].focus_neighbor_top = _choices[i].get_path_to(_choices[posmod(i - 1, rows.size())])
		_choices[i].focus_neighbor_bottom = _choices[i].get_path_to(_choices[(i + 1) % rows.size()])
	(%Who as UiButton).named("Your profile: " + (state.loadout.name if state.loadout.name else "Player"))
	(%Who as UiButton).pressed.connect(menus.go.bind("cosmetics"))
	_profile()
	for i in %Letters.get_child_count(): UiKit.enter(%Letters.get_child(i), i * 0.07, Vector2(0, 18), 1.1)
	(%Crest as Control).set_instance_shader_parameter(&"moving", 0.0 if UiKit.still else 1.0)

func sync() -> void: _profile()

func _profile() -> void:
	(%Avatar as ArtPicture).slug = state.loadout.avatar
	(%Avatar as ArtPicture).portrait()
	(%Player as Label).text = state.loadout.name if state.loadout.name else "Player"
	(%Collection as Label).text = state.collection

func fit() -> void:
	var narrow := UiKit.narrow(self)
	var low := UiKit.low(self)
	(%Wide as Control).visible = not narrow
	(%Narrow as Control).visible = narrow
	var x := 22.4 if narrow else clampf(size.x * 0.055, 19.2, 112.0)
	var y := 12.8 if low else clampf(size.y * 0.05, 16.0, 64.0)
	var pad := %Pad as Control
	pad.add_theme_constant_override(&"margin_left", int(x))
	pad.add_theme_constant_override(&"margin_right", int(x))
	pad.add_theme_constant_override(&"margin_top", 32 if narrow and not low else int(y))
	pad.add_theme_constant_override(&"margin_bottom", 19 if narrow else int(y))
	var column := %Column as Control
	column.custom_minimum_size.x = size.x - x * 2.0 if narrow else minf(480.0, size.x * 0.6) if low else minf(432.0, size.x - x * 2.0)
	column.add_theme_constant_override(&"separation", 8 if low else int(clampf(size.y * 0.034, 12.8, 38.4)))
	(%Brand as Control).size_flags_horizontal = SIZE_EXPAND | (SIZE_SHRINK_CENTER if narrow and not low else SIZE_SHRINK_BEGIN)
	# On a low screen the profile moves up beside the name of the game.
	var home: Node = %Head if low else %Column
	if %Who.get_parent() != home: %Who.reparent(home, false)
	(%Under as Control).visible = not narrow
	(%Motto as Control).visible = not low
	(%Crest as Control).visible = not low
	var letter := 43.0 if low else clampf(size.x * 0.17, 48.0, 80.0) if narrow else clampf(size.y * 0.115, 48.0, 102.4)
	(%Letters as Control).add_theme_constant_override(&"separation", int(letter * 0.1))
	for l: Label in %Letters.get_children():
		UiKit.tight(l, int(letter), 0.95)
		l.set_instance_shader_parameter(&"height", letter * 0.95)
		l.set_instance_shader_parameter(&"width", letter)
	(%Rest as AutoGrid).columns = 2 if low else 1
	for c in _choices: c.fit(size.y, low)

func first_focus() -> Control: return _choices[0]
