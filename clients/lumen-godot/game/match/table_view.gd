# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name TableView
extends RefCounted
## What the current viewer may see of the match, as the engine sent it, with quick access by id.
## Cards and players stay the Dictionaries of the engine.

var data: Dictionary
var players: Array
var turn: Dictionary
var battlefield: Array
## The newest entry comes first.
var stack: Array
var command: Array
var exile: Array
## Player id to list of cards, the top one first.
var graveyards: Dictionary
## Player id to list of cards. Hidden ones have no "objectId".
var hands: Dictionary

var _cards := {}

func _init(view: Dictionary) -> void:
	data = view
	players = view.players
	turn = view.turnInfo
	var zones: Dictionary = view.zones
	battlefield = zones.battlefield
	stack = zones.stack
	command = zones.command
	exile = zones.exile
	graveyards = zones.graveyards
	hands = zones.hands
	index()

## Again after a card was replaced.
func index() -> void:
	_cards.clear()
	for list: Array in hands.values() + graveyards.values() + [exile, command, stack, battlefield]:
		for c: Dictionary in list: if "objectId" in c: _cards[c.objectId] = c

## A visible card by its object id, or {}.
func card(id: String) -> Dictionary: return _cards.get(id, {})
func player(id: String) -> Dictionary:
	for p: Dictionary in players: if p.playerId == id: return p
	return {}
func on_table(id: String) -> bool: return battlefield.any(func(c: Dictionary) -> bool: return c.objectId == id)
func own_hand(seat: String) -> Array: return (hands.get(seat, []) as Array).filter(func(c: Dictionary) -> bool: return "objectId" in c)
func exile_of(seat: String) -> Array: return exile.filter(func(c: Dictionary) -> bool: return c.ownerId == seat)
func command_of(seat: String) -> Array: return command.filter(func(c: Dictionary) -> bool: return c.ownerId == seat)

## Top card of a graveyard, or {}. The engine lists it first.
static func top_of(graveyard: Array) -> Dictionary: return graveyard[0] if graveyard else {}
## The newest of the exiled cards, or {}. The engine lists it last.
static func newest_of(exiled: Array) -> Dictionary: return exiled[-1] if exiled else {}

## The same card keeps this through every zone, unlike its object id.
static func key_of(c: Dictionary) -> String: return c.cardId if c.get("cardId") else c.get("objectId", "")
static func is_type(c: Dictionary, type: String) -> bool: return type in traits(c).get("cardTypes", [])
## Characteristics as they are now, or {} while the card is hidden.
static func traits(c: Dictionary) -> Dictionary: return c.evaluatedCharacteristics if c.get("evaluatedCharacteristics") else {}
static func power(c: Dictionary) -> int: return traits(c).power if traits(c).get("power") != null else 0
static func is_face_down(c: Dictionary) -> bool: return c.has("status") and c.status.get("faceDown") == true
static func is_tapped(c: Dictionary) -> bool: return has_state(c, "tapped")
## tapped, flipped, faceDown or phasedOut.
static func has_state(c: Dictionary, name: String) -> bool: return c.has("status") and c.status.get(name) == true
## What a creature attacks, or "".
static func attacking(c: Dictionary) -> String:
	return c.combatState.attacking if c.get("combatState") and c.combatState.get("attacking") else ""
static func blocking(c: Dictionary) -> Array: return c.combatState.blocking if c.get("combatState") and c.combatState.get("blocking") else []
static func keywords(c: Dictionary) -> PackedStringArray:
	var out := PackedStringArray()
	for a: Dictionary in traits(c).get("abilities", []): if a.get("keyword") is String and a.keyword not in out: out.append(a.keyword)
	return out

## Text of a field that may be missing or null.
static func text(from: Dictionary, field: String) -> String: return str(from[field]) if from.get(field) != null else ""
## Id of what an event is aimed at, or "".
static func target(event: Dictionary) -> String:
	var t: Variant = event.get("target")
	return text(t, "id") if t is Dictionary else t if t is String else ""
