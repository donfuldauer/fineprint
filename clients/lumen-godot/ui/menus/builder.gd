# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage
## Editing happens on a copy. Every change goes into a draft that survives leaving, and a saved deck only
## changes when the player saves. src/ui/deckBuilder.ts in Lumen does the same.

const ZONES: Array[String] = ["main", "sideboard", "commandZone"]
const TITLES := {"main": "Main deck", "sideboard": "Sideboard", "commandZone": "Command zone"}
const EMPTY := {"main": "Click a card to add it.", "sideboard": "Drag cards here, or choose the sideboard and click them.", "commandZone": "Drag your leader here."}
## In these formats the command zone holds a deck of its own, with repeats. Elsewhere its cards belong to
## the main deck too.
const SEPARATE: Array[String] = ["raid-boss", "world-tour", "carnival"]
const SORTS: Array[Array] = [["color", "By color"], ["value", "By mana value"], ["name", "By name"], ["rarity", "By rarity"]]
const HELP: Array[Array] = [["t:elf", "type"], ["o:draw", "rules text"], ["c:rg", "both colors"], ["c<=rg", "no other colors"], ["id:rg", "fits a deck of these colors"], ["mv<=2", "mana value"],
	["pow>=4 tou<3", "power, toughness"], ["r>=rare", "rarity"], ["s:abc", "set"], ["is:basic", "also land, spell, permanent, multicolor, unread"], ["-t:elf", "not"],
	["t:elf or t:orc", "either"], ["\"any target\"", "these words together"], ["(a or b) c", "brackets"]]
const LIMIT := 2 * 1024 * 1024
const STEPS := 200

var _cards: DeckCatalog
var _filters := DeckCatalog.Filters.new()
var _format := ""
## The saved or supplied deck that this one started from, or null.
var _source: UiTypes.DeckListing
## `key` of the saved deck that saving replaces, or "".
var _key := ""
var _deck := {}
var _cover := ""
var _edited := false
var _zone := "main"
## [deck, cover] before each change, and what was undone.
var _past: Array[Array] = []
var _future: Array[Array] = []
var _revision := 0
## Card id to "error" or "warning", for cards with a finding.
var _flags := {}
## Colors that the leader allows, or -1.
var _leader := -1
var _piles := false
var _show_deck := false
var _parsed := {}
var _peek := CardPeek.new()
# A page that is freed keeps its draft first, and can't look nodes up by their unique names then.
@onready var _keeping: Timer = %Keeping
@onready var _name: LineEdit = %NameEdit
## Each brings one filter button up to date.
var _syncs: Array[Callable] = []
var _curve: Array[CurveBar] = []

# ------------------------------------------------------------------------ start

func build() -> void:
	_cards = DeckCatalog.of(state.cards)
	add_child(_peek)
	for f in state.formats: %Formats.add_item(f.name)
	%Formats.item_selected.connect(_choose_format)
	%Cancel.pressed.connect(cancel)
	%Stop.pressed.connect(menus.import_cancelled.emit)
	show_import()
	%Undo.pressed.connect(_step.bind(_past, _future))
	%Redo.pressed.connect(_step.bind(_future, _past))
	(%Redo as Button).add_theme_constant_override(&"icon_max_width", 17)
	(%Redo as UiButton).icon = _mirrored("undo", 17)
	%Discard.pressed.connect(func() -> void: AskSheet.ask(menus, "Discard your changes?", "The deck goes back to how it was saved.", "Discard", func() -> void:
		_edited = false
		state.keep_draft.call(null)
		_load(_source, null)))
	%Copy.pressed.connect(func() -> void:
		DisplayServer.clipboard_set(_cards.deck_text(%NameEdit.text, _deck, _separate()))
		%Copy.text = "Copied"
		await get_tree().create_timer(1.6).timeout
		if is_inside_tree(): %Copy.text = "Copy list")
	%Save.pressed.connect(_save)
	%Import.pressed.connect(_import)
	%Importer.confirmed.connect(_preview)
	%Paste.text_changed.connect(_reset_preview)
	%Choose.pressed.connect(func() -> void: %Picker.popup_centered_clamped(Vector2i(700, 540)))
	%Picker.filters = PackedStringArray(["*.txt,*.csv,*.tsv,*.dek,*.xml,*.cod,*.json,*.dec,*.mwDeck,*.dck,*.xmage,*.deck,*.mtga,*.o8d,*.octgn ; Deck lists", "* ; All files"])
	%Picker.file_selected.connect(_read)
	%Browse.pressed.connect(_switch.bind(false))
	%Draft.pressed.connect(_switch.bind(true))
	%NameEdit.text_changed.connect(func(_text: String) -> void:
		_edited = true
		_offer_discard()
		%Keeping.start())
	%Debounce.timeout.connect(_validate)
	%Keeping.timeout.connect(_keep)
	_build_filters()
	_build_panel()
	var wall := %Wall as CardWall
	wall.card_width = state.settings.builder_width
	wall.decorate = _decorate
	wall.lift = func(at: Control, id: String) -> Variant: return _lift(at, id, "catalog")
	wall.chosen.connect(_add)
	wall.inspected.connect(func(id: String) -> void: _inspect(id, wall.results.map(func(e: DeckCatalog.Entry) -> CardFace: return e.face)))
	# A card that is dropped on the collection leaves the deck.
	wall.set_drag_forwarding(Callable(), _accepts.bind("catalog"), _drop.bind("catalog"))
	var piles := %Piles as DeckPiles
	piles.lift = _lift
	piles.accepts = func(data: Variant, to: String) -> bool: return _accepts(Vector2.ZERO, data, to)
	piles.drop = func(data: Variant, to: String) -> void: _drop(Vector2.ZERO, data, to)
	piles.taken.connect(func(id: String, from: String) -> void: _change(_take.bind(id, from)))
	piles.inspected.connect(func(id: String) -> void: _inspect(id, _deck_faces()))
	var opening := menus.take_opening()
	_format = opening.format
	%Resumed.visible = opening.draft != null
	_load(opening.listing, opening.draft)
	if opening.importing: _import.call_deferred()
	_learn()

