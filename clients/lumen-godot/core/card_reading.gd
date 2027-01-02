# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardReading
extends RefCounted
## Reads the engine's labels, and finds the printed line of an ability. Needs neither a match nor a card.

## Stands in for a card whose identity this viewer does not have.
const UNKNOWN := "a card you can't see"

static var _label := RegEx.create_from_string("^(?:(object|player) (\\d+)|hidden card) ability (\\S+)(?: with (.+))?$")
static var _about := RegEx.create_from_string("=(player|object) (\\d+)(?=,|$)")
static var _id := RegEx.create_from_string("\\b(OBJ_|object |PLAYER_|player )(\\d+)\\b")
static var _card_option := RegEx.create_from_string("^\\d+\\. (.+) \\[([^\\[\\]\\s]+)\\](?: \\((.+)\\))?$")
static var _brackets := RegEx.create_from_string("\\([^()]*\\)")
static var _reminder := RegEx.create_from_string(" ?\\([^()]*\\)")
static var _intrinsic := RegEx.create_from_string("^intrinsic:(\\w+)$")
static var _made := RegEx.create_from_string("(?i)(?:\\.mana\\.|^token\\d*:)([wubrgc]+)$")
static var _extra := RegEx.create_from_string("(?i)^as an additional cost to cast this spell, (?:you may )?")
static var _either := RegEx.create_from_string("^(.+) \\(otherwise (.+)\\)$")
static var _keyword := RegEx.create_from_string("^[A-Z][A-Z_]+$")
static var _colors := RegEx.create_from_string("^[WUBRGC]+$")
static var _mode_id := RegEx.create_from_string("^\\S*\\.m(\\d+)$")
static var _enters := RegEx.create_from_string("(?i)\\benters?\\b")
static var _when := RegEx.create_from_string("(?i)^(when|whenever)\\b")
const LAND_MANA := {"plains": "W", "island": "U", "swamp": "B", "mountain": "R", "forest": "G"}
const COLOR_NAMES := {"W": "white", "U": "blue", "B": "black", "R": "red", "G": "green", "C": "colorless"}
## How a line begins that holds an ability of this kind.
static var _shapes := {
	"ACTIVATED": RegEx.create_from_string("^[^.\"]*:"),
	# "II, III — " starts the chapters of a story, which trigger too.
	"TRIGGERED": RegEx.create_from_string("(?i)^(?:(?:[^.:—]*— ?)?(?:when|whenever|at)\\b|[IVX]+(?:, [IVX]+)* — )"),
}

static var _bullet := RegEx.create_from_string("^(?:•|\\+ (?:\\{[^{}]+\\})+ —)\\s*")

## Reads "object 5 ability a1 with x=player 2" as { source, ability, about }, or {} when the text is
## something else. The ids are "OBJ_n" and "PLAYER_n", and "" stands for a card that stays hidden.
static func trigger(label: String) -> Dictionary:
	var found := _label.search(label)
	if found == null: return {}
	var about: Array[String] = []
	for part in _about.search_all(found.get_string(4)): about.append(_key(part.get_string(1), part.get_string(2)))
	return {"source": _key(found.get_string(1), found.get_string(2)) if found.get_string(1) else "", "ability": found.get_string(3), "about": about}

static func _key(kind: String, number: String) -> String: return ("PLAYER_" if kind.to_lower().begins_with("player") else "OBJ_") + number

## Ids inside a text of the engine become names. `label` is func(id: String) -> String.
static func named(text: String, label: Callable) -> String:
	var out := ""
	var at := 0
	for found in _id.search_all(text):
		out += text.substr(at, found.get_start() - at) + str(label.call(_key(found.get_string(1), found.get_string(2))))
		at = found.get_end()
	return out + text.substr(at)

## The printed line of an ability, found by its stable id and its place in the text. What another card
## grants is not printed here. Empty when more than one line could be meant.
static func ability_text(text: String, abilities: Array, id: String) -> String:
	var lines: Array[String] = []
	for line in text.split("\n"): if _brackets.sub(line, "", true).strip_edges(): lines.append(line.strip_edges())
	var own := abilities.filter(func(a: Variant) -> bool: return a is Dictionary and not a.get("grantedBy"))
	var at := own.find_custom(func(a: Dictionary) -> bool: return a.get("abilityId") == id)
	if at < 0: return ""
	var wanted: Dictionary = own[at]
	var kind := str(wanted.get("kind")).to_upper()
	var shape: RegEx = _shapes.get(kind)
	if shape:
		var same := own.filter(func(a: Dictionary) -> bool: return str(a.get("kind")).to_upper() == kind)
		var fits := lines.filter(func(line: String) -> bool: return shape.search(line) != null)
		if same.size() == 1 and fits.size() == 1: return fits[0]
		var among := _place(same, wanted)
		if among.x >= 0 and among.y == fits.size(): return fits[among.x]
	var place := _place(own, wanted)
	var line := lines[place.x] if place.x >= 0 and place.y == lines.size() else ""
	return line if line and (shape == null or shape.search(line)) else ""

## Which part of the text an ability stands in, counted from the top, and how many parts there are.
static func _place(list: Array, wanted: Dictionary) -> Vector2i:
	var spans: Array[Vector2i] = []
	for a: Dictionary in list: if _span(a).x >= 0: spans.append(_span(a))
	spans.sort()
	var groups: Array[Vector2i] = []
	for s in spans:
		if groups and (s.x == groups[-1].x or s.x < groups[-1].y): groups[-1] = Vector2i(groups[-1].x, maxi(groups[-1].y, s.y))
		else: groups.append(s)
	var start := _span(wanted).x
	return Vector2i(groups.find_custom(func(g: Vector2i) -> bool: return start == g.x or (start > g.x and start < g.y)) if start >= 0 else -1, groups.size())

