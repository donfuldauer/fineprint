# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage
## Every card of the collection, with filters.

const TYPES: Array[String] = ["CREATURE", "INSTANT", "SORCERY", "ENCHANTMENT", "ARTIFACT", "LAND"]
const RARITIES: Array[String] = ["common", "uncommon", "rare", "mythic"]
const PIPS: Array[String] = ["#a9a6b2", "#8ed0e8", "#f0c257", "#ff7440"]
const COLORS: Array[String] = ["W", "U", "B", "R", "G", "C"]

const PAGE := 96
var _offset := 0
var _cells: Dictionary[String, WallCell] = {}
var _shown: Array[CardFace] = []
var _filter: Menus.Filter

func build() -> void:
	(%BuildDeck as UiButton).visible = not state.formats.is_empty() and state.store_deck.is_valid()
	(%BuildDeck as UiButton).pressed.connect(menus.go.bind("builder"))
	_filter = menus.filter
	%Prev.pressed.connect(_page.bind(-PAGE))
	%Next.pressed.connect(_page.bind(PAGE))
	(%Search as SearchField).setup("Search cards", "Name, type or rules text").typed.connect(func(text: String) -> void:
		_filter.text = text
		_sift())
	(%Search as SearchField).text = _filter.text
	for c in COLORS:
		var b := UiButton.new()
		b.theme_type_variation = &"GemButton"
		b.toggle_mode = true
		b.sfx = "ui.toggle"
		b.grow = 1.1
		b.icon = UiKit.symbol(c, 26, self)
		b.expand_icon = true
		b.icon_alignment = HORIZONTAL_ALIGNMENT_CENTER
		b.add_theme_constant_override(&"icon_max_width", 26)
		for ink: String in ["normal", "hover", "pressed", "hover_pressed", "focus"]: b.add_theme_color_override("icon_%s_color" % ink, Color.WHITE)
		b.least = Vector2(35.2, 35.2)
		b.named(UiKit.symbol_name(c), true)
		b.button_pressed = c in _filter.colors
		b.modulate.a = 1.0 if b.button_pressed else 0.62
		b.toggled.connect(func(on: bool) -> void:
			if on: _filter.colors.append(c)
			else: _filter.colors.erase(c)
			b.modulate.a = 1.0 if on else 0.62
			_sift())
		%Colors.add_child(b)
	var types := TYPES.filter(func(t: String) -> bool: return state.cards.any(func(f: CardFace) -> bool: return t in f.types))
	for pills: Segments in [%Types, %Rarities]:
		pills.wrap = UiKit.narrow(self)
		if pills.wrap: pills.size_flags_horizontal = SIZE_EXPAND_FILL
	(%Types as Segments).setup("Card type", ["All"] + types.map(func(t: String) -> String: return t.capitalize()), [""] + types, _filter.type).chosen.connect(func(v: Variant) -> void:
		_filter.type = v
		_sift())
	var pips: Array[Texture2D] = [null]
	for p in PIPS: pips.append(DPITexture.create_from_string("<svg xmlns='http://www.w3.org/2000/svg' width='12' height='12'><path d='M6 0.7 11.3 6 6 11.3 0.7 6z' fill='%s' stroke='#1a1206' stroke-opacity='0.55' stroke-width='1'/></svg>" % p))
	(%Rarities as Segments).setup("Rarity", ["Any"] + RARITIES.map(func(r: String) -> String: return r.capitalize()), [""] + RARITIES, _filter.rarity, [], pips).chosen.connect(func(v: Variant) -> void:
		_filter.rarity = v
		_sift())
	(%Reset as UiButton).pressed.connect(func() -> void:
		menus.filter = Menus.Filter.new()
		menus.render("gallery"))
	(%Scroll as ScrollContainer).get_v_scroll_bar().value_changed.connect(_wake.unbind(1))
	(%Wall as Container).sort_children.connect(_wake, CONNECT_DEFERRED)
	_sift()

