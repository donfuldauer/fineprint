# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MatchFlow
extends Node
## One running match: asks the engine for the next moment, lets the table play it, and waits for
## people. Freeing this node ends everything that is still open.

## Something that places, companions and music react to.
signal announced(event: StageEvent)
## 0 calm .. 1 climax.
signal tension_changed(value: float)
signal finished(result: int)
signal choice_changed
## A turn begins, or the match ends: one line for a log.
signal reported(line: String)

## How long a moment without and with something to see lasts at least.
@export var quiet_seconds := 0.02
@export var moment_seconds := 0.24
@export var table: Table

var state := MatchState.new()
## The panel of the pending choice, or null.
var decision: DecisionPanel
var auto_pass := true: set = _set_auto_pass

var _host: LumenHost
var _hud: Hud
## What the viewer chose while announcing a spell. It goes to the log when the spell can stay.
var _choices := PackedStringArray()
## The same for the answer that the engine has not accepted yet.
var _said := ""
## A person may act. The next request goes to the engine through `_act`.
var _waiting := false
var _next: LumenReply
signal _requested(request: Callable)
signal _unpaused
## The player answered whether to try again after a failed call.
signal _resolved(again: bool)

## The engine may work this long before the table says so, in seconds.
const PATIENCE := 0.6

func setup(match_state: MatchState, host: LumenHost, hud: Hud, vfx: Vfx, seat_point: Callable) -> void:
	state = match_state
	_host = host
	_hud = hud
	table.setup(state, vfx, seat_point)
	table.director.announced.connect(announced.emit)
	table.director.settled.connect(_show_lives)
	hud.player_pressed.connect(_on_player_pressed)
	hud.zone_pressed.connect(browse)
	hud.stack_hovered.connect(table.glow)
	hud.pause_requested.connect(pause)
	hud.concede_requested.connect(_concede)
	hud.reveal_requested.connect(_act.bind(func() -> int: return _host.reveal()))

## Plays until the match is over. `skip` opens a watched match at that decision.
func play(first: Dictionary, skip := 0) -> void:
	if state.series.best_of > 1: state.note("Game %d, best of %d" % [state.series.game, state.series.best_of])
	var frame := first
	while frame.mode == "auto" and frame.decisions < skip and state.people() == 0:
		var reply := await _ask(_host.next)
		if reply == null: return
		frame = reply.value
		frame.events = []
	while true:
		await _show(frame)
		match frame.mode:
			"over": return finish()
			"handoff":
				_hud.handoff(state.name_of(TableView.text(frame, "chooser")))
				frame = await _wait_for_person()
				if frame.is_empty(): return
				_hud.handoff("")
			"human":
				_pose()
				frame = await _wait_for_person()
				if frame.is_empty(): return
				_settle()
			_:
				if state.paused: await _unpaused
				# The engine works while the moment sinks in.
				var both := table.timeline.together()
				both.add(table.timeline.wait.bind(moment_seconds if frame.events else quiet_seconds))
				both.add(_think)
				await both.done()
				if _next == null: return
				frame = _next.value

func _think() -> void: _next = await _ask(_host.next)

## await. A call that must succeed for the match to go on. After a failure the player tries again or
## leaves the match, and then this is null.
func _ask(request: Callable) -> LumenReply:
	while true:
		var reply := await _patiently(request)
		if reply.ok(): return reply
		push_warning("The rules engine failed: " + reply.error)
		if state.people() == 0:
			_break(reply.error)
			return null
		if not await _retry(reply.error): return null
	return null

## The engine lost the match, so another try cannot help.
static func _is_dead(problem: String) -> bool: return problem.begins_with("The rules engine stopped") or problem.begins_with("The rules engine is not running")

## await. Tells about a failed call. False when the player went back to the menu.
func _retry(problem: String) -> bool:
	var dead := _is_dead(problem)
	_hud.trouble(problem + (" This match can't go on." if dead else ""), func(again: bool) -> void: _resolved.emit(again), not dead)
	var again: bool = await _resolved
	if not again: _hud.leave_requested.emit()
	return again

## await. The same as asking the engine directly, but a long wait shows on the screen.
func _patiently(request: Callable) -> LumenReply:
	var waiting := [true]
	get_tree().create_timer(PATIENCE, true, false, true).timeout.connect(func() -> void:
		if waiting[0] and is_inside_tree(): _hud.thinking(true))
	var reply: LumenReply = await _host.wait(request.call())
	waiting[0] = false
	_hud.thinking(false)
	return reply