func _mirrored(name: String, size: int) -> Texture2D:
	var image := UiKit.icon(name, size).get_image()
	if image == null: return UiKit.icon(name, size)
	image.flip_x()
	return ImageTexture.create_from_image(image)

## Without the table every card counts as legal and read.
func _learn() -> void:
	if not state.card_table.is_valid(): return
	var table: Dictionary = await state.card_table.call()
	if not is_inside_tree() or table.is_empty(): return
	_cards.learn(table)
	_search(true)
	_refresh()
	_check()

func _load(listing: UiTypes.DeckListing, draft: UiTypes.DeckDraft) -> void:
	_source = listing
	if draft:
		_format = draft.format
		if draft.key: for d: UiTypes.DeckListing in state.decks_for.call(_format).decks: if d.local and d.key == draft.key: _source = d
	_deck = DeckCatalog.copy_deck(draft.deck if draft else listing.deck if listing else {})
	_cover = draft.cover if draft else listing.cover if listing else ""
	_key = draft.key if draft else listing.key if listing and listing.local else ""
	%NameEdit.text = draft.name if draft else "" if listing == null else listing.name if listing.local else (listing.name + " copy").left(80)
	%Formats.select(maxi(0, state.formats.find_custom(func(f: UiTypes.FormatInfo) -> bool: return f.id == _format)))
	_edited = draft != null
	_zone = "main"
	_past.clear()
	_future.clear()
	%List.scroll_vertical = 0
	_refresh()
	_check()
	_search()

func first_focus() -> Control: return %Search.get_node(^"%Edit")

func unsaved() -> bool: return _edited or %Importer.visible

func _exit_tree() -> void: _keep()

## The draft of this work, so that it is there again next time.
func _keep() -> void:
	_keeping.stop()
	if not _edited or not state.keep_draft.is_valid(): return
	if _is_empty() and _key == "": return state.keep_draft.call(null)
	var out := UiTypes.DeckDraft.new()
	out.format = _format
	out.key = _key
	out.name = _name.text.strip_edges()
	out.cover = _cover
	out.deck = _deck.duplicate(true)
	state.keep_draft.call(out)

## New cards wait until the draft is done.
func show_import() -> void:
	var now := menus.importing
	var focused: bool = UiKit.by_keyboard and %Stop.has_focus()
	%Incoming.visible = now != null and now.waiting != ""
	if %Incoming.visible: %Waits.text = UiWords.import_waits(now)
	elif focused: first_focus().grab_focus()

func cancel() -> void: menus.go(menus.came_from)

# ----------------------------------------------------------------------- layout

func fit() -> void:
	var small := size.x < 820
	%Pages.visible = small
	%Catalog.visible = not small or not _show_deck
	%Panel.visible = not small or _show_deck
	%Panel.size_flags_horizontal = SIZE_EXPAND_FILL if small else SIZE_FILL
	%Panel.custom_minimum_size.x = 0.0 if small else clampf(size.x * 0.27, 330.0, 430.0)
	%Browse.modulate.a = 0.7 if _show_deck else 1.0
	%Draft.modulate.a = 1.0 if _show_deck else 0.7
	%Gap.visible = size.x >= 1100
	%Import.visible = size.x >= 560
	%Formats.visible = size.x >= 480
	_offer_discard()
	%Copy.visible = size.x >= 700
	%Discard.text = "Discard changes" if size.x >= 1100 else "Discard"
	%Save.text = "Save" if size.x < 560 else "Save deck"
	%Size.visible = size.x >= 560
	%Matches.visible = size.y >= 420
	# A low window keeps room for the list.
	%Curve.visible = size.y >= 480
	%Makeup.visible = size.y >= 560
	# Two lines, whatever it says: the rows below must not move away from under the pointer.
	%Report.custom_minimum_size.y = %Report.get_line_height() * 2 + %Report.get_theme_constant(&"line_spacing")
	%Mana.visible = size.y >= 620
	%Basics.visible = size.y >= 480
	var edge := 8 if size.x < 560 or size.y < 480 else 14
	for side: String in ["left", "top", "right", "bottom"]: %Gutter.add_theme_constant_override("margin_" + side, edge)
	%Frame.add_theme_constant_override(&"separation", 6 if size.y < 500 else 10)

func _switch(deck: bool) -> void:
	_show_deck = deck
	fit()
	if UiKit.by_keyboard:
		if deck: %NameEdit.grab_focus()
		else: first_focus().grab_focus()

func _unhandled_key_input(event: InputEvent) -> void:
	var key := event as InputEventKey
	if not key.pressed or not key.is_command_or_control_pressed() or key.alt_pressed or menus.get_children().any(func(c: Node) -> bool: return c is UiSheet): return
	match key.keycode:
		KEY_S: _save()
		KEY_F:
			var edit := first_focus() as LineEdit
			edit.grab_focus()
			edit.select_all()
		KEY_Y: _step(_future, _past)
		KEY_Z:
			if key.shift_pressed: _step(_future, _past)
			else: _step(_past, _future)
		_: return
	get_viewport().set_input_as_handled()

# ---------------------------------------------------------------------- filters

