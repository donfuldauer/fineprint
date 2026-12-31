# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage
## Choose a deck, the opponents and the table.

const DECK := preload("res://ui/menus/deck_card.tscn")
const SEAT := preload("res://ui/menus/seat_row.tscn")
const WARE := preload("res://ui/menus/ware.tscn")

var _plan: Menus.Plan
var _decks: Array[UiTypes.DeckListing] = []
var _defaults: PackedInt32Array
var _seed_ok := true
## Decks that the note about unread cards is for, and the note itself by card id.
var _asked := PackedInt32Array()
var _gaps := {}

func build() -> void:
	(%BuildDeck as UiButton).visible = not state.formats.is_empty() and state.store_deck.is_valid()
	(%BuildDeck as UiButton).pressed.connect(func() -> void: menus.edit(Menus.Opening.new(_plan.format, _decks[_plan.seats[0].deck] if _decks else null)))
	(%Start as PrimaryButton).pressed.connect(_begin)
	(%Unread as UiButton).pressed.connect(func() -> void: GapSheet.show_gaps(menus, _gaps, state.cards))
	if state.formats.is_empty():
		(%Decks as Control).hide()
		(%Lower as Control).hide()
		(%NoFormat as Control).show()
		(%Start as PrimaryButton).disabled = true
		return
	_plan = menus.plan
	var preferred := menus.saved_format if menus.saved_format else _plan.format if _plan else ""
	var at := state.formats.find_custom(func(f: UiTypes.FormatInfo) -> bool: return f.id == preferred)
	var format := state.formats[maxi(at, 0)]
	var lists: Dictionary = state.decks_for.call(format.id)
	_decks.assign(lists.decks)
	_defaults = lists.defaults
	if _plan == null or _plan.format != format.id:
		_plan = Menus.Plan.new()
		_plan.format = format.id
		_plan.seed = Menus.roll()
		_plan.battlefield = state.loadout.battlefield
		for i in format.min_players: _plan.seats.append(_seat(i))
		if _decks and menus.plan == null: _plan.seats[0].deck = _safe(state.loadout.deck)
		menus.plan = _plan
	if menus.saved_format == format.id: _plan.seats[0].deck = menus.saved_index
	menus.saved_format = ""
	menus.saved_index = -1
	for s in _plan.seats: s.deck = _safe(s.deck)
	(%ShelfScroll as Control).visible = not _decks.is_empty()
	if _decks: _shelf()
	else:
		(%NoFormat as Label).text = "None of the supplied decks fits %s. Build one to play." % format.name
		(%NoFormat as Control).show()
	_format(format)
	(%Length as Segments).setup("Match length", ["Best of 1", "Best of 3"], [1, 3], state.loadout.best_of).chosen.connect(func(n: Variant) -> void: menus.save_loadout({"best_of": n}))
	_places()
	(%Watch as ToggleRow).setup("Let a bot play my deck", "Sit back and watch the match", not _plan.seats[0].human, func(on: bool) -> void:
		_plan.seats[0].human = not on
		_say())
	var edit := %Seed.get_node(^"%Edit") as LineEdit
	(%Seed as SearchField).setup("Match seed", "")
	edit.text = str(_plan.seed)
	(%Seed as SearchField).typed.connect(_typed)
	(%Dice as UiButton).pressed.connect(func() -> void:
		_plan.seed = Menus.roll()
		_plan.pinned = false
		edit.text = str(_plan.seed)
		_typed(edit.text, false)
		UiKit.sfx("card.shuffle"))
	_seats()

## The deck itself, or the first one that can be played.
func _safe(n: int) -> int:
	if n >= 0 and n < _decks.size() and not _decks[n].unfinished: return n
	return maxi(0, _decks.find_custom(func(d: UiTypes.DeckListing) -> bool: return not d.unfinished))
func _ready_to_play() -> bool: return _plan.seats.all(func(s: UiTypes.SeatSetup) -> bool: return s.deck < _decks.size() and not _decks[s.deck].unfinished)
func _seat(i: int) -> UiTypes.SeatSetup:
	var s := UiTypes.SeatSetup.new()
	s.human = i == 0
	s.deck = _safe(_defaults[i] if i < _defaults.size() else i % maxi(1, _decks.size()))
	return s

