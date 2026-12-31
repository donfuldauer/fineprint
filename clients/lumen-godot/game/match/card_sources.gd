# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardSources
extends RefCounted
## Remembers every card the viewer has seen face up in a public zone. The engine gives an ability on
## the stack an object of its own that names no card, and its source may have left since, so this
## tells which card an ability belongs to. It only ever uses what the viewer has seen.

var _seen := {}
## Object id of an ability on the stack to the stable id of the ability.
var _abilities := {}
## The last ability this viewer started, until it is on the stack: its source and its id.
var _started := PackedStringArray()
static var _trigger := RegEx.create_from_string("(?i)\\b(when|whenever|at)\\b")

## A card that was seen face up, also after it left, or {}.
func card(id: String) -> Dictionary: return _seen.get(id, {})
## Stable id of the ability behind an entry of the stack, or "" when the viewer was not told.
func ability(entry: String) -> String: return _abilities.get(entry, "")
func start(source: String, id: String) -> void: _started = [source, id]

## Damage to a permanent that died arrives without an id, because the permanent has none any more.
## The last public view tells which one it was.
static func identify(events: Array, before: TableView, after: TableView, stack: Array) -> void:
	var gone := before.battlefield.filter(func(c: Dictionary) -> bool: return not after.on_table(c.objectId))
	var aimed: Array = stack[0].targets if stack else []
	for e: Dictionary in events:
		if e.type != "DamageDealtEvent" or not e.get("target") is Dictionary or e.target.get("id") or e.target.get("kind") != "OBJECT": continue
		var at := -1
		if e.get("combat"):
			at = gone.find_custom(func(c: Dictionary) -> bool: return _foes(c, before).reduce(func(n: int, f: Dictionary) -> int: return n + TableView.power(f), 0) == e.amount)
			if at < 0: at = gone.find_custom(func(c: Dictionary) -> bool: return not _foes(c, before).is_empty())
		else:
			at = gone.find_custom(func(c: Dictionary) -> bool: return c.objectId in aimed)
			if at < 0 and gone: at = 0
		if at >= 0: e.target.id = gone.pop_at(at).objectId

static func _foes(c: Dictionary, view: TableView) -> Array:
	return view.battlefield.filter(func(b: Dictionary) -> bool: return c.objectId in TableView.blocking(b) or b.objectId in TableView.blocking(c))

## Shows abilities on the stack as the card they come from. Never guesses between two cards.
func attribute(frame: Dictionary, view: TableView, before: TableView, pack: CardPack) -> void:
	for list: Array in [view.battlefield, view.command, view.exile, view.stack] + view.graveyards.values():
		for c: Dictionary in list: if c.get("cardDefId") and not TableView.is_face_down(c): _seen[c.objectId] = c
	for e: Dictionary in frame.events:
		if e.type == "TriggerPutOnStackEvent" and e.get("stackObjectId") and e.get("abilityId"): _abilities[e.stackObjectId] = str(e.abilityId)
	if _started and frame.stack and view.stack and frame.stack[0].kind == "activated":
		var top: Dictionary = view.stack[0]
		var source: Variant = frame.stack[0].get("source")
		# A source that was sacrificed or discarded for the cost has no id any more, or a new one.
		var mine: bool = top.get("controllerId") == frame.view.get("viewerId") and top.objectId not in _abilities and source not in _seen
		if source != _started[0] and not mine:
			_show(frame, view, before, pack)
			return
		_abilities[top.objectId] = _started[1]
		if mine and _started[0] in _seen and not top.get("cardDefId"): _seen[top.objectId] = _seen[_started[0]]
		_started.clear()
	_show(frame, view, before, pack)

func _show(frame: Dictionary, view: TableView, before: TableView, pack: CardPack) -> void:
	for i in mini(frame.stack.size(), view.stack.size()):
		var entry: Dictionary = frame.stack[i]
		var own: Dictionary = view.stack[i]
		if entry.kind == "spell" or own.get("cardDefId"): continue
		var card: Dictionary = _seen.get(own.objectId, _seen.get(entry.get("source"), {}))
		if card.is_empty() and not entry.get("source") and before: card = _departed(frame.events, view, before, pack)
		if card.is_empty(): continue
		view.stack[i] = own.merged({"cardDefId": card.cardDefId, "evaluatedCharacteristics": card.get("evaluatedCharacteristics")}, true)
		_seen[own.objectId] = view.stack[i]
	view.index()

## The only card that left during this frame and could have triggered, or {}.
func _departed(events: Array, view: TableView, before: TableView, pack: CardPack) -> Dictionary:
	var candidates := before.battlefield.duplicate()
	if before.stack and events.any(func(e: Dictionary) -> bool: return e.type == "StackResolvedEvent"): candidates.append(before.stack[0])
	var fits := candidates.filter(func(c: Dictionary) -> bool:
		return c.get("cardDefId") and not TableView.is_face_down(c) and not view.on_table(c.objectId) and view.stack.all(func(s: Dictionary) -> bool: return s.objectId != c.objectId) \
			and _trigger.search(pack.description(c.cardDefId)) != null)
	return fits[0] if fits.size() == 1 else {}
