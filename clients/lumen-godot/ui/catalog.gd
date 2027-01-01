# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name DeckCatalog
extends RefCounted
## Everything the deck builder knows about cards and decks, without any page around it: search, filters,
## order, the mana of a deck, basic lands and deck lists as text. src/ui/catalog.ts in Lumen does the same.

const COLORS: Array[String] = ["W", "U", "B", "R", "G"]
const BIT := {"W": 1, "U": 2, "B": 4, "R": 8, "G": 16, "C": 32}
const ANY := 31
const NONE := 32
const RARITY: Array[String] = ["common", "uncommon", "rare", "mythic"]
const PERMANENT: Array[String] = ["CREATURE", "ARTIFACT", "ENCHANTMENT", "LAND", "LUMINARY", "PLANESWALKER", "BATTLE"]
const GROUPS: Array[Array] = [["CREATURE", "Creatures"], ["LAND", "Lands"], ["PLANESWALKER", "Planeswalkers"], ["LUMINARY", "Luminaries"], ["BATTLE", "Battles"],
	["INSTANT", "Instants"], ["SORCERY", "Sorceries"], ["ARTIFACT", "Artifacts"], ["ENCHANTMENT", "Enchantments"]]
const SHOWN: Array[String] = ["Creatures", "Planeswalkers", "Luminaries", "Battles", "Instants", "Sorceries", "Artifacts", "Enchantments", "Other cards", "Lands"]

static var _symbol := RegEx.create_from_string("\\{([^{}\\s]{1,6})\\}")
static var _spaces := RegEx.create_from_string("\\s+")
static var _piece := RegEx.create_from_string("(-(?=[^\\s-]))?(?:(\\()|(\\))|(?:([a-z]+)(>=|<=|!=|[:=<>])(?=[^\\s]))?(?:\"([^\"]*)\"?|([^\\s()\"]+)))")
static var _marks := {}
## The last collection. Searching tens of thousands of cards needs some preparation.
static var _known: DeckCatalog
static var _known_cards: Array[CardFace] = []

## One card, prepared for quick searches.
class Entry:
	var face: CardFace
	var id := ""
	## In lower case and without accents, like the next two.
	var name := ""
	var front := ""
	var type := ""
	var text := ""
	var value := 0
	var land := false
	var token := false
	## Bits of the printed colors.
	var colors := 0
	## Bits for the color buttons: a land counts as the mana it makes, and a card without color as colorless.
	var shade := 0
	## Printed colors, colors in the text and colors of made mana.
	var identity := 0

class Filters:
	var text := ""
	## W U B R G, C for colorless and M for two or more.
	var colors: Array[String] = []
	## Only these colors, or at least one of them.
	var only := true
	## 7 stands for seven or more.
	var values: Array[int] = []
	var types: Array[String] = []
	var rarities: Array[String] = []
	var edition := ""
	## Leaves out what the format doesn't allow.
	var legal := true
	## Leaves out cards with unread lines.
	var read := false
	## color, value, name or rarity.
	var sort := "color"

class Found:
	var cards: Array[Entry] = []
	## Parts of the search that make no sense, as typed.
	var odd := PackedStringArray()

class Stats:
	## Cards by mana value without the lands, 7 or more at the end.
	var creatures_at := PackedInt32Array([0, 0, 0, 0, 0, 0, 0, 0])
	var others_at := PackedInt32Array([0, 0, 0, 0, 0, 0, 0, 0])
	## Colored symbols in all costs, and lands that make each color.
	var needs := {"W": 0, "U": 0, "B": 0, "R": 0, "G": 0}
	var makes := {"W": 0, "U": 0, "B": 0, "R": 0, "G": 0}
	var lands := 0
	var creatures := 0
	var others := 0
	## Mean mana value of the cards that aren't lands.
	var average := 0.0

var entries: Dictionary[String, Entry] = {}
var sets: Array[String] = []
var _orders := {}
## Format id to its place in the rows of the table, and card id to its row.
var _formats := {}
var _rules := {}

static func of(cards: Array[CardFace]) -> DeckCatalog:
	if _known == null or not is_same(_known_cards, cards):
		_known = DeckCatalog.new(cards)
		_known_cards = cards
	return _known

