# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage
## All decks of a format with their pictures: open, copy, rename, delete, play.

const DECK := preload("res://ui/menus/deck_card.tscn")
var _cards: DeckCatalog
var _format := ""
var _decks: Array[UiTypes.DeckListing] = []

func build() -> void:
	_cards = DeckCatalog.of(state.cards)
	for f in state.formats: %Formats.add_item(f.name)
	%Formats.item_selected.connect(func(i: int) -> void: _show(state.formats[i].id))
	%Formats.visible = state.formats.size() > 1
	if state.formats.is_empty(): return _say("This collection has no playable format.")
	var wanted := menus.shelf if menus.shelf else menus.plan.format if menus.plan else ""
	_show(state.formats[maxi(0, state.formats.find_custom(func(f: UiTypes.FormatInfo) -> bool: return f.id == wanted))].id)

func fit() -> void:
	super()
	(%Grid as AutoGrid).least_width = 130.0 if UiKit.phone(self) else 232.0
	%Formats.custom_minimum_size.x = 110.0 if UiKit.phone(self) else 200.0

func first_focus() -> Control:
	var all := UiKit.buttons(%Grid)
	return all[0] if all else null

func _say(text: String) -> void:
	%Note.text = text
	%Note.visible = text != ""

func _show(format: String) -> void:
	_format = format
	menus.shelf = format
	%Formats.select(state.formats.find_custom(func(f: UiTypes.FormatInfo) -> bool: return f.id == format))
	_decks.assign(state.decks_for.call(format).decks)
	UiKit.clear(%Grid)
	var draft: UiTypes.DeckDraft = state.draft.call() if state.draft.is_valid() else null
	if draft and not state.formats.any(func(f: UiTypes.FormatInfo) -> bool: return f.id == draft.format): draft = null
	if draft: _draft_tile(draft)
	var fresh := _plain_listing("New deck", "Start from nothing")
	_tile(fresh, null, "New deck", func() -> void: menus.edit(Menus.Opening.new(_format)), [
		_button("Import list", func() -> void: menus.edit(Menus.Opening.new(_format, null, null, true)))])
	for i in _decks.size(): _deck_tile(i)

func _plain_listing(name: String, text: String) -> UiTypes.DeckListing:
	var out := UiTypes.DeckListing.new()
	out.name = name
	out.description = text
	return out

func _tile(listing: UiTypes.DeckListing, face: CardFace, label: String, open: Callable, tools: Array) -> DeckCard:
	var box := VBoxContainer.new()
	box.add_theme_constant_override(&"separation", 8)
	var card := (DECK.instantiate() as DeckCard).fill(listing, face)
	card.toggle_mode = false
	card.named(label)
	card.least = Vector2(0, 268)
	card.pressed.connect(open)
	box.add_child(card)
	var line := HFlowContainer.new()
	line.add_theme_constant_override(&"h_separation", 6)
	line.add_theme_constant_override(&"v_separation", 6)
	for tool: Control in tools: line.add_child(tool)
	box.add_child(line)
	%Grid.add_child(box)
	return card

func _button(text: String, run: Callable, label := "") -> UiButton:
	var out := UiButton.make(text, run)
	return out.named(label) if label else out

func _draft_tile(draft: UiTypes.DeckDraft) -> void:
	var at := state.formats.find_custom(func(f: UiTypes.FormatInfo) -> bool: return f.id == draft.format)
	var listing := _plain_listing(draft.name if draft.name else "New deck", "Not saved yet · %s · %s" % [state.formats[at].name, UiKit.plural(DeckCatalog.total(draft.deck.main), "card")])
	listing.colors = _cards.deck_colors(draft.deck)
	var open := func() -> void: menus.edit(Menus.Opening.new(draft.format, null, draft))
	_tile(listing, _cards.cover_of(draft.deck, draft.cover), "Continue " + listing.name, open, [_button("Continue", open), UiButton.tool("graveyard", "Discard the unsaved deck", func() -> void:
		AskSheet.ask(menus, "Discard the unsaved deck?", "This cannot be undone.", "Discard", func() -> void:
			state.keep_draft.call(null)
			_show(_format), true), true)])

func _deck_tile(i: int) -> void:
	var d := _decks[i]
	var side := DeckCatalog.total(d.deck.sideboard)
	var look := _plain_listing(d.name, ("Not ready to play · " if d.unfinished else "" if d.local else "Supplied deck · ") + UiKit.plural(DeckCatalog.total(d.deck.main), "card") + (", %d in the sideboard" % side if side else ""))
	look.colors = d.colors
	look.hero = d.hero
	var play := _button("Play", func() -> void:
		menus.saved_format = _format
		menus.saved_index = i
		menus.go("play"), "Play " + d.name)
	play.disabled = d.unfinished
	var tools: Array[Control] = [play, UiButton.tool("library", "Copy " + d.name, _copy.bind(d), true), UiButton.tool("log", "Copy the list of " + d.name, func() -> void:
		DisplayServer.clipboard_set(_cards.deck_text(d.name, d.deck, false))
		_say("The list of %s is copied." % d.name), true)]
	if d.local:
		tools.append(UiButton.tool("spell", "Rename " + d.name, _rename.bind(d), true))
		tools.append(UiButton.tool("graveyard", "Delete " + d.name, func() -> void:
			AskSheet.ask(menus, "Delete “%s”?" % d.name, "The deck is deleted from this device.", "Delete", _delete.bind(d), true), true))
	_tile(look, _cards.cover_of(d.deck, d.cover), ("Edit " if d.local else "Edit a copy of ") + d.name, func() -> void: menus.edit(Menus.Opening.new(_format, d)), tools)

func _store(old: UiTypes.DeckListing, item: UiTypes.DeckListing) -> void:
	var problem: String = state.store_deck.call(_format, old, item)
	if problem: return menus.error(problem)
	_show(_format)

func _again(d: UiTypes.DeckListing, name: String) -> UiTypes.DeckListing:
	var out := _plain_listing(name, d.description)
	out.colors = d.colors
	out.cover = d.cover
	out.unfinished = d.unfinished
	out.hero = d.hero
	out.deck = DeckCatalog.copy_deck(d.deck)
	return out

func _copy(d: UiTypes.DeckListing) -> void: _store(null, _again(d, d.name.left(74) + " copy"))

func _rename(d: UiTypes.DeckListing) -> void:
	var sheet := PopupSheet.show_popup(menus, "Rename deck")
	var field := preload("res://ui/parts/search_field.tscn").instantiate() as SearchField
	field.symbol = ""
	sheet.body.add_child(field)
	field.setup("Deck name", "Name your deck")
	field.text = d.name
	var edit := field.get_node(^"%Edit") as LineEdit
	edit.max_length = 80
	var done := func() -> void:
		var name := field.text.strip_edges()
		if name == "": return
		sheet.dismiss()
		var item := _again(d, name)
		item.key = d.key
		_store(d, item)
	field.submitted.connect(done)
	sheet.offer("Cancel")
	sheet.offer("Rename", done, true)
	edit.grab_focus.call_deferred()
	edit.select_all.call_deferred()

func _delete(d: UiTypes.DeckListing) -> void:
	var at := _decks.find(d)
	var problem: String = state.store_deck.call(_format, d, null)
	if problem: return menus.error(problem)
	if menus.plan and menus.plan.format == _format:
		for seat in menus.plan.seats:
			if seat.deck == at: seat.deck = 0
			elif seat.deck > at: seat.deck -= 1
	_show(_format)