## One moment: the log, the interface, and the movement on the table.
func _show(frame: Dictionary) -> void:
	var view := TableView.new(frame.view)
	var viewer := TableView.text(frame.view, "viewerId")
	# The one person at the table keeps their seat while others act.
	if frame.mode != "human" and state.people() == 1: viewer = state.viewer
	if viewer != state.viewer:
		state.viewer = viewer
		# The next person has not seen what this one saw.
		state.sources = CardSources.new()
		table.look()
	var before := state.view
	if before: CardSources.identify(frame.events, before, view, state.frame.stack)
	state.sources.attribute(frame, view, before, state.pack)
	state.frame = frame
	state.view = view
	if not frame.canCancel:
		for line in _choices: state.note(line, viewer)
		_choices.clear()
	if before:
		var results := Narrator.tell(frame.events, state, before, view)
		# Nothing on the table shows these, so the player hears them at once.
		if results: _hud.toast(" ".join(results))
	else: _show_lives(view)
	refresh()
	if (before and before.turn.turnNumber != view.turn.turnNumber) or (before == null and view.turn.activePlayerId): _begin_turn(view)
	if frame.get("notCancelled") == true: _hud.toast("This spell can't be taken back any more. The match goes on from here.")
	await table.director.present(frame, view)
	tension_changed.emit(_tension(view))

func _begin_turn(view: TableView) -> void:
	var active := TableView.text(view.turn, "activePlayerId")
	var mine := state.is_mine(active)
	var title := "Turn %d" % view.turn.turnNumber
	_hud.banner("Your turn" if mine else state.name_of(active) + "’s turn", ("Game %d · " % state.series.game if state.series.best_of > 1 else "") + title, "mine" if mine else "theirs" if state.viewer else "neutral")
	UiKit.sfx("turn.mine" if mine else "turn.theirs")
	state.note("%s: %s" % [title, state.name_of(active)])
	reported.emit("%s: %s, lives %s" % [title, state.name_of(active), _lives(view)])
	announced.emit(StageEvent.make("turn", {"mine": mine, "amount": view.turn.turnNumber}))

func _lives(view: TableView) -> String: return " ".join(view.players.map(func(p: Dictionary) -> String: return str(p.life)))

## Music follows how close the end is and how full the table has become.
func _tension(view: TableView) -> float:
	var low := 20
	for p: Dictionary in view.players: if p.inGame: low = mini(low, p.life)
	return clampf(maxf(0.0, (20 - low) / 20.0) * 0.7 + mini(view.battlefield.size(), 24) / 60.0 + (0.1 if view.stack else 0.0), 0.0, 1.0)

func _show_lives(view: TableView) -> void:
	for p: Dictionary in view.players: state.seat(p.playerId).life = p.life
	refresh()

func refresh() -> void: if state.view: _hud.update_state(HudWriter.write(state, decision, auto_pass))

# ---------------------------------------------------------------------- people

## Hands a request to the engine if it is a person's turn to act.
func _act(request: Callable) -> bool:
	if not _waiting: return false
	_waiting = false
	_requested.emit(request)
	return true

## Waits until somebody acts. A refused answer asks again. Empty when the match can't go on.
func _wait_for_person() -> Dictionary:
	while true:
		_waiting = true
		var request: Callable = await _requested
		var reply := await _patiently(request)
		if reply.ok():
			if _said: _choices.append(_said)
			_said = ""
			return reply.value
		_said = ""
		if _is_dead(reply.error):
			await _retry(reply.error)
			return {}
		UiKit.sfx("ui.error")
		_hud.toast(reply.error, "error")
		if state.frame.mode == "human": _pose()
	return {}

## Opens the panel of the pending choice.
func _pose() -> void:
	_settle()
	var q: Dictionary = state.frame.pending
	var panel := ChoicePanel.create(q, _context(q), state.frame.advice if state.frame.get("advice") else {})
	if panel == null: return _break("This client does not know the choice %s." % q.get("choiceType"))
	decision = panel
	_hud.decision(panel)
	table.decision = panel
	panel.changed.connect(refresh)
	refresh()
	choice_changed.emit()