func _init(cards: Array[CardFace]) -> void:
	var found := {}
	for face in cards:
		entries[face.id] = entry_of(face)
		if face.edition: found[face.edition] = true
	sets.assign(found.keys())
	sets.sort()

# ------------------------------------------------------------------------ cards

static func fold(text: String) -> String:
	text = text.to_lower()
	# Only a few texts need more work.
	if text.to_utf8_buffer().size() == text.length(): return text
	if _marks.is_empty():
		for pair: Array in [["a", "àáâãäåāăą"], ["c", "çćĉċč"], ["d", "ďđ"], ["e", "èéêëēĕėęě"], ["g", "ĝğġģ"], ["h", "ĥħ"], ["i", "ìíîïĩīĭįı"], ["j", "ĵ"], ["k", "ķ"],
				["l", "ĺļľ"], ["n", "ñńņň"], ["o", "òóôõöōŏő"], ["r", "ŕŗř"], ["s", "śŝşš"], ["t", "ţť"], ["u", "ùúûüũūŭůűų"], ["w", "ŵ"], ["y", "ýÿŷ"], ["z", "źżž"], ["'", "‘’"]]:
			for c: String in pair[1]: _marks[c] = pair[0]
	var out := ""
	for c in text: out += _marks.get(c, c)
	return out

static func bits(colors: Variant) -> int:
	var out := 0
	for c: String in colors: out |= BIT.get(c, 0)
	return out

static func symbols(text: String) -> PackedStringArray:
	var out := PackedStringArray()
	if "{" in text: for found in _symbol.search_all(text): out.append(found.get_string(1).to_upper())
	return out

static func count(mask: int) -> int:
	var out := 0
	while mask:
		mask &= mask - 1
		out += 1
	return out

## What a player reads on a card with two sides or two halves while there is little room.
static func front_name(name: String) -> String: return name.get_slice(" // ", 0)
static func is_land(face: CardFace) -> bool: return "LAND" in face.types
static func is_basic(face: CardFace) -> bool: return is_land(face) and (face.type_line + " ").to_lower().begins_with("basic ")

## Mana value of a printed cost. The halves of a spell count together, the back of any other card doesn't.
static func mana_value(face: CardFace) -> int:
	var cost := face.cost
	if " // " in cost and "INSTANT" not in face.types and "SORCERY" not in face.types: cost = cost.get_slice(" // ", 0)
	var out := 0
	for s in symbols(cost):
		var first := s.get_slice("/", 0)
		out += first.to_int() if first.is_valid_int() else 0 if s in ["X", "Y", "Z"] else 1
	return out

static func entry_of(face: CardFace) -> Entry:
	var out := Entry.new()
	out.face = face
	out.id = face.id
	out.name = fold(face.name)
	out.front = front_name(out.name)
	out.type = fold(face.type_line)
	out.text = fold(face.text)
	out.value = mana_value(face)
	out.land = is_land(face)
	out.token = face.token or "TOKEN" in face.types
	out.colors = bits(face.colors)
	var made := bits(face.land_colors) & ANY
	out.shade = out.colors if out.colors else made if made else NONE
	out.identity = out.colors | made
	for s in symbols(face.cost + face.text): for part in s.split("/"): out.identity |= BIT.get(part, 0) & ANY
	return out

func get_entry(id: String) -> Entry: return entries.get(id)
func face_of(id: String) -> CardFace: return entries[id].face if id in entries else null
func name_of(id: String) -> String: return entries[id].face.name if id in entries else id.left(80)

# --------------------------------------------------------------------- legality

## Legality and status arrive later than the cards: { formats, cards }, see LumenHost.card_catalog.
func learn(table: Dictionary) -> void:
	_formats.clear()
	for id: String in table.get("formats", []): _formats[id] = _formats.size()
	_rules = table.get("cards", {})

## L, B, R or N. "" when the database says nothing about the format.
func legality(id: String, format: String) -> String:
	if format not in _formats: return ""
	var row: String = _rules.get(id, "")
	return row[_formats[format]] if _formats[format] < row.length() - 1 else "N"

