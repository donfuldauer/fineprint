# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MatchState
extends RefCounted
## What the presentation knows about the running match: who sits where, the newest frame, the log.
## Only what the current viewer may see gets here (REQ-CORE-004).

const MOST_LINES := 300
## Bookkeeping of the engine that tells a player nothing.
const SILENT: PackedStringArray = ["skipUntap", "indirectPhasing"]

class Seat:
	var id := ""
	var name := ""
	var avatar := ""
	var sleeve := "ember"
	var human := false
	## On display. It follows the hits, not the engine.
	var life := 0

var setup: UiTypes.MatchSetup
var series: MatchSeries
var pack: CardPack
var loadout: UiTypes.Loadout
var seats: Array[Seat] = []
## Seat whose hand is shown, or "".
var viewer := ""
## The newest frame of the engine, and its view.
var frame := {}
var view: TableView
## What this viewer has seen in public before.
var sources := CardSources.new()
## What the engine can't do yet for cards of the decks, by card id. Only `unread` may tell of it.
var gaps := {}
var paused := false
var over := false
## [{ id, text, tone }]
var log: Array[Dictionary] = []
static var _numbered := RegEx.create_from_string("effect \\d+$")

func seat(id: String) -> Seat:
	for s in seats: if s.id == id: return s
	return null
func name_of(id: String) -> String: return seat(id).name if seat(id) else id
func people() -> int: return seats.reduce(func(n: int, s: Seat) -> int: return n + int(s.human), 0)
## The score of a match of several games in words.
func score() -> String:
	var names := PackedStringArray(seats.map(func(s: Seat) -> String: return s.name))
	return series.score(names, seats.find_custom(func(s: Seat) -> bool: return s.human) if people() == 1 else -1)
func is_mine(id: String) -> bool: return viewer != "" and id == viewer

## `by` is a seat, or "" for the match itself.
func note(text: String, by := "") -> void:
	if text.begins_with(CardReading.UNKNOWN): text = text.left(1).to_upper() + text.substr(1)
	log.append({"id": log[-1].id + 1 if log else 1, "text": text, "tone": "system" if by == "" else "mine" if by == viewer else "theirs"})
	if log.size() > MOST_LINES: log = log.slice(100)

## Visible name of a player or an object, also of a card that the pending choice shows to this viewer.
func label(id: String) -> String:
	if seat(id): return seat(id).name
	return _title(card(id))

## The same for the log. It outlives a handoff, so it never names what only one person may look at.
## `also` is an older view to look in.
func spoken(id: String, also: TableView = null) -> String:
	if seat(id): return seat(id).name
	var c := view.card(id) if view else {}
	if c.is_empty() and also: c = also.card(id)
	return _title(c if c else sources.card(id))

func _title(c: Dictionary) -> String:
	if TableView.is_face_down(c): return "A face-down card"
	if TableView.text(c, "cardDefId") == "": return CardReading.UNKNOWN
	var shown := pack.face_of(c)
	return shown.name if shown else CardPack.words(c.cardDefId)

## Everything this viewer knows of an object, or {}: on the table, shown by the pending choice, or seen
## before it left.
func card(id: String) -> Dictionary:
	var c := view.card(id) if view else {}
	if c.is_empty(): c = (frame.get("revealed", {}) as Dictionary).get(id, {})
	return c if c else sources.card(id)

## My cosmetics only change my own cards.
func face(c: Dictionary) -> CardFace:
	return pack.face_of(c, loadout if viewer != "" and c.get("ownerId") == viewer else null)
func face_of(id: String) -> CardFace: return face(card(id))
## Colors of a card, or of the mana of a land.
func colors(c: Dictionary) -> PackedStringArray:
	var f := face(c)
	if f == null: return PackedStringArray()
	return f.colors if f.colors else PackedStringArray(Array(f.land_colors).filter(func(m: String) -> bool: return m != "C"))

## Printed words of an ability, or "" when they are not known for sure.
func ability(object: String, id: String) -> String:
	var c := card(object)
	if TableView.is_face_down(c) or TableView.text(c, "cardDefId") == "": return ""
	return CardReading.ability_text(pack.description(c.cardDefId), TableView.traits(c).get("abilities", []), id)

