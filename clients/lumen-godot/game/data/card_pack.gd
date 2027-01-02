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
const COLOR_WORDS := {"W": "white", "U": "blue", "B": "black", "R": "red", "G": "green", "C": "colorless"}
const SUPERTYPES: PackedStringArray = ["Basic", "Legendary", "Snow", "World", "Ongoing", "Host", "Token"]
const LONGEST_NAME := 256
const LONGEST_TEXT := 4000
const MOST_DECKS := 100
const MOST_ENTRIES := UiTypes.MOST_ENTRIES
const MOST_BYTES := 32 * 1024 * 1024

## Why the file was refused. Empty when all is well.
var problem := ""
var format_id := ""
var decks: Array[UiTypes.DeckListing] = []
## Format id to Array[UiTypes.DeckListing].
var by_format := {}
## Format id to the supplied decks that the engine accepts, for formats that don't take them as they are.
var fit := {}
var local_path := ""
var _saved := {}
var _read_only := false
## Card id to the fields of the file: name, description, cost, types, art, signature, ...
var cards := {}
## Printed words of subtypes that the engine knows by other names. Learned from the engine and these cards.
var kinds: Dictionary[String, String] = {}

static var _slug := RegEx.create_from_string("[^a-z0-9_]")
## The part of a sentence that says which mana is added.
static var _adds := RegEx.create_from_string("(?i)\\badds?\\b([^.\\n]*)")
## Sample cards are named by their id.
static var _sample := RegEx.create_from_string("^(test|demo|lumen)\\.")
static var _symbol := RegEx.create_from_string("\\{([^{}]{1,8})\\}")
static var _any := RegEx.create_from_string("(?i)\\bany (one |single )?(color|type)\\b|\\bany combination of colors\\b|\\bof each color\\b")
## "red or green mana" in words.
static var _named := RegEx.create_from_string("\\b(?:white|blue|black|red|green|colorless)\\b(?:(?:,| or| and)+ (?:white|blue|black|red|green|colorless)\\b)* mana\\b")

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
		listing.cover = _text(entry.get("cover"), 200)
		listing.key = _text(entry.get("key"), 40)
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
func description(id: Variant) -> String: return _text(meta(id).get("description"), LONGEST_TEXT)
func is_token(id: Variant) -> bool: return meta(id).get("token") == true
## Name of the entrance or the board sweep of a card, or "".
func signature(id: Variant) -> String: return _text(meta(id).get("signature"), 40)
func sweep(id: Variant) -> String: return _text(meta(id).get("sweep"), 40)

## Printed face from the data of the pack alone, for menus.
func printed(id: String, loadout: UiTypes.Loadout = null) -> CardFace:
	var m := meta(id)
	var face := CardFace.new()
	face.id = id
	face.name = _text(m.get("name"), LONGEST_NAME)
	if face.name == "": face.name = words(id)
	face.cost = _text(m.get("cost"), 60)
	if m.get("types") is Array: for t: Variant in m.types: face.types.append(str(t).to_upper().left(30))
	if m.get("colors") is Array: face.colors = _colors(m.colors)
	else: for c in COLORS: if c in face.cost: face.colors.append(c)
	face.text = _text(m.get("description"), LONGEST_TEXT)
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
	face.edition = _text(m.get("set"), 12).to_upper()
	if "LAND" in face.types: face.land_colors = land_colors(face.type_line.split(" ", false), face.text)
	# A pack may name the color of a land that comes without text.
	var given := _text(m.get("land"), 1)
	if face.land_colors.is_empty() and face.text == "" and given in COLORS: face.land_colors = PackedStringArray([given])
	return face

## All mana that a land makes, in the order of the color wheel, colorless last. Empty when it makes none.
static func land_colors(subtypes: PackedStringArray, text: String) -> PackedStringArray:
	var found := {}
	for s in subtypes: if s in BASICS: found[BASICS[s]] = true
	for clause in _adds.search_all(text):
		var words_ := clause.get_string(1).to_lower()
		if _any.search(words_): for c in COLORS: found[c] = true
		for symbol in _symbol.search_all(words_): for part in symbol.get_string(1).to_upper().split("/"): found[part] = true
		for run in _named.search_all(words_): for c: String in COLOR_WORDS: if COLOR_WORDS[c] in run.get_string().replace(",", "").split(" "): found[c] = true
	var out := PackedStringArray()
	for c: String in COLOR_WORDS: if c in found: out.append(c)
	return out