## Does any card name this format?
func judges(format: String) -> bool: return format in _formats

## The engine doesn't read every line of the card.
func unread(id: String) -> bool:
	var row: String = _rules.get(id, "")
	return row != "" and not row.ends_with("F")

## What the format says about the cards of a deck, as [id, text] pairs. The deck stays playable, as in the import.
func findings(deck: Dictionary, format: String) -> Array[Array]:
	var out: Array[Array] = []
	if not judges(format): return out
	var counts := {}
	for row: Dictionary in deck.main + deck.sideboard: counts[row.cardDefId] = counts.get(row.cardDefId, 0) + int(row.count)
	for id: String in deck.get("commandZone", []): if id not in counts: counts[id] = 1
	for id: String in counts:
		match legality(id, format):
			"B": out.append([id, "Banned in this format."])
			"N": out.append([id, "Not legal in this format."])
			"R": if counts[id] > 1: out.append([id, "Restricted in this format: only one copy."])
	return out

# ----------------------------------------------------------------------- search

func _shade_order(e: Entry) -> int:
	return 8 if e.land else 6 if count(e.colors) > 1 else {1: 1, 2: 2, 4: 3, 8: 4, 16: 5}.get(e.colors, 7)

func _order(sort: String) -> Array[Entry]:
	if sort in _orders: return _orders[sort]
	var keys: Array[Array] = []
	for id in entries:
		var e := entries[id]
		if e.token: continue
		var rank := 0
		match sort:
			"color": rank = _shade_order(e) * 10000 + mini(e.value, 9999)
			"value": rank = (1000000 if e.land else 0) + mini(e.value, 9999) * 10 + _shade_order(e)
			"rarity": rank = (3 - RARITY.find(e.face.rarity)) * 1000000 + _shade_order(e) * 10000 + mini(e.value, 9999)
		keys.append([rank, e.name, id])
	keys.sort()
	var out: Array[Entry] = []
	for key in keys: out.append(entries[key[2]])
	_orders[sort] = out
	return out

## `identity` limits the cards to the colors of a leader, when legality counts. -1 for no limit.
func find(filters: Filters, format: String, identity := -1) -> Found:
	var out := Found.new()
	var query := Query.new(filters.text, self)
	out.odd = query.odd
	var wanted := bits(filters.colors)
	var many := "M" in filters.colors
	var judged := filters.legal and judges(format)
	var at: int = _formats.get(format, 0)
	var fits: Array[Array] = [[], [], [], [], [], [], [], []]
	for e in _order(filters.sort):
		if many and count(e.shade & ANY) < 2: continue
		if wanted and ((e.shade & ~wanted) != 0 if filters.only else (e.shade & wanted) == 0): continue
		if filters.values and ((e.land and e.face.cost == "") or mini(7, e.value) not in filters.values): continue
		if filters.types and not filters.types.any(func(t: String) -> bool: return t in e.face.types): continue
		if filters.rarities and e.face.rarity not in filters.rarities: continue
		if filters.edition and e.face.edition != filters.edition: continue
		if filters.read and unread(e.id): continue
		if judged:
			var row: String = _rules.get(e.id, "")
			if at >= row.length() - 1 or (row[at] != "L" and row[at] != "R"): continue
		if filters.legal and identity >= 0 and e.identity & ~identity: continue
		if query.fits(e): fits[fit_of(e, query.phrase)].append(e)
	for part in fits: out.cards.append_array(part)
	return out

## How well plain words fit: the name itself, its start, a word of it, any part of it, the type, the text.
static func fit_of(e: Entry, phrase: String) -> int:
	if phrase == "" or e.name == phrase or e.front == phrase: return 0
	var at := e.name.find(phrase)
	if at == 0: return 2 if _in_word(e.name, phrase.length()) else 1
	if at > 0: return 4 if _in_word(e.name, at - 1) else 3
	var parts := phrase.split(" ")
	var named := true
	for p in parts:
		if p in e.name: continue
		named = false
		if p not in e.type: return 7
	return 5 if named else 6

