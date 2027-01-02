# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MenuWriter
extends RefCounted
## Writes the collection of the player down for the menus.

static func write(collection: Collection, save: SaveFile, resumable: bool) -> UiTypes.MenuState:
	var out := UiTypes.MenuState.new()
	out.decks = collection.pack.decks
	out.decks_for = collection.pack.decks_for
	out.inspect_deck = collection.inspect_deck
	out.import_list = collection.import_list
	out.store_deck = collection.pack.store_deck
	out.card_table = collection.card_table
	out.draft = collection.pack.read_draft
	out.keep_draft = collection.pack.keep_draft
	out.card_gaps = collection.card_gaps
	out.deck_gaps = collection.deck_gaps
	out.formats = collection.formats
	out.collection = collection.label
	out.imported = not collection.showcase
	out.aside = collection.aside
	out.loadout = save.loadout
	out.settings = save.settings
	out.resumable = resumable
	for id in _ranked(collection): out.cards.append(collection.pack.printed(id, save.loadout))
	return out

## The cards with their own pictures lead, grandest first.
static func _ranked(collection: Collection) -> Array[String]:
	var pack := collection.pack
	var ids := {}
	for id: String in pack.cards: if not collection.showcase or pack.meta(id).get("art"): ids[id] = true
	for list: Array in [pack.decks] + pack.by_format.values():
		for d: UiTypes.DeckListing in list:
			for c: Dictionary in d.deck.main + d.deck.sideboard: ids[c.cardDefId] = true
			for id: String in d.deck.get("commandZone", []): ids[id] = true
	var lead := {}
	for d in pack.decks: for c: Dictionary in d.deck.main: lead[c.cardDefId] = true
	var ranks: Array[Array] = []
	for id: String in ids:
		var m := pack.meta(id)
		var rarity := CardPack.RARITIES.find(m.get("rarity") if m.get("rarity") is String else "common")
		# The number of the card keeps equals in order.
		ranks.append([(0 if id in lead else 10) + (5 if m.get("land") or "Land" in (m.types if m.get("types") is Array else []) else 4 if m.get("token") else 3 - rarity), ranks.size(), id])
	ranks.sort()
	var out: Array[String] = []
	for r in ranks: out.append(r[2])
	return out

## Home of a deck, from its id. A deck of an unknown home gets the first place.
static func home_of(deck: UiTypes.DeckListing) -> String:
	return deck.id if deck and deck.id != "auto" and deck.id in SaveFile.BATTLEFIELDS else World.FALLBACK

static func chosen_deck(collection: Collection, save: SaveFile) -> UiTypes.DeckListing:
	var decks := collection.pack.decks
	return decks[save.loadout.deck if save.loadout.deck < decks.size() else 0]

## The place behind the menus.
static func home(collection: Collection, save: SaveFile) -> String:
	return home_of(chosen_deck(collection, save)) if save.loadout.battlefield == "auto" else save.loadout.battlefield

## Lead card of the chosen deck, or null.
static func cover(collection: Collection, save: SaveFile) -> CardFace:
	var hero := chosen_deck(collection, save).hero
	for id: String in collection.pack.cards: if hero and id.get_slice(".", 1) == hero: return collection.pack.printed(id, save.loadout)
	return null