func _chip(text: String, label: String, on: Callable, flip: Callable, gem := "") -> UiButton:
	var b := UiButton.new()
	b.theme_type_variation = &"GemButton" if gem else &"ChipSmall"
	b.toggle_mode = true
	b.sfx = "ui.toggle"
	b.text = text
	b.least = Vector2(33, 32)
	b.size_flags_vertical = SIZE_SHRINK_CENTER
	if gem:
		b.icon = UiKit.symbol(gem, 24, self)
		b.expand_icon = true
		b.icon_alignment = HORIZONTAL_ALIGNMENT_CENTER
		b.add_theme_constant_override(&"icon_max_width", 24)
		for ink: String in ["normal", "hover", "pressed", "hover_pressed", "focus"]: b.add_theme_color_override("icon_%s_color" % ink, Color.WHITE)
	b.named(label, label != text)
	b.pressed.connect(func() -> void:
		flip.call()
		_search())
	_syncs.append(func() -> void:
		b.set_pressed_no_signal(on.call())
		if gem: b.modulate.a = 1.0 if on.call() else 0.55)
	%Filters.add_child(b)
	return b

func _flip(list: Array, value: Variant) -> void:
	if value in list: list.erase(value)
	else: list.append(value)

## A button that opens a list with check marks.
func _checks(title: String, list: Array[String], choices: Array[String]) -> void:
	var b := MenuButton.new()
	b.flat = false
	b.custom_minimum_size.y = 32
	b.focus_mode = FOCUS_ALL
	b.accessibility_name = title
	var popup := b.get_popup()
	popup.hide_on_checkable_item_selection = false
	for c in choices: popup.add_check_item(c.capitalize())
	popup.index_pressed.connect(func(i: int) -> void:
		_flip(list, choices[i])
		_search())
	_syncs.append(func() -> void:
		b.text = title + (" · %d" % list.size() if list else "")
		for i in choices.size(): popup.set_item_checked(i, choices[i] in list))
	%Filters.add_child(b)

func _picker(label: String, texts: Array, run: Callable) -> OptionButton:
	var out := OptionButton.new()
	out.fit_to_longest_item = false
	out.accessibility_name = label
	out.tooltip_text = label
	out.custom_minimum_size = Vector2(104, 32)
	for t: String in texts: out.add_item(t)
	out.item_selected.connect(run)
	%Filters.add_child(out)
	return out

func _build_filters() -> void:
	_filters.sort = state.settings.builder_sort
	_filters.only = state.settings.builder_only
	var search := %Search as SearchField
	search.setup("Search cards", "Name, type or text, or t:elf mv<=2")
	var edit := first_focus() as LineEdit
	edit.clear_button_enabled = true
	edit.max_length = 200
	search.typed.connect(func(_text: String) -> void:
		if _cards.entries.size() > 3000: %Typing.start()
		else: _type())
	%Typing.timeout.connect(_type)
	%Help.pressed.connect(_help)
	(%Views as Segments).setup("Show", ["All cards", "My deck"], [false, true], false).chosen.connect(func(v: Variant) -> void: _show_piles(v))
	%Size.value = state.settings.builder_width
	%Size.value_changed.connect(func(v: float) -> void: (%Wall as CardWall).card_width = v)
	%Size.drag_ended.connect(func(_moved: bool) -> void: menus.save_settings({"builder_width": %Size.value}))
	for c: String in DeckCatalog.COLORS + (["C"] as Array[String]):
		_chip("", UiKit.symbol_name(c).capitalize(), func() -> bool: return c in _filters.colors, _flip.bind(_filters.colors, c), c)
	_chip("Multi", "Multicolor", func() -> bool: return "M" in _filters.colors, _flip.bind(_filters.colors, "M"))
	_chip("Only these", "Only these", func() -> bool: return _filters.only, func() -> void:
		_filters.only = not _filters.only
		menus.save_settings({"builder_only": _filters.only})).tooltip_text = "On: no other colors on the card. Off: at least one of these colors."
	for v in 8: _chip("7+" if v == 7 else str(v), "Mana value " + ("7 or more" if v == 7 else str(v)), func() -> bool: return v in _filters.values, _flip.bind(_filters.values, v))
	_checks("Type", _filters.types, _cards.types())
	_checks("Rarity", _filters.rarities, DeckCatalog.RARITY)
	if _cards.sets.size() > 1:
		var sets := _picker("Set", ["All sets"] + _cards.sets, func(i: int) -> void:
			_filters.edition = _cards.sets[i - 1] if i else ""
			_search())
		_syncs.append(func() -> void: if _filters.edition == "": sets.select(0))
	var sort := _picker("Sort by", SORTS.map(func(s: Array) -> String: return s[1]), func(i: int) -> void:
		_filters.sort = SORTS[i][0]
		menus.save_settings({"builder_sort": _filters.sort})
		_search())
	sort.select(maxi(0, SORTS.find_custom(func(s: Array) -> bool: return s[0] == _filters.sort)))
	var legal := _chip("Legal only", "Legal only", func() -> bool: return _filters.legal, func() -> void: _filters.legal = not _filters.legal)
	legal.tooltip_text = "Hides cards that this format does not allow"
	_syncs.append(func() -> void: legal.visible = _cards.judges(_format) or _leaderly())
	_chip("Fully read only", "Fully read only", func() -> bool: return _filters.read, func() -> void: _filters.read = not _filters.read).tooltip_text = "Hides cards with lines that the engine does not read yet"
	var reset := UiButton.make("Reset filters", _reset)
	reset.name = "Reset"
	%Filters.add_child(reset)
	# What the filters leave stands at the end of their last line.
	%Filters.move_child(%Matches, -1)
	_syncs.append(func() -> void: reset.visible = not (_filters.text.is_empty() and _filters.edition.is_empty() and _filters.legal and not _filters.read and [_filters.colors, _filters.values, _filters.types, _filters.rarities].all(func(l: Array) -> bool: return l.is_empty())))
	%ResetToo.pressed.connect(_reset)

func _type() -> void:
	_filters.text = %Search.text
	_search()

func _reset() -> void:
	for list: Array in [_filters.colors, _filters.values, _filters.types, _filters.rarities]: list.clear()
	_filters.text = ""
	_filters.edition = ""
	_filters.legal = true
	_filters.read = false
	%Search.text = ""
	_search()