static func _span(a: Dictionary) -> Vector2i:
	var s: Variant = a.get("textSpan")
	return Vector2i(int(s[0]), int(s[1])) if s is Array and s.size() == 2 and (s[0] is int or s[0] is float) and (s[1] is int or s[1] is float) else Vector2i(-1, -1)

## The words of the chosen modes of a card. Each is [place in its list, length of the list]. The words
## stand behind bullets, or behind a plus and a price. Without exactly one list of that length only the number is certain.
static func chosen_modes(text: String, places: Array) -> PackedStringArray:
	var lists: Array[PackedStringArray] = []
	var open := false
	for raw in text.split("\n"):
		var line := raw.strip_edges()
		var bullet := _bullet.search(line)
		if bullet and not open: lists.append(PackedStringArray())
		if bullet: lists[-1].append(line.substr(bullet.get_end()))
		open = bullet != null
	var out := PackedStringArray()
	for place: Array in places:
		var at := int(place[0])
		var fits := lists.filter(func(l: PackedStringArray) -> bool: return l.size() == int(place[1]))
		out.append(fits[0][at] if fits.size() == 1 and at < (fits[0] as PackedStringArray).size() else "Option %d" % (at + 1))
	return out

## An option that stands for a card, "2. Name [card.id] (note)", as { name, id, about }. Empty for any
## other text.
static func card_option(text: String) -> Dictionary:
	var m := _card_option.search(text)
	return {} if m == null else {"name": m.get_string(1), "id": m.get_string(2), "about": m.get_string(3).left(1).to_upper() + m.get_string(3).substr(1)}

## Text without its reminders in parentheses.
static func brief(text: String) -> String: return _reminder.sub(text, "", true).strip_edges()
static func _rows(text: String) -> PackedStringArray:
	var out := PackedStringArray()
	for line in text.split("\n"): if brief(line): out.append(brief(line))
	return out
static func upper(text: String) -> String: return text.left(1).to_upper() + text.substr(1)

## Name and text of the side that a card shows now. A card with one side keeps both.
static func shown_side(name: String, text: String, now: String) -> PackedStringArray:
	var names := name.split(" // ")
	var texts := text.split("\n//\n")
	var at := names.find(now)
	if at < 0 or names.size() < 2: return [name, text]
	return [names[at], texts[at].strip_edges() if texts.size() == names.size() else text]

## What an ability for mana makes, from the id that the engine offers it under. Empty for other ids.
static func made_mana(id: String) -> String:
	var land := _intrinsic.search(id)
	if land: return "Add {%s}" % LAND_MANA[land.get_string(1).to_lower()] if land.get_string(1).to_lower() in LAND_MANA else ""
	var made := _made.search(id)
	return "Add {" + "}{".join(made.get_string(1).to_upper().split("")) + "}" if made else ""

## The printed line behind an extra or another cost that the engine names by an ability id or a
## keyword. Two lines when the player pays one cost or the other: first the one that is added.
static func cost_lines(text: String, abilities: Array, label: String) -> PackedStringArray:
	var all := _rows(text)
	var extra := ""
	for line in all: if extra == "" and _extra.search(line): extra = line
	if label.begins_with("ADDITIONAL."):
		var line := brief(ability_text(text, abilities, label.trim_prefix("ADDITIONAL.")))
		line = upper(_extra.sub(line if line else extra, "").trim_suffix("."))
		return [line if line else "Pay the additional cost"]
	var either := _either.search(label)
	if either:
		var parts := _extra.sub(extra, "").trim_suffix(".").split(" or ")
		# Only a line with one "or" tells for certain which half is which.
		return [upper(parts[0]), upper(parts[1])] if parts.size() == 2 else PackedStringArray([upper(either.get_string(1)), upper(either.get_string(2))])
	if _keyword.search(label) == null: return [label]
	var start := RegEx.create_from_string("(?i)^" + label.replace("_", "[ -]") + "\\b")
	for line in all: if start.search(line): return [line]
	return [upper(label.to_lower().replace("_", " "))]

## A mode that stands for mana, such as "W" or "UR".
static func is_colors(label: String) -> bool: return _colors.search(label) != null

## Words of an offered mode: a color for mana, the printed line for an id, and anything else as it is.
## `places` holds [place in its list, length of the list] for each label, or nothing.
static func mode_words(text: String, labels: Array, places: Array, at: int) -> String:
	var label := str(labels[at])
	if _colors.search(label):
		var named := PackedStringArray()
		for c in label.split(""): if COLOR_NAMES[c] not in named: named.append(COLOR_NAMES[c])
		return "{" + "}{".join(label.split("")) + "} " + upper(" and ".join(named))
	var id := _mode_id.search(label)
	# "TAP" and "counters" are words of the engine.
	if id == null: return upper(label.to_lower().replace("_", " ") if label == label.to_upper() else label)
	return chosen_modes(text, places)[at] if places.size() == labels.size() else "Option %d" % (id.get_string(1).to_int() + 1)

## The lines that say how a card enters.
static func enter_lines(text: String) -> String:
	return "\n".join(Array(_rows(text)).filter(func(l: String) -> bool: return _enters.search(l) != null and _when.search(l) == null))
## The only triggered line of a text. Empty when there are several.
static func only_trigger(text: String) -> String:
	var shape: RegEx = _shapes.TRIGGERED
	var fits := Array(_rows(text)).filter(func(l: String) -> bool: return shape.search(l) != null)
	return fits[0] if fits.size() == 1 else ""
