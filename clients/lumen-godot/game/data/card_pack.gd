# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardPack
extends RefCounted
## Presentation data and decks that come with a card database. Imported files are untrusted: `parse`
## checks the shape and keeps only what is understood, and every text gets a longest length.

const COLORS: PackedStringArray = ["W", "U", "B", "R", "G"]
const BASICS := {"Plains": "W", "Island": "U", "Swamp": "B", "Mountain": "R", "Forest": "G"}
const RARITIES: PackedStringArray = ["common", "uncommon", "rare", "mythic"]
const COLOR_WORDS := {"W": "white", "U": "blue", "B": "black", "R": "red", "G": "green"}
const MOST_DECKS := 100
const MOST_ENTRIES := UiTypes.MOST_ENTRIES
const MOST_BYTES := 32 * 1024 * 1024

## Why the file was refused. Empty when all is well.
var problem := ""
var format_id := ""
var decks: Array[UiTypes.DeckListing] = []
## Format id to Array[UiTypes.DeckListing].
var by_format := {}
var local_path := ""
var _saved := {}
var _read_only := false
## Card id to the fields of the file: name, description, cost, types, art, signature, ...
var cards := {}

static var _slug := RegEx.create_from_string("[^a-z0-9_]")

static func parse(text: String) -> CardPack:
	var pack := CardPack.new()
	var reader := JSON.new()
	if reader.parse(text) != OK or not reader.data is Dictionary:
		pack.problem = "This is not a deck file."
		return pack
	var data: Dictionary = reader.data
	pack.format_id = _text(data.get("formatId"), 80)
	pack.decks = pack._listings(data.get("decks"))
	if data.get("byFormat") is Dictionary:
		for id: String in data.byFormat: pack.by_format[id] = pack._listings(data.byFormat[id])
	if data.get("cards") is Dictionary:
		for id: String in data.cards: if data.cards[id] is Dictionary: pack.cards[id] = data.cards[id]
	return pack

func _listings(value: Variant) -> Array[UiTypes.DeckListing]:
	var out: Array[UiTypes.DeckListing] = []
	if not value is Array or value.is_empty() or value.size() > MOST_DECKS:
		problem = "Choose a deck file with a decks array."
		return out
	for entry: Variant in value:
		if not entry is Dictionary or not entry.get("name") is String or not _is_deck(entry.get("deck")):
			problem = "Each deck needs a name and main and sideboard lists."
			return out
		var listing := UiTypes.DeckListing.new()
		listing.id = _text(entry.get("id"), 80)
		listing.name = _text(entry.name, 80)
		listing.description = _text(entry.get("description"), 300)
		listing.colors = _colors(entry.get("colors"))
		listing.hero = _text(entry.get("hero"), 80)
		listing.deck = (entry.deck as Dictionary).duplicate(true)
		if listing.deck.get("sideboard") == null: listing.deck.sideboard = []
		out.append(listing)
	return out

static func _is_deck(value: Variant) -> bool:
	if not value is Dictionary: return false
	var command: Variant = value.get("commandZone", [])
	return _is_list(value.get("main")) and (value.get("sideboard") == null or _is_list(value.sideboard)) \
		and command is Array and command.size() <= MOST_ENTRIES and (command as Array).all(func(c: Variant) -> bool: return c is String)

static func _is_list(value: Variant) -> bool:
	return value is Array and value.size() <= MOST_ENTRIES and (value as Array).all(func(e: Variant) -> bool:
		return e is Dictionary and e.get("cardDefId") is String and e.get("count") is float \
			and e.count > 0 and e.count <= 9007199254740991.0 and e.count == floorf(e.count))

static func _text(value: Variant, longest: int) -> String: return (value as String).left(longest) if value is String else ""
static func _number(value: Variant, otherwise := 0) -> int: return int(value) if value is float or value is int else otherwise
## In the order of the color wheel.
static func _colors(value: Variant) -> PackedStringArray:
	var out := PackedStringArray()
	if value is Array or value is PackedStringArray: for c in COLORS: if c in value: out.append(c)
	return out

# ------------------------------------------------------------------------ faces