static func _in_word(text: String, at: int) -> bool:
	if at >= text.length(): return false
	var c := text.unicode_at(at)
	return (c >= 97 and c <= 122) or (c >= 48 and c <= 57)

## Reads `t:goblin mv<=2 (c:r or c:g) -flying "draw a card"`. Never fails: what makes no sense is
## reported and skipped.
class Query:
	const KEYS := {"name": "name", "n": "name", "type": "type", "t": "type", "text": "text", "o": "text", "oracle": "text", "color": "color", "c": "color", "colour": "color",
		"id": "id", "identity": "id", "mv": "mv", "cmc": "mv", "mana": "mv", "pow": "pow", "power": "pow", "tou": "tou", "toughness": "tou",
		"r": "rarity", "rarity": "rarity", "s": "set", "e": "set", "set": "set", "legal": "legal", "f": "legal", "format": "legal", "banned": "banned", "is": "is"}
	const IS: Array[String] = ["land", "basic", "spell", "permanent", "legendary", "colorless", "multicolor", "unread"]
	const NAMED := {"white": 1, "blue": 2, "black": 4, "red": 8, "green": 16, "colorless": 0, "c": 0}
	const MULTI: Array[String] = ["m", "multi", "multicolor", "multicolored"]
	## Plain words, which also decide the order of the results.
	var phrase := ""
	var odd := PackedStringArray()
	var _whole := ""
	## The whole line may be a name with "or", brackets or a dash in it.
	var _named := false
	var _catalog: DeckCatalog
	var _parts: Array[RegExMatch] = []
	var _bare: Array[String] = []
	var _at := 0
	var _depth := 0
	## func(e: Entry) -> bool, or empty when all cards fit.
	var _test: Callable
	## The quick way for plain words.
	var _words := PackedStringArray()

	func _init(text: String, catalog: DeckCatalog) -> void:
		_catalog = catalog
		_whole = DeckCatalog._spaces.sub(DeckCatalog.fold(text.strip_edges()), " ", true)
		if _whole == "": return
		_parts = DeckCatalog._piece.search_all(_whole)
		_test = _any()
		phrase = " ".join(_bare)
		_named = _whole.length() > 1 and _whole != phrase
		if not _named: _words = PackedStringArray(_bare)

	func fits(e: Entry) -> bool:
		if _whole == "": return true
		if _words:
			for w in _words: if w not in e.name and w not in e.type and w not in e.text: return false
			return true
		return not _test.is_valid() or _test.call(e) or (_named and _whole in e.name)

	func _any() -> Callable:
		var options: Array[Callable] = []
		while true:
			var one := _all()
			if one.is_valid(): options.append(one)
			if _at >= _parts.size() or _parts[_at].get_string() != "or": break
			_at += 1
		if options.size() < 2: return options[0] if options else Callable()
		return func(e: Entry) -> bool:
			for t in options: if t.call(e): return true
			return false

	func _all() -> Callable:
		var needed: Array[Callable] = []
		while _at < _parts.size() and _parts[_at].get_string() != "or":
			var part := _parts[_at]
			if part.get_string(3):
				if _depth: break
				_at += 1
				continue
			_at += 1
			if part.get_string() == "and": continue
			var negative := part.get_string(1) != ""
			var test := Callable()
			if part.get_string(2):
				_depth += 1
				var before := _bare.size()
				test = _any()
				if negative: _bare.resize(before)
				_depth -= 1
				if _at < _parts.size() and _parts[_at].get_string(3): _at += 1
			else:
				var value := part.get_string(6) if part.get_start(6) >= 0 else part.get_string(7)
				var word := part.get_string(4)
				if word in KEYS:
					test = _keyed(KEYS[word], part.get_string(5), value)
					if not test.is_valid(): odd.append(part.get_string())
				else:
					var said := word + part.get_string(5) + value
					if said == "": continue
					if not negative: _bare.append(said)
					test = func(e: Entry) -> bool: return said in e.name or said in e.type or said in e.text
			if not test.is_valid(): continue
			needed.append((func(e: Entry) -> bool: return not test.call(e)) if negative else test)
		if needed.size() < 2: return needed[0] if needed else Callable()
		return func(e: Entry) -> bool:
			for t in needed: if not t.call(e): return false
			return true

	static func _compare(op: String, a: int, b: int) -> bool:
		match op:
			"!=": return a != b
			"<": return a < b
			">": return a > b
			"<=": return a <= b
			">=": return a >= b
		return a == b

	## One `key:value`. Empty when the value makes no sense.
	func _keyed(key: String, op: String, value: String) -> Callable:
		var plain := op == ":" or op == "="
		var number := value.to_int() if value.is_valid_int() and value.length() <= 4 and value.unicode_at(0) >= 48 else -1
		match key:
			"name": if plain: return func(e: Entry) -> bool: return value in e.name
			"type": if plain: return func(e: Entry) -> bool: return value in e.type
			"text": if plain: return func(e: Entry) -> bool: return value in e.text
			"mv": if number >= 0: return func(e: Entry) -> bool: return _compare(op, e.value, number)
			"pow": if number >= 0: return func(e: Entry) -> bool: return e.face.has_stats and _compare(op, e.face.power, number)
			"tou": if number >= 0: return func(e: Entry) -> bool: return e.face.has_stats and _compare(op, e.face.toughness, number)
			"rarity":
				var at := DeckCatalog.RARITY.find_custom(func(r: String) -> bool: return r.begins_with(value))
				if value and at >= 0: return func(e: Entry) -> bool: return _compare(op, DeckCatalog.RARITY.find(e.face.rarity), at)
			"set": if plain: return func(e: Entry) -> bool: return e.face.edition.to_lower() == value
			"is": if plain and value in IS: return _is.bind(value)
			"legal": if plain: return func(e: Entry) -> bool: return _catalog.legality(e.id, value) in ["L", "R"]
			"banned": if plain: return func(e: Entry) -> bool: return _catalog.legality(e.id, value) == "B"
			"color", "id": return _colored(key == "id", op, value)
		return Callable()

	func _is(e: Entry, what: String) -> bool:
		match what:
			"land": return e.land
			"basic": return DeckCatalog.is_basic(e.face)
			"spell": return not e.land
			"permanent": return DeckCatalog.PERMANENT.any(func(t: String) -> bool: return t in e.face.types)
			"legendary": return "legendary" in e.type
			"colorless": return e.colors == 0
			"multicolor": return DeckCatalog.count(e.colors) > 1
		return _catalog.unread(e.id)

	## "c:rg" holds both colors, "id:rg" fits into both.
	func _colored(identity: bool, op: String, value: String) -> Callable:
		if value in MULTI: return (func(e: Entry) -> bool: return DeckCatalog.count(e.identity if identity else e.colors) > 1) if op == ":" or op == "=" else Callable()
		var mask: int = NAMED.get(value, 0)
		if value not in NAMED:
			if value == "": return Callable()
			for c in value:
				if c.to_upper() not in DeckCatalog.COLORS: return Callable()
				mask |= DeckCatalog.BIT[c.to_upper()]
		var way := "=" if op == ":" and mask == 0 else "<=" if op == ":" and identity else ">=" if op == ":" else op
		return func(e: Entry) -> bool:
			var own := e.identity if identity else e.colors
			match way:
				"=": return own == mask
				"!=": return own != mask
				"<=": return own & ~mask == 0
				"<": return own & ~mask == 0 and own != mask
				">": return own & mask == mask and own != mask
			return own & mask == mask