func _help() -> void:
	var sheet := PopupSheet.show_popup(menus, "Typed searches", 520.0)
	var grid := GridContainer.new()
	grid.columns = 2
	grid.add_theme_constant_override(&"h_separation", 18)
	for line in HELP:
		grid.add_child(UiKit.label(line[0], &"Gold"))
		grid.add_child(UiKit.label(line[1], &"Hint", true))
	sheet.body.add_child(grid)
	sheet.offer("Close")

func _search(same := false) -> void:
	var found := _cards.find(_filters, _format, _leader)
	(%Wall as CardWall).show_results(found.cards, same)
	%Matches.text = _number(found.cards.size()) + (" card" if found.cards.size() == 1 else " cards") + (" · Not understood: " + " ".join(found.odd) if found.odd else "")
	for sync in _syncs: sync.call()
	for bar in _curve: bar.set_pressed_no_signal(bar.value in _filters.values)
	if _piles and not same: _show_piles(false)
	%Nothing.visible = found.cards.is_empty() and not _piles
	%Wall.visible = not found.cards.is_empty() and not _piles

static func _number(n: int) -> String:
	var out := str(n)
	for at in range(out.length() - 3, 0, -3): out = out.insert(at, ",")
	return out

func _show_piles(on: bool) -> void:
	_piles = on
	(%Views as Segments).value = on
	%Piles.visible = on
	%Nothing.visible = not on and (%Wall as CardWall).results.is_empty()
	%Wall.visible = not on and not %Nothing.visible
	if on: (%Piles as DeckPiles).show_deck(_deck, _cards)

## Writes the number and the marks on a card of the collection.
func _decorate(tile: WallTile) -> void:
	var id := tile.entry.id
	var main := _count(id, "main") + (_count(id, "commandZone") if _separate() else 0)
	var side := _count(id, "sideboard")
	var rule: String = {"B": "Banned", "N": "Not legal", "R": "Restricted"}.get(_cards.legality(id, _format), "")
	tile.mark("Add %s to the %s" % [tile.entry.face.name, TITLES[_zone].to_lower()], "" if main + side == 0 else "%d side" % side if main == 0 else "%d · %d side" % [main + side, side] if side else str(main), rule, _cards.unread(id))

func _inspect(id: String, among: Array) -> void:
	var faces: Array[CardFace] = []
	faces.assign(among)
	var at := faces.find_custom(func(f: CardFace) -> bool: return f.id == id)
	if at < 0: return
	_peek.close()
	DetailSheet.show_card(menus, faces[at], PackedStringArray(), faces, at, false, func(f: CardFace) -> PackedStringArray:
		if not state.card_gaps.is_valid(): return PackedStringArray()
		var gaps: Dictionary = await state.card_gaps.call(PackedStringArray([f.id]))
		return UiWords.gap_lines(gaps[f.id]) if f.id in gaps else PackedStringArray())

# --------------------------------------------------------------------- the deck

func _separate() -> bool: return _format in SEPARATE
func _leaderly() -> bool: return _format.ends_with("leader")
func _is_empty() -> bool: return _deck.main.is_empty() and _deck.sideboard.is_empty() and _deck.commandZone.is_empty()
func _zones() -> Array[String]: return ZONES if _leaderly() or _separate() or _deck.commandZone else ZONES.slice(0, 2)
func _row_of(id: String, zone: String) -> int: return _deck[zone].find_custom(func(r: Dictionary) -> bool: return r.cardDefId == id)
func _count(id: String, zone: String) -> int:
	if zone == "commandZone": return _deck.commandZone.count(id)
	var at := _row_of(id, zone)
	return _deck[zone][at].count if at >= 0 else 0

## Every change goes through here, so that it can be undone. `edit` answers a refusal in words, or "".
func _change(edit: Callable) -> void:
	var before := [_deck.duplicate(true), _cover]
	var refusal: String = edit.call()
	if refusal: return menus.error(refusal)
	if before[0] == _deck and before[1] == _cover: return
	_past.append(before)
	if _past.size() > STEPS: _past.pop_front()
	_future.clear()
	_touched()

func _step(from: Array[Array], to: Array[Array]) -> void:
	if from.is_empty(): return
	to.append([_deck.duplicate(true), _cover])
	var next: Array = from.pop_back()
	_deck = next[0]
	_cover = next[1]
	_touched()

func _touched() -> void:
	_edited = true
	%Keeping.start()
	_refresh()
	_check()

func _put(id: String, zone: String, n := 1) -> String:
	var list: Array = _deck[zone]
	if zone != "commandZone":
		var at := _row_of(id, zone)
		if at >= 0: list[at].count = mini(UiTypes.MOST_ENTRIES, list[at].count + n)
		elif list.size() >= UiTypes.MOST_ENTRIES: return "Remove a card first. Each section holds up to 1,000 distinct cards."
		else: list.append({"cardDefId": id, "count": n})
		return ""
	if list.size() >= UiTypes.MOST_ENTRIES: return "Remove a card from the command zone first."
	if not _separate():
		if id in list: return "Already in the command zone."
		if _count(id, "main") == 0:
			var refusal := _put(id, "main")
			if refusal: return refusal
	list.append(id)
	return ""

func _take(id: String, zone: String) -> String:
	var list: Array = _deck[zone]
	if zone == "commandZone":
		if id in list: list.remove_at(list.rfind(id))
		return ""
	var at := _row_of(id, zone)
	if at < 0: return ""
	list[at].count -= 1
	if list[at].count > 0: return ""
	list.remove_at(at)
	# A leader is one of the main deck's cards.
	if zone == "main" and not _separate(): _deck.commandZone.erase(id)
	return ""

