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
## How a line begins that holds an ability of this kind.
static var _shapes := {
	"ACTIVATED": RegEx.create_from_string("^[^.\"]*:"),
	"TRIGGERED": RegEx.create_from_string("(?i)^(?:[^.:—]*— ?)?(?:when|whenever|at)\\b"),
}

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
## stand behind bullets. Without exactly one list of that length only the number is certain.
static func chosen_modes(text: String, places: Array) -> PackedStringArray:
	var lists: Array[PackedStringArray] = []
	var open := false
	for raw in text.split("\n"):
		var line := raw.strip_edges()
		var bullet := line.begins_with("•")
		if bullet and not open: lists.append(PackedStringArray())
		if bullet: lists[-1].append(line.trim_prefix("•").strip_edges())
		open = bullet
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
