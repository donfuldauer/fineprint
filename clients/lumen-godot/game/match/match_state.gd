# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MatchState
extends RefCounted
## What the presentation knows about the running match: who sits where, the newest frame, the log.
## Only what the current viewer may see gets here (REQ-CORE-004).

const MOST_LINES := 300

class Seat:
	var id := ""
	var name := ""
	var avatar := ""
	var sleeve := "ember"
	var human := false
	## On display. It follows the hits, not the engine.
	var life := 0

var setup: UiTypes.MatchSetup
var pack: CardPack
var loadout: UiTypes.Loadout
var seats: Array[Seat] = []
## Seat whose hand is shown, or "".
var viewer := ""
## The newest frame of the engine, and its view.
var frame := {}
var view: TableView
var paused := false
var over := false
## [{ id, text, tone }]
var log: Array[Dictionary] = []

func seat(id: String) -> Seat:
	for s in seats: if s.id == id: return s
	return null
func name_of(id: String) -> String: return seat(id).name if seat(id) else id
func people() -> int: return seats.reduce(func(n: int, s: Seat) -> int: return n + int(s.human), 0)
func is_mine(id: String) -> bool: return viewer != "" and id == viewer

## `by` is a seat, or "" for the match itself.
func note(text: String, by := "") -> void:
	log.append({"id": log[-1].id + 1 if log else 1, "text": text, "tone": "system" if by == "" else "mine" if by == viewer else "theirs"})
	if log.size() > MOST_LINES: log = log.slice(100)

## Visible name of a player or an object. `also` is an older view to look in.
func label(id: String, also: TableView = null) -> String:
	if seat(id): return seat(id).name
	var c := view.card(id) if view else {}
	if c.is_empty() and also: c = also.card(id)
	# The log outlives a handoff, so it never names what only one person may look at.
	if TableView.is_face_down(c): return "A face-down card"
	if TableView.text(c, "cardDefId") == "": return "A hidden card"
	var face := pack.face_of(c)
	return face.name if face else CardPack.words(c.cardDefId)

## My cosmetics only change my own cards.
func face(c: Dictionary) -> CardFace:
	return pack.face_of(c, loadout if viewer != "" and c.get("ownerId") == viewer else null)
func face_of(id: String) -> CardFace: return face(view.card(id)) if view else null
## Colors of a card, or of the mana of a land.
func colors(c: Dictionary) -> PackedStringArray:
	var f := face(c)
	if f == null: return PackedStringArray()
	return f.colors if f.colors else PackedStringArray([f.land_color]) if f.land_color else PackedStringArray()

## Printed line of an activated ability, matched by order.
func ability(object: String, id: String) -> String:
	var c := view.card(object)
	var lines := Array(pack.description(c.get("cardDefId", "")).split("\n")).filter(func(line: String) -> bool: return ":" in line and not "." in line.get_slice(":", 0))
	var activated: Array = TableView.traits(c).get("abilities", []).filter(func(a: Dictionary) -> bool:
		var kind := TableView.text(a, "kind").to_lower()
		return "activated" in kind or "mana" in kind)
	var at := activated.find_custom(func(a: Dictionary) -> bool: return a.get("abilityId") == id)
	return lines[at] if at >= 0 and at < lines.size() else lines[0] if lines.size() == 1 else ""

## State of a card in words, for the enlarged card.
func notes(id: String) -> PackedStringArray:
	var out := PackedStringArray()
	var c := view.card(id)
	if c.is_empty(): return out
	if c.get("markedDamage"): out.append("%d damage marked" % c.markedDamage)
	for k: String in c.get("counters", {}): if c.counters[k]: out.append("%d × %s counter" % [c.counters[k], CardPack.words(k)])
	if TableView.is_tapped(c): out.append("Tapped")
	if c.get("summoningSick") and TableView.is_type(c, "CREATURE") and view.on_table(id): out.append("Just arrived: cannot attack or tap yet")
	if c.get("controllerId") != c.get("ownerId"): out.append("Owned by " + label(c.ownerId))
	return out