func _move(id: String, from: String, to: String) -> String:
	if from == to or _count(id, from) == 0: return ""
	if not _separate() and "commandZone" in [from, to]:
		# The crown comes or goes, and the card stays in the main deck.
		if from == "commandZone":
			_take(id, from)
			return _move(id, "main", to) if to == "sideboard" else ""
		if from == "main": return _put(id, to)
	var refusal := _put(id, to)
	return refusal if refusal else _take(id, from)

func _add(id: String) -> void: _change(_put.bind(id, _zone))

func _choose_format(index: int) -> void:
	_format = state.formats[index].id
	# Another format is another list, so this becomes a deck of its own.
	_key = ""
	if _zone == "commandZone": _zone = "main"
	if _is_empty():
		_refresh()
		_check()
	else: _touched()
	_search()

# --------------------------------------------------------------------- dragging

func _lift(at: Control, id: String, from: String) -> Variant:
	_peek.close()
	var ghost := PanelContainer.new()
	ghost.theme = UiKit.THEME
	ghost.theme_type_variation = &"BuilderTag"
	ghost.add_child(UiKit.label(DeckCatalog.front_name(_cards.name_of(id)), &"Gold"))
	at.set_drag_preview(ghost)
	return {"deck_card": id, "from": from}

func _accepts(_at: Vector2, data: Variant, to: String) -> bool: return data is Dictionary and data.has("deck_card") and data.from != to
func _drop(_at: Vector2, data: Variant, to: String) -> void:
	var id: String = data.deck_card
	var from: String = data.from
	# The row that is being dragged goes away with the list.
	_change.call_deferred(_put.bind(id, to) if from == "catalog" else _take.bind(id, from) if to == "catalog" else _move.bind(id, from, to))

## Lights up the places that take the card.
func _notification(what: int) -> void:
	if what == NOTIFICATION_DRAG_BEGIN or what == NOTIFICATION_DRAG_END:
		if not is_node_ready(): return
		var data: Variant = get_viewport().gui_get_drag_data() if what == NOTIFICATION_DRAG_BEGIN else null
		for part in %Rows.get_children(): if part.has_meta(&"zone"): part.theme_type_variation = &"BuilderZoneOver" if _accepts(Vector2.ZERO, data, part.get_meta(&"zone")) else &"BuilderZone"

# ------------------------------------------------------------------- deck panel

func _build_panel() -> void:
	for v in 8:
		var bar := CurveBar.new(v)
		bar.pressed.connect(func() -> void:
			_flip(_filters.values, v)
			_search())
		_curve.append(bar)
		%Curve.add_child(bar)
	%Grouping.add_item("By type")
	%Grouping.add_item("By mana value")
	%Grouping.select(1 if state.settings.builder_grouping == "value" else 0)
	%Grouping.item_selected.connect(func(i: int) -> void:
		menus.save_settings({"builder_grouping": "value" if i else "type"})
		_refresh())
	%Suggest.tooltip_text = "Replaces the basic lands with a share for each color in your costs"
	%Suggest.pressed.connect(func() -> void: _change(_suggest))
	%Hand.pressed.connect(func() -> void: SampleHand.deal(menus, _deck, _cards))
	%Cover.pressed.connect(_choose_cover)
	%More.toggled.connect(func(on: bool) -> void:
		%Validation.visible = on
		%Validation.custom_minimum_size.y = clampf(size.y * 0.24, 90.0, 260.0))

func _grouping() -> String: return "value" if %Grouping.selected == 1 else "type"

func _rows_of(zone: String) -> Array[Dictionary]:
	if zone == "main": return _cards.grouped(_deck.main, _grouping())
	var rows: Array = _deck[zone]
	if zone == "commandZone":
		var counts := {}
		for id: String in rows: counts[id] = counts.get(id, 0) + 1
		rows = counts.keys().map(func(id: String) -> Dictionary: return {"cardDefId": id, "count": counts[id]})
	var all: Array = []
	for g in _cards.grouped(rows, "value"): all.append_array(g.rows)
	return [{"title": "", "rows": all}]

func _deck_faces() -> Array:
	var out := {}
	for zone in _zones(): for g in _rows_of(zone): for r: Dictionary in g.rows: if r.entry: out[r.entry.face] = true
	return out.keys()

func _refresh() -> void:
	var focus := get_viewport().gui_get_focus_owner() if is_inside_tree() else null
	var resume := focus.accessibility_name if focus and UiKit.by_keyboard and %Rows.is_ancestor_of(focus) else ""
	_peek.close()
	UiKit.clear(%Rows)
	for zone in _zones(): %Rows.add_child(_section(zone))
	if resume: _focus_again(resume)
	_draw_stats()
	if _piles: (%Piles as DeckPiles).show_deck(_deck, _cards)
	# Another leader allows other colors.
	var allowed := _cards.leader_colors(_deck) if _leaderly() else -1
	if allowed != _leader:
		_leader = allowed
		_search(true)
	(%Wall as CardWall).refresh()
	%Undo.disabled = _past.is_empty()
	%Redo.disabled = _future.is_empty()
	_offer_discard()
	%Save.disabled = _is_empty()
	%Copy.disabled = _is_empty()
	%Hand.disabled = _deck.main.is_empty()
	%Draft.text = "Your deck · %d" % DeckCatalog.total(_deck.main)
	_draw_cover()

## A phone has no room for it. There undoing is enough, or discarding the draft on the decks page.
func _offer_discard() -> void: %Discard.visible = _edited and size.x >= 560

func _focus_again(label: String) -> void:
	for b in UiKit.buttons(%Rows): if b.accessibility_name == label: return b.grab_focus()
	var first := UiKit.buttons(%Rows)
	if first: first[0].grab_focus()