func _shelf() -> void:
	var cards: Array[UiButton] = []
	for i in _decks.size():
		var card := (DECK.instantiate() as DeckCard).fill(_decks[i], DeckCatalog.of(state.cards).face_of(_decks[i].cover) if _decks[i].cover else null)
		if _decks[i].unfinished:
			card.disabled = true
			card.modulate.a = 0.55
		card.mouse_entered.connect(_preview.bind(i))
		cards.append(card)
		%Shelf.add_child(card)
		UiKit.enter(card, mini(i, 5) * 0.07, Vector2(0, 14), 0.7)
	%Shelf.add_child(Radio.new(cards, _plan.seats[0].deck, func(i: int) -> void:
		_plan.seats[0].deck = i
		menus.save_loadout({"deck": i})
		_preview(i)
		_say()))

func _preview(i: int) -> void:
	if i < _decks.size() and UiCatalog.find(menus.catalog.battlefields, _decks[i].id): menus.preview({"battlefield": _decks[i].id})

func _format(format: UiTypes.FormatInfo) -> void:
	(%Blurb as Label).text = format.blurb
	(%Formats as Control).visible = state.formats.size() > 1
	(%FormatName as Control).visible = state.formats.size() > 1
	var names := PackedStringArray()
	var ids: Array = []
	for f in state.formats:
		names.append(f.name)
		ids.append(f.id)
	(%Formats as Segments).setup("Format", names, ids, format.id).chosen.connect(_change_format)
	(%PlayersRow as Control).visible = format.max_players > format.min_players
	var counts := PackedStringArray()
	var numbers: Array = []
	for n in range(format.min_players, format.max_players + 1):
		counts.append(str(n))
		numbers.append(n)
	# Many numbers fill lines of their own instead of widening the page.
	var many := counts.size() > 6
	(%Players as Segments).wrap = many
	(%Players as Control).size_flags_horizontal = SIZE_EXPAND_FILL if many else SIZE_SHRINK_BEGIN
	(%Players as Segments).setup("Players", counts, numbers, _plan.seats.size()).chosen.connect(func(n: Variant) -> void:
		while _plan.seats.size() > n: _plan.seats.pop_back()
		while _plan.seats.size() < n: _plan.seats.append(_seat(_plan.seats.size()))
		_seats())

## Keeps the player's own deck and skill choices when the new format has room for them.
func _change_format(id: Variant) -> void:
	var at := state.formats.find_custom(func(f: UiTypes.FormatInfo) -> bool: return f.id == id)
	var next: Dictionary = state.decks_for.call(id)
	var mine := _decks[_plan.seats[0].deck].name if _decks else ""
	var kept: int = next.decks.find_custom(func(d: UiTypes.DeckListing) -> bool: return d.name == mine and not d.unfinished)
	var seats: Array[UiTypes.SeatSetup] = []
	for i in state.formats[at].min_players:
		var old: UiTypes.SeatSetup = _plan.seats[i] if i < _plan.seats.size() else null
		var s := UiTypes.SeatSetup.new()
		s.human = old.human if old else i == 0
		s.difficulty = old.difficulty if old else "adept"
		s.deck = kept if i == 0 and kept >= 0 else next.defaults[i] if i < next.defaults.size() else 0
		seats.append(s)
	_plan.format = id
	_plan.seats = seats
	menus.render("play")

func _places() -> void:
	var tiles: Array[UiButton] = []
	var ids := PackedStringArray(["auto"])
	tiles.append((WARE.instantiate() as Ware).shaped(0.625, 0.0, false, true).fill("Match my deck", "The home of your deck").with_texture(preload("res://ui/pictures/place_auto.webp")).with_icon("spark"))
	for f in menus.catalog.battlefields:
		ids.append(f.id)
		tiles.append((WARE.instantiate() as Ware).shaped(0.625, 0.0, false, true).fill(f.name, f.note).with_texture(f.picture))
	for t in tiles: %Places.add_child(t)
	%Places.add_child(Radio.new(tiles, ids.find(_plan.battlefield), func(i: int) -> void:
		_plan.battlefield = ids[i]
		menus.save_loadout({"battlefield": ids[i]})
		if i: menus.preview({"battlefield": ids[i]})
		else: _preview(_plan.seats[0].deck)))

func _seats() -> void:
	UiKit.clear(%Seats)
	(%LengthRow as Control).visible = _plan.seats.size() == 2
	(%Others as Divider).text = "Opponents" if _plan.seats.size() > 2 else "Opponent"
	for i in range(1, _plan.seats.size()):
		var row := (SEAT.instantiate() as SeatRow).fill(_plan.seats[i], i + 1, _decks, size.x < 390, state.cards)
		row.changed.connect(_say)
		row.fit(UiKit.narrow(self))
		%Seats.add_child(row)
	_say()