# ------------------------------------------------------------------------ decks

static func total(rows: Array) -> int:
	var out := 0
	for row: Dictionary in rows: out += int(row.count)
	return out

## A copy to edit, with one row for each card.
static func copy_deck(deck: Dictionary) -> Dictionary:
	var out := {"main": [], "sideboard": [], "commandZone": (deck.get("commandZone", []) as Array).duplicate()}
	for zone: String in ["main", "sideboard"]:
		var counts := {}
		for row: Dictionary in deck.get(zone, []): counts[row.cardDefId] = counts.get(row.cardDefId, 0) + int(row.count)
		for id: String in counts: out[zone].append({"cardDefId": id, "count": counts[id]})
	return out

## Rows of a pile in groups, each by mana value and then by name: [{ title, value, rows: [{ id, count, entry }] }].
## `by` is "type" or "value". `value` is -1 for lands and unknown cards.
func grouped(rows: Array, by: String) -> Array[Dictionary]:
	var groups := {}
	for row: Dictionary in rows:
		var e := get_entry(row.cardDefId)
		var title := "Other cards"
		var value := -1
		if e and by == "value":
			if e.land and e.face.cost == "": title = "Lands"
			else:
				value = mini(7, e.value)
				title = "%d or more mana" % value if value == 7 else "%d mana" % value
		elif e:
			for pair: Array in GROUPS:
				if pair[0] not in e.face.types: continue
				title = pair[1]
				break
		var group: Dictionary = groups.get_or_add(title, {"title": title, "value": value, "rows": []})
		group.rows.append([e.value if e else 99, e.name if e else String(row.cardDefId), {"id": row.cardDefId, "count": int(row.count), "entry": e}])
	var out: Array[Dictionary] = []
	out.assign(groups.values())
	for g in out:
		g.rows.sort_custom(func(a: Array, b: Array) -> bool: return a[0] < b[0] or (a[0] == b[0] and a[1] < b[1]))
		g.rows = g.rows.map(func(r: Array) -> Dictionary: return r[2])
	var place := func(g: Dictionary) -> int: return SHOWN.find(g.title) if by == "type" else 9 if g.value < 0 else g.value
	out.sort_custom(func(a: Dictionary, b: Dictionary) -> bool: return place.call(a) < place.call(b))
	return out