func _section(zone: String) -> Control:
	var out := PanelContainer.new()
	out.theme_type_variation = &"BuilderZone"
	out.mouse_filter = MOUSE_FILTER_PASS
	out.name = zone.capitalize().replace(" ", "")
	out.set_meta(&"zone", zone)
	out.set_drag_forwarding(Callable(), _accepts.bind(zone), _drop.bind(zone))
	var column := VBoxContainer.new()
	column.add_theme_constant_override(&"separation", 3)
	out.add_child(column)
	var number: int = _deck.commandZone.size() if zone == "commandZone" else DeckCatalog.total(_deck[zone])
	var head := UiButton.new()
	head.theme_type_variation = &"Flat"
	head.toggle_mode = true
	head.mouse_filter = MOUSE_FILTER_PASS
	head.least = Vector2(0, 28)
	var line := HBoxContainer.new()
	line.add_child(UiKit.label("%s · %d" % [TITLES[zone], number], &"Gold" if zone == _zone else &"Strong"))
	var hint := UiKit.label("New cards go here" if zone == _zone else "Add here", &"Hint")
	hint.size_flags_horizontal = SIZE_EXPAND_FILL
	hint.horizontal_alignment = HORIZONTAL_ALIGNMENT_RIGHT
	line.add_child(hint)
	head.add_child(line)
	head.set_pressed_no_signal(zone == _zone)
	head.named("%s · %d" % [TITLES[zone], number])
	head.pressed.connect(func() -> void:
		_zone = zone
		_refresh.call_deferred())
	column.add_child(head)
	for g in _rows_of(zone):
		if g.title: column.add_child(UiKit.label("%s · %d" % [g.title, g.rows.reduce(func(n: int, r: Dictionary) -> int: return n + r.count, 0)], &"Hint"))
		for r: Dictionary in g.rows: column.add_child(_row(zone, r.id, r.entry.face if r.entry else null, r.count))
	if number == 0: column.add_child(UiKit.label(EMPTY[zone], &"Hint", true))
	return out

func _row(zone: String, id: String, face: CardFace, count: int) -> DeckRow:
	var title := _cards.name_of(id)
	var marks: Array[Array] = []
	if zone == "main" and id in _deck.commandZone and not _separate(): marks.append(["command", UiKit.color(&"gold")])
	if id in _flags: marks.append(["warning", UiKit.color(&"bad" if _flags[id] == "error" else &"note")])
	var out := DeckRow.new().fill(id, face, count, "Remove one %s from the %s" % [title, TITLES[zone].to_lower()], func() -> void: _change.call_deferred(_take.bind(id, zone)), _tools.bind(zone, id, title, face), marks)
	out.inspected.connect(_inspect_row.bind(id))
	out.button.set_drag_forwarding(func(_at: Vector2) -> Variant: return _lift(out, id, zone), Callable(), Callable())
	_peek.watch(out, face)
	return out

func _inspect_row(id: String) -> void: _inspect(id, _deck_faces())

func _tools(zone: String, id: String, title: String, face: CardFace) -> Array[UiButton]:
	var out: Array[UiButton] = []
	if zone != "commandZone" or _separate():
		out.append(UiButton.tool("plus", "Add one %s to the %s" % [title, TITLES[zone].to_lower()], func() -> void: _change.call_deferred(_put.bind(id, zone)), true))
		for to: String in ["main", "sideboard"]:
			if to != zone: out.append(UiButton.tool("down" if to == "sideboard" else "up", "Move one %s to the %s" % [title, TITLES[to].to_lower()], func() -> void: _change.call_deferred(_move.bind(id, zone, to)), true))
	if zone == "main" and _leaderly():
		var crown := UiButton.tool("command", "Command zone · " + title, func() -> void: _change.call_deferred(_take.bind(id, "commandZone") if id in _deck.commandZone else _put.bind(id, "commandZone")), true)
		crown.toggle_mode = true
		crown.set_pressed_no_signal(id in _deck.commandZone)
		out.append(crown)
	if face: out.append(UiButton.tool("search", "View " + title, _inspect_row.bind(id), true))
	return out

func _draw_stats() -> void:
	var stats := _cards.stats_of(_deck.main)
	var most := 4
	for v in 8: most = maxi(most, stats.creatures_at[v] + stats.others_at[v])
	for v in 8: _curve[v].say(stats.creatures_at[v], stats.others_at[v], most, v in _filters.values)
	%Makeup.text = "%s · %s · %s · average %.1f" % [UiKit.plural(stats.creatures, "creature"), UiKit.plural(stats.others, "other card"), UiKit.plural(stats.lands, "land"), stats.average]
	var needs := 0
	var makes := 0
	for c in DeckCatalog.COLORS:
		needs += stats.needs[c]
		makes += stats.makes[c]
	UiKit.clear(%Mana)
	for c in DeckCatalog.COLORS:
		if stats.needs[c] == 0 and stats.makes[c] == 0: continue
		var need: float = stats.needs[c] / maxf(1, needs)
		var short: bool = need > 0 and stats.makes[c] / maxf(1, makes) < need * 0.6
		var line := HBoxContainer.new()
		line.add_theme_constant_override(&"separation", 5)
		line.add_child(_gem(c, 17))
		line.add_child(UiKit.label("%d%% needed, %s" % [roundi(need * 100), UiKit.plural(stats.makes[c], "land")], &"Warn" if short else &"Hint"))
		line.tooltip_text = "%s: %s in costs, %s make it%s" % [UiKit.symbol_name(c).capitalize(), UiKit.plural(stats.needs[c], "symbol"), UiKit.plural(stats.makes[c], "land"), ". That is little." if short else "."]
		%Mana.add_child(line)
	UiKit.clear(%Basics)
	var lands := _cards.basic_lands(_deck, _format)
	for c: String in lands:
		var id: String = lands[c].id
		var b := UiButton.new()
		b.theme_type_variation = &"ChipSmall"
		b.icon = UiKit.symbol(c, 18, self)
		b.add_theme_constant_override(&"icon_max_width", 18)
		for ink: String in ["normal", "hover", "pressed", "hover_pressed", "focus"]: b.add_theme_color_override("icon_%s_color" % ink, Color.WHITE)
		b.text = str(_count(id, "main"))
		b.least = Vector2(46, 32)
		b.named("Add one " + _cards.name_of(id))
		b.tooltip_text = "Add one %s. Right-click takes one away." % _cards.name_of(id)
		b.pressed.connect(func() -> void: _change.call_deferred(_put.bind(id, "main")))
		b.gui_input.connect(func(event: InputEvent) -> void:
			var click := event as InputEventMouseButton
			if click and click.pressed and click.button_index == MOUSE_BUTTON_RIGHT: _change.call_deferred(_take.bind(id, "main")))
		%Basics.add_child(b)
	%Suggest.visible = not lands.is_empty()
	%Suggest.disabled = needs == 0