## Current face of a visible object of a view. Null while its identity is hidden.
func face_of(card: Dictionary, loadout: UiTypes.Loadout = null) -> CardFace:
	var now: Variant = card.get("evaluatedCharacteristics")
	if not card.get("cardDefId") is String or not now is Dictionary: return null
	var face := printed(card.cardDefId, loadout)
	# A card that shows its other side reads as that side.
	var side := CardReading.shown_side(face.name, face.text, str(now.get("name")))
	if side[0] != face.name and not face.name.begins_with(side[0] + " // "):
		face.name = side[0]
		face.text = side[1]
	# A token that an effect defines isn't in the pack, and its id is only a hash.
	if _text(meta(card.cardDefId).get("name"), LONGEST_NAME) == "":
		var given := _text(now.get("name"), LONGEST_NAME)
		if given: face.name = words(given) if _sample.search(given) else given
	var types := PackedStringArray()
	for t: String in now.cardTypes: types.append(t.to_upper())
	var subtypes := PackedStringArray(now.get("subtypes") if now.get("subtypes") else [])
	if face.cost == "" and now.manaCost: face.cost = now.manaCost
	face.colors = _colors(now.colors)
	if types: face.types = types
	if types: face.type_line = _type_line(face.type_line, types, PackedStringArray(Array(subtypes).map(kind)))
	face.has_stats = now.power != null and now.toughness != null
	face.power = _number(now.power)
	face.toughness = _number(now.toughness)
	face.base_power = _number(now.get("basePower"), face.base_power)
	face.base_toughness = _number(now.get("baseToughness"), face.base_toughness)
	var counters: Dictionary = card.counters
	face.loyalty = counters.get("loyalty", counters.get("LOYALTY", -1))
	if "LAND" in types:
		# A land that lost its printed abilities makes only what its present types give.
		var keeps: bool = not now.get("abilities") is Array or (now.abilities as Array).any(func(a: Variant) -> bool: return a is Dictionary and a.get("textSpan") != null)
		var made := land_colors(subtypes, face.text if keeps else "")
		if made or face.text: face.land_colors = made
	else: face.land_colors = PackedStringArray()
	return face

## A subtype in the words of the cards.
func kind(name: String) -> String: return kinds.get(name, name)

## A few cards that together show every printed subtype, those with the fewest first: the subtypes of
## the front by card id.
func kind_samples() -> Dictionary:
	var all: Array[Array] = []
	for id: String in cards:
		var line := _text(meta(id).get("typeLine"), 256).get_slice(" // ", 0)
		if "—" in line: all.append([id, line.get_slice("—", 1).split(" ", false)])
	all.sort_custom(func(a: Array, b: Array) -> bool: return a[1].size() < b[1].size() or (a[1].size() == b[1].size() and a[0] < b[0]))
	var out := {}
	var seen := {}
	for entry in all:
		if Array(entry[1]).all(func(k: String) -> bool: return k in seen): continue
		for k: String in entry[1]: seen[k] = true
		out[entry[0]] = Array(entry[1])
	return out

## The present types and subtypes. The engine doesn't report supertypes, so the printed ones stay.
static func _type_line(printed_line: String, types: PackedStringArray, subtypes: PackedStringArray) -> String:
	var left := PackedStringArray()
	for word in printed_line.get_slice("—", 0).split(" ", false): if word in SUPERTYPES: left.append(word)
	left.append(_title_case(types))
	return " ".join(left) + (" — " + " ".join(subtypes) if subtypes else "")

static func _title_case(types: PackedStringArray) -> String:
	return " ".join(Array(types).map(func(t: String) -> String: return t.left(1) + t.substr(1).to_lower()))