func meta(id: Variant) -> Dictionary: return cards.get(id, {})
func description(id: Variant) -> String: return _text(meta(id).get("description"), 4000)
func is_token(id: Variant) -> bool: return meta(id).get("token") == true
## Name of the entrance or the board sweep of a card, or "".
func signature(id: Variant) -> String: return _text(meta(id).get("signature"), 40)
func sweep(id: Variant) -> String: return _text(meta(id).get("sweep"), 40)

## Printed face from the data of the pack alone, for menus.
func printed(id: String, loadout: UiTypes.Loadout = null) -> CardFace:
	var m := meta(id)
	var face := CardFace.new()
	face.id = id
	face.name = _text(m.get("name"), 60)
	if face.name == "": face.name = words(id)
	face.cost = _text(m.get("cost"), 60)
	if m.get("types") is Array: for t: Variant in m.types: face.types.append(str(t).to_upper().left(30))
	if m.get("colors") is Array: face.colors = _colors(m.colors)
	else: for c in COLORS: if c in face.cost: face.colors.append(c)
	face.text = _text(m.get("description"), 600)
	face.flavor = _text(m.get("flavor"), 300)
	face.type_line = _text(m.get("typeLine"), 80)
	if face.type_line == "": face.type_line = _title_case(face.types)
	face.has_stats = m.get("power") is float and m.get("toughness") is float
	face.power = _number(m.get("power"))
	face.toughness = _number(m.get("toughness"))
	face.base_power = face.power
	face.base_toughness = face.toughness
	face.rarity = _text(m.get("rarity"), 10)
	if face.rarity not in RARITIES: face.rarity = "common"
	face.art = _slug.sub(_text(m.get("art"), 60), "", true)
	face.style = "borderless" if face.rarity == "mythic" else "standard"
	face.foil = face.rarity == "mythic"
	if loadout:
		face.style = loadout.styles.get(id, face.style)
		face.foil = loadout.foils.get(id, face.foil)
	face.token = m.get("token") == true
	face.land_color = _text(m.get("land"), 8)
	if face.land_color not in COLORS: face.land_color = ""
	if face.land_color == "" and "LAND" in face.types: for c in COLORS: if face.land_color == "" and face.text.containsn(COLOR_WORDS[c]): face.land_color = c
	return face

## Current face of a visible object of a view. Null while its identity is hidden.
func face_of(card: Dictionary, loadout: UiTypes.Loadout = null) -> CardFace:
	var now: Variant = card.get("evaluatedCharacteristics")
	if not card.get("cardDefId") is String or not now is Dictionary: return null
	var face := printed(card.cardDefId, loadout)
	var types := PackedStringArray()
	for t: String in now.cardTypes: types.append(t.to_upper())
	var subtypes := PackedStringArray(now.get("subtypes") if now.get("subtypes") else [])
	if face.cost == "" and now.manaCost: face.cost = now.manaCost
	face.colors = _colors(now.colors)
	if types: face.types = types
	if face.type_line == "": face.type_line = " — ".join([_title_case(types), " ".join(subtypes)].filter(func(s: String) -> bool: return s != ""))
	face.has_stats = now.power != null and now.toughness != null
	face.power = _number(now.power)
	face.toughness = _number(now.toughness)
	face.base_power = _number(now.get("basePower"), face.base_power)
	face.base_toughness = _number(now.get("baseToughness"), face.base_toughness)
	var counters: Dictionary = card.counters
	face.loyalty = counters.get("loyalty", counters.get("LOYALTY", -1))
	if face.land_color == "" and "LAND" in types:
		for s in subtypes: if s in BASICS and face.land_color == "": face.land_color = BASICS[s]
	return face

static func _title_case(types: PackedStringArray) -> String:
	return " ".join(Array(types).map(func(t: String) -> String: return t.left(1) + t.substr(1).to_lower()))