func _gem(c: String, size_: int) -> TextureRect:
	var out := TextureRect.new()
	out.texture = UiKit.symbol(c, size_, self)
	out.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
	out.custom_minimum_size = Vector2(size_, size_)
	out.size_flags_vertical = SIZE_SHRINK_CENTER
	out.mouse_filter = MOUSE_FILTER_IGNORE
	return out

func _suggest() -> String:
	var at := state.formats.find_custom(func(f: UiTypes.FormatInfo) -> bool: return f.id == _format)
	var wanted := _cards.suggest_lands(_deck.main, state.formats[at].size)
	var lands := _cards.basic_lands(_deck, _format)
	_deck.main = _deck.main.filter(func(r: Dictionary) -> bool: return r.cardDefId not in _cards.entries or not DeckCatalog.is_basic(_cards.entries[r.cardDefId].face) or r.cardDefId in _deck.commandZone)
	for c: String in wanted: if wanted[c] and c in lands: _put(lands[c].id, "main", wanted[c])
	return ""

func _draw_cover() -> void:
	var face := _cards.cover_of(_deck, _cover)
	%Cover.disabled = face == null
	var id := face.id if face else ""
	if %Cover.get_meta(&"card", "-") == id: return
	%Cover.set_meta(&"card", id)
	UiKit.clear(%Cover)
	if face == null: return
	var picture := CardPicture.new(face).crop(Vector2(58, 58))
	picture.set_anchors_preset(PRESET_FULL_RECT)
	%Cover.add_child(picture)

func _choose_cover() -> void:
	var sheet := PopupSheet.show_popup(menus, "Picture of the deck", 760.0)
	var scroll := ScrollContainer.new()
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	scroll.custom_minimum_size.y = minf(size.y * 0.6, 440.0)
	var grid := HFlowContainer.new()
	grid.size_flags_horizontal = SIZE_EXPAND_FILL
	grid.add_theme_constant_override(&"h_separation", 10)
	grid.add_theme_constant_override(&"v_separation", 10)
	for face: CardFace in _deck_faces():
		var b := UiButton.make("", func() -> void:
			sheet.dismiss()
			_change(func() -> String:
				_cover = face.id
				return ""), &"Flat").named(face.name, true)
		b.least = Vector2(118, 165)
		b.add_child(CardPicture.new(face, 118))
		grid.add_child(b)
	scroll.add_child(grid)
	sheet.body.add_child(scroll)
	sheet.offer("Cancel")

# ------------------------------------------------------------- check and saving

func _save() -> void:
	if %Save.disabled: return
	%Save.disabled = true
	var mine := _deck.duplicate(true)
	var report: Dictionary = await state.inspect_deck.call(_format, mine) if state.inspect_deck.is_valid() else {}
	if not is_inside_tree(): return
	var item := UiTypes.DeckListing.new()
	item.name = %NameEdit.text.strip_edges()
	if item.name == "": item.name = "New deck"
	item.description = "%d main · %d sideboard" % [DeckCatalog.total(mine.main), DeckCatalog.total(mine.sideboard)]
	item.deck = mine
	item.colors = _cards.deck_colors(mine)
	var cover := _cards.cover_of(mine, _cover)
	if cover:
		item.cover = cover.id
		item.hero = cover.art
	item.unfinished = not report.get("valid", false)
	item.key = _key
	var old: UiTypes.DeckListing = null
	if _key: for d: UiTypes.DeckListing in state.decks_for.call(_format).decks: if d.local and d.key == _key: old = d
	var problem: String = state.store_deck.call(_format, old, item)
	if problem:
		%Save.disabled = false
		return menus.error(problem)
	_edited = false
	if state.keep_draft.is_valid(): state.keep_draft.call(null)
	menus.shelf = _format
	if not item.unfinished:
		menus.saved_format = _format
		menus.saved_index = state.decks_for.call(_format).decks.find(item)
	cancel()

func _check() -> void:
	_revision += 1
	_say("Checking deck…")
	%Debounce.start()

func _say(text: String, style: StringName = &"Strong") -> void:
	%Report.text = text
	%Report.tooltip_text = text
	%Report.theme_type_variation = style

func _validate() -> void:
	if not state.inspect_deck.is_valid(): return
	var version := _revision
	if _is_empty():
		_say("Your deck is empty")
		return _explain({}, [])
	var report: Dictionary = await state.inspect_deck.call(_format, _deck)
	if not is_inside_tree() or version != _revision: return
	var rules := _cards.findings(_deck, _format)
	var errors: Array = report.get("errors", [])
	var warnings: int = report.get("warnings", []).size() + rules.size()
	if report.has("error"): _say("Cannot check this deck. " + str(report.error).left(300), &"Warn")
	elif report.get("valid", false): _say("Ready to play" + (", with " + UiKit.plural(warnings, "warning") if warnings else ""))
	else:
		var brief := UiKit.plural(errors.size(), "problem")
		if errors.size() == 1: brief = _plain(str(errors[0].get("message", UiWords.issue_rule(str(errors[0].get("code"))))).left(300), errors[0].cardDefId if errors[0].get("cardDefId") is String else "")
		_say("Not ready to play: " + brief, &"Warn")
	_explain(report, rules)