## Puts the engine's label of a trigger into words. Null when the text is something else.
func trigger(text: String) -> UiTypes.TriggerInfo:
	var read := CardReading.trigger(text)
	if read.is_empty(): return null
	var out := UiTypes.TriggerInfo.new()
	out.name = label(read.source) if read.source else CardReading.UNKNOWN
	if read.source.begins_with("OBJ_"):
		out.text = ability(read.source, read.ability)
		out.face = face_of(read.source)
	for id: String in read.about: out.about.append(label(id))
	return out

## Words of a mode. The engine names modes by id, so the marked lines of the card tell what they do.
func mode(object: String, labels: Array, at: int) -> String:
	var text := str(labels[at])
	if " " in text: return CardReading.named(text, label)
	var c := card(object)
	var marked := PackedStringArray()
	if not TableView.is_face_down(c): for line in pack.description(c.get("cardDefId")).split("\n"):
		if line.strip_edges().begins_with("•"): marked.append(line.strip_edges().trim_prefix("•").strip_edges())
	return marked[at] if marked.size() == labels.size() else "Option %d" % (at + 1)

## Name and words of a replacement effect. Its label is the id of an ability, so the only card on view
## that has such an ability is its source. Two that fit are not told apart.
func effect(text: String) -> PackedStringArray:
	var info := trigger(text)
	if info: return [info.name, info.text]
	var fits := {}
	for c: Dictionary in view.battlefield + view.command + view.stack + frame.get("revealed", {}).values() if view else []:
		if TableView.is_face_down(c): continue
		for a: Variant in TableView.traits(c).get("abilities", []):
			if a is Dictionary and a.get("abilityId") == text: fits[_title(c)] = ability(c.objectId, text)
	if fits.size() == 1: return [fits.keys()[0], fits.values()[0]]
	return [text if " " in text and not _numbered.search(text) else "An effect", ""]

## Names of the loaded cards.
func card_names() -> PackedStringArray:
	var out := {}
	for id: String in pack.cards: if not pack.is_token(id): out[pack.printed(id).name] = true
	var names := PackedStringArray(out.keys())
	names.sort()
	return names

## State of a card in words, for the enlarged card.
func notes(id: String) -> PackedStringArray:
	var out := PackedStringArray()
	var c := view.card(id)
	if c.is_empty(): return out
	if TableView.has_state(c, "flipped"): out.append("Flipped")
	if TableView.has_state(c, "phasedOut"): out.append("Phased out")
	if c.get("designations") is Dictionary: out.append_array(designations(c.designations))
	if c.get("markedDamage"): out.append("%d damage marked" % c.markedDamage)
	for k: String in c.get("counters", {}): if c.counters[k]: out.append("%d × %s counter" % [c.counters[k], CardPack.words(k)])
	if TableView.is_tapped(c): out.append("Tapped")
	if c.get("summoningSick") and TableView.is_type(c, "CREATURE") and view.on_table(id): out.append("Just arrived: cannot attack or tap yet")
	if c.get("controllerId") != c.get("ownerId"): out.append("Owned by " + label(c.ownerId))
	return out

## What the engine did not read of a card, for the enlarged card. Nothing for a hidden or face-down
## one, even to those who may look at it (REQ-CORE-004).
func unread(c: Dictionary) -> PackedStringArray:
	var id := TableView.text(c, "cardDefId")
	return UiWords.gap_lines(gaps[id]) if id in gaps and not TableView.is_face_down(c) else PackedStringArray()

## Special states of a card or a player that are on, in words.
static func designations(from: Dictionary) -> PackedStringArray:
	var out := PackedStringArray()
	for key: String in from:
		var value: Variant = from[key]
		if key in SILENT or value == null or (value is bool and not value) or value is Array or value is Dictionary: continue
		out.append(UiKit.words(key) + (" %d" % value if value is int or value is float else ": " + CardPack.words(value) if value is String else ""))
	return out