func _say() -> void:
	var people := _plan.seats.filter(func(s: UiTypes.SeatSetup) -> bool: return s.human).size()
	var mine := _decks[_plan.seats[0].deck].name if _decks else ""
	(%Start as PrimaryButton).say("Start the match", "Watch the bots play" if people == 0 else "Shared device: hands stay hidden between turns" if people > 1 else mine, _seed_ok and _ready_to_play())
	_look_for_gaps()

## Tells which cards of these decks the engine doesn't fully know. It never holds up the match.
func _look_for_gaps() -> void:
	if _decks.is_empty() or not state.deck_gaps.is_valid(): return
	var choices := PackedInt32Array(_plan.seats.map(func(s: UiTypes.SeatSetup) -> int: return s.deck))
	if choices == _asked: return
	_asked = choices
	(%Unread as Control).hide()
	var gaps: Dictionary = await state.deck_gaps.call(_plan.format, choices)
	# Another choice was made meanwhile.
	if not is_inside_tree() or choices != _asked or gaps.is_empty(): return
	_gaps = gaps
	var text := "1 card in these decks is not fully read. Its unread lines do nothing." if gaps.size() == 1 else "%d cards in these decks are not fully read. Those lines do nothing." % gaps.size()
	(%UnreadText as Label).text = text
	(%Unread as UiButton).named(text)
	(%Unread as Control).show()

func _typed(text: String, pin := true) -> void:
	var v: Variant = Stepper.parse(text)
	_seed_ok = v != null and v >= 0
	(%Seed as Control).theme_type_variation = &"FieldBoxOn" if _seed_ok and (%Seed.get_node(^"%Edit") as Control).has_focus() else &"FieldBox" if _seed_ok else &"FieldBad"
	if _seed_ok:
		_plan.seed = v
		_plan.pinned = pin
	_say()

func _begin() -> void:
	if (%Start as BaseButton).disabled: return
	var match_setup := UiTypes.MatchSetup.new()
	match_setup.format = _plan.format
	match_setup.seed = _plan.seed
	match_setup.battlefield = _plan.battlefield
	match_setup.best_of = state.loadout.best_of if _plan.seats.size() == 2 else 1
	for s in _plan.seats:
		var copy := UiTypes.SeatSetup.new()
		copy.human = s.human
		copy.deck = s.deck
		copy.difficulty = s.difficulty
		match_setup.seats.append(copy)
	# A fresh table next time, unless the player typed a seed on purpose.
	if not _plan.pinned: _plan.seed = Menus.roll()
	menus.start_requested.emit(match_setup)

func fit() -> void:
	super()
	var narrow := UiKit.narrow(self)
	(%Lower as BoxContainer).vertical = size.x < 930
	(%Start as UiButton).least.x = minf(384.0, size.x - 36.0)
	(%Unread as UiButton).least.x = minf(560.0, size.x - 36.0)
	(%Lower as Control).add_theme_constant_override(&"separation", 16 if narrow else 35)
	(%Seed as Control).custom_minimum_size.x = minf(224.0, size.x - 180.0)
	# A long list needs the whole width.
	(%FormatRow as BoxContainer).vertical = narrow or state.formats.size() > 6
	(%Line as BoxContainer).vertical = narrow
	(%LengthRow as BoxContainer).vertical = narrow
	(%Places as AutoGrid).columns = 3 if narrow else 5
	for row in %Seats.get_children(): (row as SeatRow).fit(narrow)
	var shelf := %Shelf as AutoGrid
	var scroll := %ShelfScroll as ScrollContainer
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_SHOW_NEVER if narrow else ScrollContainer.SCROLL_MODE_DISABLED
	scroll.clip_contents = narrow
	# Room for the glow of the chosen deck, which the scrolling shelf would cut off.
	for side: String in ["left", "top", "right", "bottom"]: (%ShelfPad as Control).add_theme_constant_override("margin_" + side, 6 if narrow else 0)
	shelf.least_width = minf(240.0, size.x * 0.44)
	shelf.columns = maxi(1, _decks.size()) if narrow else 0
	shelf.custom_minimum_size.x = _decks.size() * (size.x * 0.62 + 16.8) if narrow else 0.0
	var height := 184.0 if UiKit.low(self) else 304.0 if narrow else clampf(size.y * 0.4, 208.0, 432.0)
	for c in shelf.shown(): (c as UiButton).least = Vector2(0, height)

func first_focus() -> Control: return %Start