func _context(q: Dictionary) -> UiTypes.DecisionContext:
	var context := UiTypes.DecisionContext.new()
	context.label = state.label
	context.face = state.face_of
	context.avatar = func(id: String) -> String:
		var who := state.seat(id)
		return who.avatar if who else ""
	context.on_table = state.view.on_table
	context.ability = state.ability
	context.trigger = state.trigger
	context.effect = state.effect
	context.mode = state.mode
	context.about = state.asking(q)
	context.cost = state.cost
	context.side = state.side
	context.beside = state.frame.get("beside", [])
	context.card_names = state.card_names
	context.legal = _verdict
	context.preview = state.frame.get("paymentPreview", {})
	context.can_mulligan = q.choiceType == "MULLIGAN_DECISION"
	if state.frame.get("casting"): context.casting = state.label(state.frame.casting)
	if state.frame.canCancel: context.cancel = take_back
	if state.frame.get("canPassTurn") == true: context.pass_turn = pass_turn
	context.card = func(id: String) -> CardFace: return state.pack.printed(id) if id in state.pack.cards else null
	context.kinds = state.pack.kinds
	context.stack = state.view.stack.size()
	context.step = HudWriter.step_of(state.view)
	context.mine = state.is_mine(TableView.text(state.view.turn, "activePlayerId"))
	context.send = _send
	return context

## What the engine thinks of an answer: { legal, failures, redacted, invalidChoice }.
func _verdict(answer: Variant) -> Dictionary:
	var reply: LumenReply = await _host.wait(_host.legal(answer))
	return reply.value if reply.ok() and reply.value is Dictionary else {"legal": false, "failures": [], "redacted": false, "invalidChoice": false}

func _send(answer: Variant) -> void:
	_act(func() -> int:
		var q: Dictionary = state.frame.pending
		_said = Narrator.decided(q, answer, state)
		var taken: Array = answer.submitObjectSelection.objects if answer is Dictionary and "submitObjectSelection" in answer else []
		var name := state.label("OBJ_%d" % taken[0]) if taken.size() == 1 else ""
		state.picked = "" if name == CardReading.UNKNOWN else name
		if q.choiceType == "PRIORITY_ACTION": state.announce(answer)
		if answer is Dictionary and "activate" in answer: state.sources.start("OBJ_%d" % answer.activate.object, answer.activate.ability_id)
		_settle()
		return _host.answer(answer))

## Closes the panel.
func _settle() -> void:
	if decision == null: return
	decision = null
	table.decision = null
	_hud.decision(null)
	choice_changed.emit()

## Takes back a spell that is being announced. False when there is none.
func take_back() -> bool:
	if decision == null or not state.frame.canCancel: return false
	return _act(func() -> int:
		_choices.clear()
		return _host.cancel())

## Proposes that everyone passes until the turn ends.
func pass_turn() -> void:
	_act(func() -> int:
		_settle()
		return _host.pass_turn())

## Space and Enter.
func confirm() -> void: if decision and not decision.confirm(): UiKit.sfx("ui.error")

func _concede() -> void:
	if state.over: return
	if not _act(func() -> int: return _host.concede()): _hud.toast("Wait for the current action to finish.")

func pause(on: bool) -> void:
	state.paused = on
	if not on: _unpaused.emit()
	refresh()

func _set_auto_pass(on: bool) -> void:
	auto_pass = on
	refresh()

# ------------------------------------------------------------------------- end

## The match leaves the screen, finished or not.
func close() -> void:
	_settle()
	queue_free()

func _break(problem: String) -> void:
	push_warning("The match stopped: " + problem)
	_hud.toast(problem, "error")
	finish("The rules engine stopped")

func finish(problem := "") -> void:
	if state.over: return
	state.over = true
	_settle()
	if state.view == null: return finished.emit(0)
	var winners := PackedInt32Array()
	if problem == "": for w: Variant in state.frame.over.get("winners", []): winners.append(state.seats.find(state.seat("PLAYER_%s" % w)))
	state.series.record(winners)
	refresh()
	var result := HudWriter.game_over(state, table.director, problem)
	reported.emit("Match over after %d turns and %d decisions, lives %s: %s" % [state.view.turn.turnNumber, state.frame.decisions, _lives(state.view), problem if problem else result.title])
	announced.emit(StageEvent.make("gameover", {"result": result.result}))
	finished.emit(result.result)
	_hud.game_over(result)