func _matches(f: CardFace) -> bool:
	if _filter.type and _filter.type not in f.types: return false
	if _filter.rarity and f.rarity != _filter.rarity: return false
	var own := f.shown_colors()
	for c in _filter.colors: if c not in own: return false
	var q := _filter.text.strip_edges().to_lower()
	return q == "" or f.name.to_lower().contains(q) or f.type_line.to_lower().contains(q) or f.text.to_lower().contains(q)

func _sift() -> void:
	_shown = state.cards.filter(_matches)
	_offset = 0
	_page(0)
	var all := UiKit.plural(state.cards.size(), "card")
	(%Total as Label).text = all if _shown.size() == state.cards.size() else "%d of %s" % [_shown.size(), all]
	(%None as Control).visible = _shown.is_empty()
	(%Reset as Control).visible = _filter.colors or _filter.type or _filter.rarity or _filter.text

func _page(step: int) -> void:
	_offset += step
	_cells.clear()
	UiKit.clear(%Wall)
	%Scroll.scroll_vertical = 0
	%Pages.visible = _shown.size() > PAGE
	%Prev.disabled = _offset == 0
	%Next.disabled = _offset + PAGE >= _shown.size()
	%Range.text = "%d–%d of %d" % [_offset + 1, mini(_offset + PAGE, _shown.size()), _shown.size()]
	for f in _shown.slice(_offset, _offset + PAGE):
		var cell := WallCell.new().fill(f)
		cell.pressed.connect(open.bind(f.id))
		_cells[f.id] = cell
		%Wall.add_child(cell)

func _wake() -> void:
	if not is_inside_tree(): return
	var view := (%Scroll as Control).get_global_rect().grow(300)
	for cell: WallCell in _cells.values(): if cell.visible and cell.size.x > 0 and view.intersects(cell.get_global_rect()): cell.wake()

func open(id: String) -> void:
	var at := _shown.find_custom(func(f: CardFace) -> bool: return f.id == id)
	if at == -1: return
	menus.preview({"card": _shown[at]})
	var sheet := DetailSheet.show_card(menus, _shown[at], [], _shown, maxi(at, 0), true, _unread)
	sheet.browsed.connect(func(face: CardFace) -> void: menus.preview({"card": face}))
	sheet.customized.connect(func(face: CardFace, style: String, foil: bool) -> void:
		if face.id in _cells: _cells[face.id].show_card(face)
		var i := _shown.find_custom(func(f: CardFace) -> bool: return f.id == face.id)
		if i >= 0: _shown[i] = face
		var styles := state.loadout.styles.duplicate()
		var foils := state.loadout.foils.duplicate()
		styles[face.id] = style
		foils[face.id] = foil
		menus.save_loadout({"styles": styles, "foils": foils})
		menus.preview({"card": face}))
	sheet.closed.connect(func() -> void: menus.preview({"card": null}))

func _unread(face: CardFace) -> PackedStringArray:
	if not state.card_gaps.is_valid(): return []
	var gaps: Dictionary = await state.card_gaps.call(PackedStringArray([face.id]))
	return UiWords.gap_lines(gaps[face.id]) if face.id in gaps else PackedStringArray()

func sync() -> void:
	for f in state.cards: if f.id in _cells: _cells[f.id].show_card(f)
	_sift()

func fit() -> void:
	super()
	var narrow := UiKit.narrow(self)
	%Total.visible = not narrow
	var wall := %Wall as AutoGrid
	wall.columns = 2 if narrow else 0
	wall.least_width = minf(169.6, size.x * 0.28)
	# On small screens the filters scroll away with the cards.
	var home: Node = %Body if narrow or UiKit.low(self) else %FilterSlot
	if %Filters.get_parent() != home:
		%Filters.reparent(home, false)
		home.move_child(%Filters, 0)
		(%FilterBox as Control).visible = home == %FilterSlot
	# On a phone each filter has a line of its own.
	var pad := %Pad as Control
	var line := size.x - pad.get_theme_constant(&"margin_left") - pad.get_theme_constant(&"margin_right") if narrow else 0.0
	(%Search as Control).custom_minimum_size.x = line if narrow else 288.0
	for part: Control in [%Colors, %Types, %Rarities]: part.custom_minimum_size.x = line