func stats_of(rows: Array) -> Stats:
	var out := Stats.new()
	var sum := 0
	for row: Dictionary in rows:
		var e := get_entry(row.cardDefId)
		var n := int(row.count)
		if e == null:
			out.others += n
			continue
		for s in symbols(e.face.cost): for c in COLORS: if c in s.split("/"): out.needs[c] += n
		if e.land:
			out.lands += n
			for c in e.face.land_colors: if c != "C": out.makes[c] += n
			continue
		if "CREATURE" in e.face.types:
			out.creatures += n
			out.creatures_at[mini(7, e.value)] += n
		else:
			out.others += n
			out.others_at[mini(7, e.value)] += n
		sum += e.value * n
	out.average = sum / float(maxi(1, out.creatures + out.others))
	return out

## Color to the plainest basic land: one that the deck already has, then one that the format allows.
func basic_lands(deck: Dictionary, format: String) -> Dictionary:
	var used := {}
	for row: Dictionary in deck.main + deck.sideboard: used[row.cardDefId] = true
	var best := {}
	for e in _basics():
		var color := e.face.land_colors[0]
		var rule := legality(e.id, format)
		var rank := [0 if e.id in used else 1, 1 if rule == "B" or rule == "N" else 0, e.type.length(), e.name.length(), e.id]
		if color not in best or rank < best[color][0]: best[color] = [rank, e]
	var out := {}
	for c in COLORS: if c in best: out[c] = best[c][1]
	return out

var _basic: Array[Entry] = []
var _looked := false
func _basics() -> Array[Entry]:
	if not _looked: for id in entries:
		var e := entries[id]
		if e.land and e.face.land_colors.size() == 1 and e.face.land_colors[0] != "C" and is_basic(e.face): _basic.append(e)
	_looked = true
	return _basic

## How many basic lands of each color fill the deck up, shared out by the symbols in the costs.
func suggest_lands(rows: Array, size: int) -> Dictionary:
	var stats := stats_of(rows.filter(func(r: Dictionary) -> bool: return r.cardDefId not in entries or not is_basic(entries[r.cardDefId].face)))
	var spells := stats.creatures + stats.others
	var target := roundi(size * (0.425 if size <= 40 else 0.4 if size <= 60 else 0.37))
	var wanted := maxi(0, mini(target, maxi(size - spells, roundi(size / 3.0))) - stats.lands)
	var out := {"W": 0, "U": 0, "B": 0, "R": 0, "G": 0}
	# A color that other lands already make needs less help.
	var weight := {}
	var sum := 0.0
	for c in COLORS:
		weight[c] = maxf(stats.needs[c] * 0.25, stats.needs[c] - stats.makes[c]) if stats.needs[c] else 0.0
		sum += weight[c]
	if sum <= 0.0: return out
	var left := wanted
	var rest: Array[Array] = []
	for c in COLORS:
		var exact: float = weight[c] * wanted / sum
		out[c] = floori(exact)
		left -= out[c]
		if weight[c] > 0.0: rest.append([-(exact - floorf(exact)), COLORS.find(c), c])
	rest.sort()
	for i in mini(left, rest.size()): out[rest[i][2]] += 1
	return out