## Readable words from an identifier: "lumen.ember_fox" is "Ember Fox".
static func words(id: String) -> String:
	for prefix: String in ["test.", "demo.", "lumen."]: if id.begins_with(prefix): id = id.substr(prefix.length())
	id = RegEx.create_from_string("([a-z])([A-Z])").sub(id, "$1 $2", true)
	id = RegEx.create_from_string("[_.-]+").sub(id, " ", true).to_lower()
	return " ".join(Array(id.split(" ")).map(func(w: String) -> String: return w.left(1).to_upper() + w.substr(1)))

# ------------------------------------------------------------------------ decks

func _listed(format: String) -> Array[UiTypes.DeckListing]: return fit.get(format, by_format.get(format, decks))

## Decks of a format without repeats, and which one each seat starts with:
## { decks: Array[UiTypes.DeckListing], defaults: PackedInt32Array }. Both can be empty.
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
	for i in choices: out.append(unique[i if i >= 0 and i < unique.size() else 0].deck if unique else {"main": [], "sideboard": []})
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
		var keys := {}
		for i: int in next[id].size():
			var item: UiTypes.DeckListing = next[id][i]
			item.local = true
			# Older files have no keys.
			if item.key == "" or item.key in keys: item.key = "old-%d" % i
			keys[item.key] = true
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
	if item and item.key == "": item.key = old.key if old else Crypto.new().generate_random_bytes(12).hex_encode()
	if rows.size() > MOST_DECKS: return "Delete a saved deck before adding another."
	if rows: next[format] = rows
	else: next.erase(format)
	var records := {}
	for key: String in next:
		records[key] = []
		for row: UiTypes.DeckListing in next[key]:
			records[key].append({"name": row.name, "deck": row.deck, "colors": row.colors, "description": row.description, "cover": row.cover, "key": row.key})
	var bytes := JSON.stringify(records).to_utf8_buffer()
	if bytes.size() > MOST_BYTES: return "Saved decks are full. Delete an old deck first."
	var file := FileAccess.open(local_path + ".new", FileAccess.WRITE)
	if not file or not file.store_buffer(bytes): return "Could not write saved decks. Check storage space and permissions."
	file.close()
	if DirAccess.rename_absolute(local_path + ".new", local_path) != OK: return "Could not replace saved decks. Check file permissions."
	if item: item.local = true
	_saved = next
	return ""

## Every saved deck as [format, DeckListing].
func saved_decks() -> Array[Array]:
	var out: Array[Array] = []
	for id: String in _saved: for item: UiTypes.DeckListing in _saved[id]: out.append([id, item])
	return out

# ------------------------------------------------------------------------ draft

var _draft: UiTypes.DeckDraft
var _draft_read := false

func _draft_path() -> String: return local_path.trim_suffix(".decks.json") + ".draft.json"

## The unsaved work of the deck builder, or null.
func read_draft() -> UiTypes.DeckDraft:
	if _draft_read: return _draft
	_draft_read = true
	var path := _draft_path()
	if local_path == "" or not FileAccess.file_exists(path) or FileAccess.get_size(path) > MOST_BYTES: return null
	var reader := JSON.new()
	if reader.parse(FileAccess.get_file_as_string(path)) != OK or not reader.data is Dictionary: return null
	var found := CardPack.new()._listings([reader.data])
	if found.is_empty(): return null
	var out := UiTypes.DeckDraft.new()
	out.format = _text(reader.data.get("format"), 80)
	out.name = found[0].name
	out.cover = found[0].cover
	out.deck = found[0].deck
	if (_saved.get(out.format, []) as Array).any(func(d: UiTypes.DeckListing) -> bool: return d.key == found[0].key): out.key = found[0].key
	_draft = out
	return _draft

func keep_draft(draft: UiTypes.DeckDraft) -> void:
	_draft = draft
	_draft_read = true
	if local_path == "": return
	if draft == null:
		if FileAccess.file_exists(_draft_path()): DirAccess.remove_absolute(_draft_path())
		return
	var file := FileAccess.open(_draft_path() + ".new", FileAccess.WRITE)
	if file == null: return
	var done := file.store_string(JSON.stringify({"format": draft.format, "key": draft.key, "name": draft.name, "cover": draft.cover, "deck": draft.deck}))
	file.close()
	if done: DirAccess.rename_absolute(_draft_path() + ".new", _draft_path())