# --------------------------------------------------------------------- pointer

## A card was chosen by a click or by dropping it on the table.
func choose(id: String) -> void:
	if decision and decision.pick(id): return
	UiKit.sfx("ui.error", {"gain": 0.6})
	if not table.is_in_hand(id): return
	if decision == null: return _hud.toast("Wait for your turn to act.")
	if decision.kind != "PRIORITY_ACTION": return _hud.toast("That card is not part of this choice.")
	_explain(id)

## Tells why a card in the hand cannot be played.
func _explain(id: String) -> void:
	var asked := decision
	var object := id.trim_prefix("OBJ_").to_int()
	var report := await _verdict({"playLand": {"object": object, "face_index": 0}} if TableView.is_type(state.view.card(id), "LAND")
		else {"initiateCast": {"object": object, "face_index": 0, "cast_mode": "NORMAL"}})
	if decision != asked: return
	var why := UiWords.verdict(report)
	_hud.toast(why if why else "That card cannot be played now.")

func click(id: String) -> void:
	var pile := table.pile_of(id)
	# A pile opens even when its top card can be played, so the cards below stay in reach.
	if pile and decision and decision.kind == "PRIORITY_ACTION": browse(pile[0], pile[1])
	elif table.is_in_hand(id) or (decision and decision.halos().get(id, "none") != "none"): choose(id)
	elif pile: browse(pile[0], pile[1])
	elif decision: decision.pick(id)

## Opens the enlarged card.
func detail(id: String) -> void:
	var face := state.face_of(id)
	if face: _hud.detail(face, state.notes(id), state.unread(state.card(id)))

func _on_player_pressed(id: String) -> void: if decision == null or not decision.pick(id): browse(id, "graveyard")

func browse(player: String, zone: String) -> void:
	if state.view == null: return
	if zone == "library": return _browse_library(player)
	var list: Array = state.view.graveyards.get(player, []) if zone == "graveyard" else state.view.exile_of(player) if zone == "exile" else state.view.command_of(player)
	var faces: Array[CardFace] = []
	var unread: Dictionary[CardFace, PackedStringArray] = {}
	var plays: Array[Callable] = []
	for c: Dictionary in list:
		var face := state.pack.face_of(c)
		if face == null: continue
		faces.append(face)
		unread[face] = state.unread(c)
		plays.append(_play_from(c.objectId))
	_hud.zone("%s: %s" % [state.name_of(player), zone], faces, func(face: CardFace) -> PackedStringArray: return unread[face], plays)

## Plays a card of an open pile. Not valid when it can't be played now.
func _play_from(id: String) -> Callable:
	var asked := decision
	if asked == null or asked.kind != "PRIORITY_ACTION" or id not in asked.halos(): return Callable()
	return func() -> void:
		# The moment may have passed while the pile was open.
		if decision == null or decision != asked: _hud.toast("That card cannot be played now.")
		# Its ways to be played are on the panel already.
		elif decision.halos().get(id) != "selected": choose(id)

## Shows the cards of a library that this viewer knows: those with a known place from the top, then the rest.
func _browse_library(player: String) -> void:
	var pile: Dictionary = (state.view.data.zones.get("libraries", {}) as Dictionary).get(player, {})
	var rest: Array = (pile.get("knownContents") if pile.get("knownContents") is Array else []).duplicate()
	var places: Dictionary = pile.get("knownPositions") if pile.get("knownPositions") is Dictionary else {}
	var faces: Array[CardFace] = []
	var order := places.keys()
	order.sort_custom(func(a: String, b: String) -> bool: return a.to_int() < b.to_int())
	for at: String in order:
		faces.append(state.pack.printed(places[at]))
		rest.erase(places[at])
	var placed := faces.size()
	rest.sort()
	for id: String in rest: faces.append(state.pack.printed(id))
	if faces.is_empty(): return _hud.toast("Nothing is known of this library.")
	_hud.zone("%s: library, %d of %d known%s" % [state.name_of(player), faces.size(), pile.get("count", faces.size()), ", the first %d with their place" % placed if placed else ""], faces, func(face: CardFace) -> PackedStringArray: return state.unread({"cardDefId": face.id}))