## The deck as text that the import, and other programs, can read. `separate` when the command zone holds
## a deck of its own.
func deck_text(name: String, deck: Dictionary, separate: bool) -> String:
	var leaders: Array = deck.get("commandZone", [])
	var main: Array = deck.main.map(func(r: Dictionary) -> Dictionary: return {"cardDefId": r.cardDefId, "count": int(r.count) - (0 if separate else leaders.count(r.cardDefId))}) \
		.filter(func(r: Dictionary) -> bool: return r.count > 0)
	var parts := PackedStringArray()
	if name.strip_edges(): parts.append("Name " + name.strip_edges())
	var crowned := {}
	for id: String in leaders: crowned[id] = crowned.get(id, 0) + 1
	if crowned: parts.append("Commander\n" + "\n".join(crowned.keys().map(func(id: String) -> String: return "%d %s" % [crowned[id], _written(id)])))
	for pair: Array in [["Deck", main], ["Sideboard", deck.sideboard]]:
		var lines := PackedStringArray()
		for g in grouped(pair[1], "type"): for r: Dictionary in g.rows: lines.append("%d %s" % [r.count, _written(r.id)])
		if lines: parts.append(pair[0] + "\n" + "\n".join(lines))
	return "\n\n".join(parts) + "\n"

func _written(id: String) -> String: return entries[id].face.name if id in entries else id

## Colors of a deck in the usual order.
func deck_colors(deck: Dictionary) -> PackedStringArray:
	var mask := 0
	for row: Dictionary in deck.main: if row.cardDefId in entries: mask |= entries[row.cardDefId].colors
	for id: String in deck.get("commandZone", []): if id in entries: mask |= entries[id].colors
	return PackedStringArray(COLORS.filter(func(c: String) -> bool: return mask & BIT[c]))

## The colors that a leader allows, or -1 without one.
func leader_colors(deck: Dictionary) -> int:
	var out := -1
	for id: String in deck.get("commandZone", []): if id in entries: out = maxi(out, 0) | entries[id].identity
	return out

## The card on the front of the deck: the chosen one, a leader, or the rarest and dearest spell.
func cover_of(deck: Dictionary, chosen := "") -> CardFace:
	var leaders: Array = deck.get("commandZone", [])
	if chosen in entries and (chosen in leaders or (deck.main + deck.get("sideboard", [])).any(func(r: Dictionary) -> bool: return r.cardDefId == chosen)): return entries[chosen].face
	for id: String in leaders: if id in entries: return entries[id].face
	var best: Array = []
	for row: Dictionary in deck.main:
		var e := get_entry(row.cardDefId)
		if e == null: continue
		var rank := [1 if e.land else 0, -RARITY.find(e.face.rarity), -e.value, e.name, e.id]
		if best.is_empty() or rank < best: best = rank
	return entries[best[4]].face if best else null

## The usual types, then whatever else this collection holds.
func types() -> Array[String]:
	var own := {}
	for id in entries: if not entries[id].token: for t in entries[id].face.types: own[t] = true
	own.erase("TOKEN")
	var usual: Array[String] = ["CREATURE", "LAND", "ARTIFACT", "ENCHANTMENT", "INSTANT", "SORCERY", "LUMINARY", "PLANESWALKER", "BATTLE"]
	var out: Array[String] = usual.filter(func(t: String) -> bool: return own.erase(t))
	var more: Array = own.keys()
	more.sort()
	out.append_array(more)
	return out