## Readable words from an identifier: "lumen.ember_fox" is "Ember Fox".
static func words(id: String) -> String:
	for prefix: String in ["test.", "demo.", "lumen."]: if id.begins_with(prefix): id = id.substr(prefix.length())
	id = RegEx.create_from_string("([a-z])([A-Z])").sub(id, "$1 $2", true)
	id = RegEx.create_from_string("[_.-]+").sub(id, " ", true).to_lower()
	return " ".join(Array(id.split(" ")).map(func(w: String) -> String: return w.left(1).to_upper() + w.substr(1)))

# ------------------------------------------------------------------------ decks

func _listed(format: String) -> Array[UiTypes.DeckListing]: return by_format.get(format, decks)

## Decks of a format without repeats, and which one each seat starts with:
## { decks: Array[UiTypes.DeckListing], defaults: PackedInt32Array }.
func decks_for(format: String) -> Dictionary:
	var unique: Array[UiTypes.DeckListing] = []
	var defaults := PackedInt32Array()
	for d in _listed(format):
		var at := unique.find_custom(func(x: UiTypes.DeckListing) -> bool: return x.name == d.name and x.deck == d.deck)
		if at < 0:
			at = unique.size()
			unique.append(d)
		defaults.append(at)
	unique.append_array(_saved.get(format, []))
	return {"decks": unique, "defaults": defaults}

## Decks as the engine wants them, one per choice. The first raid seat always holds the schemes.
func seat_decks(format: String, choices: PackedInt32Array) -> Array[Dictionary]:
	var unique: Array[UiTypes.DeckListing] = decks_for(format).decks
	var out: Array[Dictionary] = []
	for i in choices: out.append(unique[i if i >= 0 and i < unique.size() else 0].deck)
	if format != "raid-boss": return out
	var at := unique.find_custom(func(d: UiTypes.DeckListing) -> bool: return d.deck.get("commandZone", []) != [])
	for i in out.size():
		if i == 0 and out[i].get("commandZone", []): continue
		out[i] = out[i].merged({"commandZone": unique[at].deck.commandZone if i == 0 and at >= 0 else []}, true)
	return out

## Saved decks are scoped to the database digest and format. Refuse to overwrite
## malformed saves, but keep the supplied collection playable.
func load_decks(path: String) -> void:
	local_path = path
	if not FileAccess.file_exists(path): return
	_read_only = true
	if FileAccess.get_size(path) > MOST_BYTES: return
	var reader := JSON.new()
	if reader.parse(FileAccess.get_file_as_string(path)) != OK or not reader.data is Dictionary: return
	var parsed := CardPack.new()
	var next := {}
	for id: String in reader.data:
		next[id] = parsed._listings(reader.data[id])
		if parsed.problem: return
		for item: UiTypes.DeckListing in next[id]: item.local = true
	_saved = next
	_read_only = false

## Add, replace or delete a local listing. Publish only after the write succeeds.
func store_deck(format: String, old: UiTypes.DeckListing, item: UiTypes.DeckListing) -> String:
	if _read_only: return "Cannot edit the saved deck file. Back up and repair " + local_path
	var next := _saved.duplicate()
	var rows: Array = next.get(format, []).duplicate()
	if old:
		var index := rows.find(old)
		if index < 0: return "Reopen the deck before editing it."
		if item: rows[index] = item
		else: rows.remove_at(index)
	elif item: rows.append(item)
	if rows.size() > MOST_DECKS: return "Delete a saved deck before adding another."
	if rows: next[format] = rows
	else: next.erase(format)
	var records := {}
	for key: String in next:
		records[key] = []
		for row: UiTypes.DeckListing in next[key]:
			records[key].append({"name": row.name, "deck": row.deck, "colors": row.colors, "description": row.description})
	var bytes := JSON.stringify(records).to_utf8_buffer()
	if bytes.size() > MOST_BYTES: return "Saved decks are full. Delete an old deck first."
	var file := FileAccess.open(local_path + ".new", FileAccess.WRITE)
	if not file or not file.store_buffer(bytes): return "Could not write saved decks. Check storage space and permissions."
	file.close()
	if DirAccess.rename_absolute(local_path + ".new", local_path) != OK: return "Could not replace saved decks. Check file permissions."
	if item: item.local = true
	_saved = next
	return ""
