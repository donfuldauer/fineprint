# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## Nothing hidden reaches the scripts. Listens to every answer of the engine during matches against
## the computer and between two people: a card, an object or a definition may only be named after its
## place was open to the person who looks. What a card really is, is known once it comes into the
## open, or from the turns of the other person.
##   ... -- secrets [turns]

var turns := 12
## Ids that each viewer ("" is nobody) has rightly seen.
var _known := {}
## Id to the answers that named it too early: [number of the answer, viewer].
var _early := {}
## Id to the owner of the card.
var _owner := {}
## Definition to the seats whose decks hold it.
var _holders := {}
var _viewer := ""
var _played := {}
var _answers := 0

func test() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() > 1: turns = int(args[1])
	haste = 10.0
	await open_game()
	await play("one person", [0])
	await play("two people", [0, 1])

func play(what: String, people: Array[int]) -> void:
	for store: Dictionary in [_known, _early, _owner, _holders, _played]: store.clear()
	_answers = 0
	_viewer = ""
	var pack := game.collection.pack
	var decks: Array[int] = [2, 3]
	for i in decks.size():
		for list: String in ["main", "sideboard"]:
			for c: Dictionary in pack.decks_for("core-duel").decks[decks[i]].deck.get(list, []): (_holders.get_or_add(c.cardDefId, []) as Array).append("PLAYER_%d" % (i + 1))
	var host := game.collection.host
	host.replied.connect(_listen)
	await game.start(setup("core-duel", 5, decks, people, "adept"))
	var over := func() -> bool: return flow().state.over or (flow().state.view != null and flow().state.view.turn.turnNumber >= turns / people.size())
	while not over.call():
		if flow().decision: choose()
		elif flow().state.frame.get("mode") == "handoff": game.hud.reveal_requested.emit()
		await wait(0.2)
	host.replied.disconnect(_listen)
	for id: String in _early: check(false, "%s of %s in an answer that %s must not see: %s" % [id, _owner.get(id, "nobody known"), _early[id][0][1], str(_early[id].slice(0, 3))])
	check(_answers > 40 and _known.has("PLAYER_1") and _known.has(""), "%s: %d answers named %d ids to turn %d, all of them known to the viewer" % [what, _answers, _owner.size(), flow().state.view.turn.turnNumber])
	if people.size() > 1: check(_known.PLAYER_2.keys().any(func(id: String) -> bool: return not _known[""].has(id) and not _known.PLAYER_1.has(id)), "and the other person held cards that stayed secret")
	game.leave()
	await wait(1.0)

func choose() -> void:
	var panel := flow().decision
	var halos := panel.halos()
	if panel.kind == "PRIORITY_ACTION" and flow().state.view.stack.is_empty():
		for id: String in table().hand:
			if halos.get(id) != "playable" or id in _played: continue
			_played[id] = true
			if panel.pick(id): return
	if panel.confirm(): return
	for id: String in halos.keys() + table().hand: if panel.pick(id): return

# ------------------------------------------------------------------- listening

func _listen(_id: int, value: Variant, error: String) -> void:
	_answers += 1
	var named := {}
	_names(value, named)
	_names(error, named)
	if value is Dictionary and value.has("view"):
		_viewer = value.view.viewerId if value.view.viewerId else ""
		_look(value.view)
		# REQ-CORE-004. A search shows its library cards to the one who searches, and to nobody else.
		if value.has("revealed"):
			check(value.mode == "human" and value.pending.choiceType in ["SELECT_OBJECTS_FROM_ZONE", "ORDER_CARDS"], "only an open question shows cards")
			for c: Dictionary in value.revealed.values(): _learn(_viewer, c)
		# Choices name objects by their bare number.
		_numbers(value.pending, named)
		_numbers(value.advice, named)
	for id: String in named:
		if _known.get("", {}).has(id) or _known.get(_viewer, {}).has(id): continue
		(_early.get_or_add(id, []) as Array).append([_answers, _viewer])

## What a view shows openly, and what only its viewer may see.
func _look(view: Dictionary) -> void:
	var zones: Dictionary = view.zones
	for zone: String in ["battlefield", "stack", "exile", "command"]: for c: Dictionary in zones[zone]: _learn("", c)
	for list: Array in zones.graveyards.values(): for c: Dictionary in list: _learn("", c)
	for c: Dictionary in zones.hands.get(_viewer, []): _learn(_viewer, c)

func _learn(viewer: String, card: Dictionary) -> void:
	for key: String in ["cardId", "objectId", "cardDefId"]:
		if not card.get(key): continue
		_owner[card[key]] = card.get("ownerId")
		(_known.get_or_add(viewer, {}) as Dictionary)[card[key]] = true

## Every id in a value, however deep.
func _names(value: Variant, into: Dictionary) -> void:
	if value is String or value is StringName:
		var text := String(value)
		if text.begins_with("CARD_") or text.begins_with("OBJ_") or text in _holders: into[text] = true
	elif value is Array: for v: Variant in value: _names(v, into)
	elif value is Dictionary:
		for k: Variant in value:
			_names(k, into)
			_names(value[k], into)

func _numbers(value: Variant, into: Dictionary) -> void:
	if value is int and _owner.has("OBJ_%d" % value): into["OBJ_%d" % value] = true
	elif value is Array: for v: Variant in value: _numbers(v, into)
	elif value is Dictionary: for k: Variant in value: if k not in ["requestId", "amount"]: _numbers(value[k], into)
