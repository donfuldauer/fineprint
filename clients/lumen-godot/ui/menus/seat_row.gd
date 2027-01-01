# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SeatRow
extends PanelContainer
## Who sits on another chair, and with which deck.

signal changed

const LEVELS: Array[String] = ["apprentice", "adept", "archmage"]
var _seat: UiTypes.SeatSetup
var _decks: Array[UiTypes.DeckListing]
var _cards: Array[CardFace] = []

func fill(seat: UiTypes.SeatSetup, number: int, decks: Array[UiTypes.DeckListing], wrap := false, cards: Array[CardFace] = []) -> SeatRow:
	_cards = cards
	(%Kind as Segments).wrap = wrap
	(%Level as Segments).wrap = wrap
	_seat = seat
	_decks = decks
	var who := "Player %d" % number
	(%Who as Label).text = who
	(%Prev as UiButton).named("Previous deck for " + who)
	(%Next as UiButton).named("Next deck for " + who)
	(%Prev as UiButton).pressed.connect(_turn.bind(-1))
	(%Next as UiButton).pressed.connect(_turn.bind(1))
	(%Kind as Segments).setup(who + " is played by", ["Bot", "Person"], [false, true], seat.human, ["bot", "person"]).chosen.connect(func(v: Variant) -> void:
		seat.human = v
		_paint()
		changed.emit())
	(%Level as Segments).setup("Skill of " + who, ["Apprentice", "Adept", "Archmage"], LEVELS, seat.difficulty).chosen.connect(func(v: Variant) -> void: seat.difficulty = v)
	_paint()
	return self

func _turn(by: int) -> void:
	if _decks.is_empty(): return
	for i in _decks.size():
		_seat.deck = posmod(_seat.deck + by, _decks.size())
		if not _decks[_seat.deck].unfinished: break
	_paint()
	changed.emit()

func _paint() -> void:
	var deck: UiTypes.DeckListing = _decks[_seat.deck] if _seat.deck < _decks.size() else null
	(%Deck as Label).text = deck.name if deck else "No deck"
	(%Cover as ArtPicture).hue = UiKit.hue(deck.colors if deck else PackedStringArray())
	(%Cover as ArtPicture).show_front(deck, DeckCatalog.of(_cards).face_of(deck.cover) if deck and deck.cover else null)
	(%Tint as Control).modulate = UiKit.hue(deck.colors if deck else PackedStringArray())
	(%Level as Segments).enable(not _seat.human)

func fit(narrow: bool) -> void:
	(%Choices as BoxContainer).vertical = narrow
	(%Gap as Control).visible = not narrow
	# One above the other, they fill the row, which leaves a long one free to wrap.
	for part: Segments in [%Kind, %Level]: part.size_flags_horizontal = SIZE_EXPAND_FILL if narrow else SIZE_FILL