## Every finding, on its card and with the rule behind it, and what the engine cannot do yet for a card.
func _explain(report: Dictionary, rules: Array[Array]) -> void:
	UiKit.clear(%Findings)
	var groups := {}
	var flags := {}
	for rule in rules:
		flags[rule[0]] = "warning"
	for key: String in ["warnings", "errors"]:
		for issue: Dictionary in report.get(key, []):
			if issue.get("cardDefId"): flags[issue.cardDefId] = key.trim_suffix("s")
	for key: String in ["errors", "warnings"]:
		for issue: Dictionary in report.get(key, []):
			var id: String = issue.cardDefId if issue.get("cardDefId") is String else ""
			groups.get_or_add(id, []).append(("Warning · " if key == "warnings" else "") + "%s: %s" % [UiWords.issue_rule(str(issue.get("code"))), _plain(str(issue.get("message", "")).left(400), id)])
	for rule in rules: groups.get_or_add(rule[0], []).append("Format: " + rule[1])
	var gaps: Dictionary = report.get("gaps", {})
	for id: String in gaps: groups.get_or_add(id, []).append_array(UiWords.gap_lines(gaps[id]))
	for id: String in groups:
		if id: %Findings.add_child(_title_of(id))
		for line: String in groups[id]: %Findings.add_child(UiKit.label(line.left(600), &"Hint", true))
	%More.visible = not groups.is_empty()
	%More.text = "What was found · %d" % groups.size()
	%Validation.visible = %More.visible and %More.button_pressed
	if flags == _flags: return
	_flags = flags
	_refresh()

## The name of the card with a finding. It opens the card.
func _title_of(id: String) -> UiButton:
	var out := UiButton.new().named("Read " + _cards.name_of(id))
	out.text = _cards.name_of(id)
	out.clip_text = true
	out.alignment = HORIZONTAL_ALIGNMENT_LEFT
	out.disabled = id not in _cards.entries
	out.pressed.connect(func() -> void: _inspect(id, [_cards.face_of(id)]))
	return out

func _plain(message: String, id: String) -> String: return message.replace(id, _cards.name_of(id)) if id else message

# ---------------------------------------------------------------------- import

# Plain text controls only. Parsed names, warnings and card metadata are untrusted.
func _import() -> void:
	%Paste.clear()
	_reset_preview()
	%Importer.popup_centered_clamped(Vector2i(620, 550))
	%Paste.grab_focus()

func _reset_preview() -> void:
	_parsed = {}
	%Importer.ok_button_text = "Preview"
	%Summary.text = "Paste text or choose a local deck file (up to 2 MiB). Include Sideboard and Commander headings for separate zones. You see what was found before anything changes."

func _read(path: String) -> void:
	%Paste.clear()
	_reset_preview()
	var file := FileAccess.open(path, FileAccess.READ)
	if not file or file.get_length() > LIMIT:
		%Summary.text = "Choose a readable file up to 2 MiB."
		return
	var data := file.get_buffer(LIMIT)
	var text := ""
	var bom := data.decode_u16(0) if data.size() >= 2 else 0
	if bom == 0xfffe or bom == 0xfeff:
		data = data.slice(2)
		if bom == 0xfffe: data.bswap16()
		text = data.get_string_from_utf16()
		if text.to_utf16_buffer() != data: text = ""
	else:
		if data.slice(0, 3) == PackedByteArray([239, 187, 191]): data = data.slice(3)
		text = data.get_string_from_utf8()
		if text.to_utf8_buffer() != data: text = ""
	if text.is_empty():
		%Summary.text = "Choose a non-empty UTF-8 or UTF-16 deck file."
		return
	%Paste.text = text
	_preview()

func _preview() -> void:
	if _parsed.has("deck"):
		%Importer.hide()
		var found: Dictionary = DeckCatalog.copy_deck(_parsed.deck)
		var title: String = _parsed.name if _parsed.name else "Imported deck"
		_parsed = {}
		_key = ""
		%NameEdit.text = title.left(80)
		_change(func() -> String:
			_deck = found
			_cover = ""
			# The list counts a leader among the main deck's cards. A deck of its own is not.
			if _separate(): for id: String in found.commandZone: _take(id, "main")
			return "")
		_switch(true)
		return
	if %Paste.text.to_utf8_buffer().size() > LIMIT:
		%Summary.text = "Shorten the list to 2 MiB or less."
		return
	_parsed = state.import_list.call(%Paste.text)
	if _parsed.has("error"):
		%Summary.text = _parsed.error.left(2000)
		return
	var deck: Dictionary = _parsed.deck
	var lines := PackedStringArray(["%d main · %d sideboard · %d command" % [DeckCatalog.total(deck.main), DeckCatalog.total(deck.sideboard), deck.commandZone.size()]])
	for warning: String in _parsed.warnings: lines.append("Warning · " + warning.left(300))
	for zone in ZONES:
		if deck[zone].size() > UiTypes.MOST_ENTRIES:
			%Summary.text = "Limit each section to %d entries." % UiTypes.MOST_ENTRIES
			_parsed = {}
			return
		if not deck[zone]: continue
		lines.append(TITLES[zone])
		for entry: Variant in deck[zone]:
			var id: String = entry if entry is String else entry.cardDefId
			lines.append("%d × %s" % [1 if entry is String else entry.count, _cards.name_of(id)])
	%Summary.text = "\n".join(lines)
	%Result.scroll_vertical = 0
	%Importer.ok_button_text = "Use deck list" if _is_empty() else "Replace deck"
