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
var _sources := CardSources.new()
## A person may act. The next request goes to the engine through `_act`.
var _waiting := false
var _next: LumenReply
signal _requested(request: Callable)
signal _unpaused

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
	var frame := first
	while frame.mode == "auto" and frame.decisions < skip and state.people() == 0:
		var reply: LumenReply = await _host.wait(_host.next())
		if not reply.ok(): return _break(reply.error)
		frame = reply.value
		frame.events = []
	while true:
		await _show(frame)
		match frame.mode:
			"over": return finish()
			"handoff":
				_hud.handoff(state.name_of(TableView.text(frame, "chooser")))
				frame = await _wait_for_person()
				_hud.handoff("")
			"human":
				_pose()
				frame = await _wait_for_person()
				_settle()
			_:
				if state.paused: await _unpaused
				# The engine works while the moment sinks in.
				var both := table.timeline.together()
				both.add(table.timeline.wait.bind(moment_seconds if frame.events else quiet_seconds))
				both.add(_think)
				await both.done()
				if not _next.ok(): return _break(_next.error)
				frame = _next.value

func _think() -> void: _next = await _host.wait(_host.next())

## One moment: the log, the interface, and the movement on the table.
func _show(frame: Dictionary) -> void:
	var view := TableView.new(frame.view)
	var viewer := TableView.text(frame.view, "viewerId")
	# The one person at the table keeps their seat while others act.
	if frame.mode != "human" and state.people() == 1: viewer = state.viewer
	if viewer != state.viewer:
		state.viewer = viewer
		# The next person has not seen what this one saw.
		_sources = CardSources.new()
		table.look()
	var before := state.view
	if before: CardSources.identify(frame.events, before, view, state.frame.stack)
	_sources.attribute(frame, view, before, state.pack)
	state.frame = frame
	state.view = view
	if before: Narrator.tell(frame.events, state, before, view)
	else: _show_lives(view)
	refresh()
	if (before and before.turn.turnNumber != view.turn.turnNumber) or (before == null and view.turn.activePlayerId): _begin_turn(view)
	await table.director.present(frame, view)
	tension_changed.emit(_tension(view))

func _begin_turn(view: TableView) -> void:
	var active := TableView.text(view.turn, "activePlayerId")
	var mine := state.is_mine(active)
	var title := "Turn %d" % view.turn.turnNumber
	_hud.banner("Your turn" if mine else state.name_of(active) + "’s turn", title, "mine" if mine else "theirs" if state.viewer else "neutral")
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

## Waits until somebody acts. A refused answer asks again.
func _wait_for_person() -> Dictionary:
	while true:
		_waiting = true
		var request: Callable = await _requested
		var reply: LumenReply = await _host.wait(request.call())
		if reply.ok(): return reply.value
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
	context.on_table = state.view.on_table
	context.ability = state.ability
	context.legal = _is_legal
	context.can_mulligan = q.choiceType == "MULLIGAN_DECISION"
	if state.frame.get("casting"): context.casting = state.label(state.frame.casting)
	if state.frame.canCancel: context.cancel = take_back
	context.stack = state.view.stack.size()
	context.step = HudWriter.step_of(state.view)
	context.mine = state.is_mine(TableView.text(state.view.turn, "activePlayerId"))
	context.send = _send
	return context

func _is_legal(answer: Variant) -> bool:
	var reply: LumenReply = await _host.wait(_host.legal(answer))
	return reply.ok() and reply.value == true

func _send(answer: Variant) -> void:
	_act(func() -> int:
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
	return _act(func() -> int: return _host.cancel())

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
	state.over = true
	_settle()
	if state.view == null: return finished.emit(0)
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
	if table.is_in_hand(id): _hud.toast("That card cannot be played now." if decision else "Wait for your turn to act.")

func click(id: String) -> void:
	var pile := table.pile_of(id)
	if table.is_in_hand(id) or (decision and decision.halos().get(id, "none") != "none"): choose(id)
	elif pile: browse(pile[0], pile[1])
	elif decision: decision.pick(id)

## Opens the enlarged card.
func detail(id: String) -> void:
	var face := state.face_of(id)
	if face: _hud.detail(face, state.notes(id))

func _on_player_pressed(id: String) -> void: if decision == null or not decision.pick(id): browse(id, "graveyard")

func browse(player: String, zone: String) -> void:
	if state.view == null: return
	if zone == "library": return _hud.toast("Libraries stay secret.")
	var list: Array = state.view.graveyards.get(player, []) if zone == "graveyard" else state.view.exile_of(player) if zone == "exile" else state.view.command_of(player)
	var faces: Array[CardFace] = []
	for c: Dictionary in list: if state.pack.face_of(c): faces.append(state.pack.face_of(c))
	_hud.zone("%s: %s" % [state.name_of(player), zone], faces)
