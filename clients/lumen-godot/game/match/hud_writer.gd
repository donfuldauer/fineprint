# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name HudWriter
extends RefCounted
## Writes the state of the match down for the interface.

## The engine's largest number.
const NO_LIMIT := 9223372036854775807
const LETTERS := {"WHITE": "W", "BLUE": "U", "BLACK": "B", "RED": "R", "GREEN": "G", "COLORLESS": "C"}

static func write(state: MatchState, decision: DecisionPanel, auto_pass: bool) -> UiTypes.HudState:
	var out := UiTypes.HudState.new()
	var view := state.view
	var frame := state.frame
	var chooser := TableView.text(frame, "chooser")
	var halos := decision.halos() if decision else {}
	for p: Dictionary in view.players: out.seats.append(_seat(state, p, chooser, halos))
	out.turn = view.turn.turnNumber
	out.mine = state.is_mine(TableView.text(view.turn, "activePlayerId"))
	out.step = step_of(view)
	out.day_night = TableView.text(view.turn, "dayNight").replace("NEITHER", "")
	for i in (frame.stack as Array).size(): out.stack.append(_entry(state, i))
	if chooser and frame.mode == "auto" and not state.seat(chooser).human: out.status = state.name_of(chooser) + " is thinking"
	out.spectating = state.people() == 0 or (state.viewer == "" and frame.mode == "auto")
	out.hands = state.people() > 0
	out.paused = state.paused
	out.can_concede = state.viewer != "" and not state.over
	out.series = state.series != null and state.series.best_of > 1
	out.auto_pass = auto_pass
	out.log = state.log
	return out

static func step_of(view: TableView) -> String:
	var step := TableView.text(view.turn, "step")
	return step if step else TableView.text(view.turn, "phase")

static func _seat(state: MatchState, p: Dictionary, chooser: String, halos: Dictionary) -> UiTypes.SeatState:
	var out := UiTypes.SeatState.new()
	var view := state.view
	var who := state.seat(p.playerId)
	out.id = p.playerId
	out.name = who.name
	out.avatar = who.avatar
	out.mine = state.is_mine(p.playerId)
	out.human = who.human
	out.life = who.life
	out.hand = p.handCount
	out.library = p.libraryCount
	out.graveyard = (view.graveyards.get(p.playerId, []) as Array).size()
	out.exile = view.exile_of(p.playerId).size()
	out.command = view.command_of(p.playerId).size()
	for m: Dictionary in p.manaPool: out.mana.append({"color": m.color if m.color in CardPack.COLORS else LETTERS.get(m.color.to_upper(), "C"), "amount": m.amount, "restricted": not m.get("restrictions", []).is_empty()})
	out.marks = _marks(state, p)
	if p.get("counters"): out.counters = p.counters
	out.active = p.playerId == TableView.text(view.turn, "activePlayerId")
	out.priority = p.playerId == (chooser if chooser else TableView.text(view.turn, "priorityPlayerId"))
	out.lost = not p.inGame
	out.halo = halos.get(p.playerId, "none")
	return out

## Details of a player in short words.
static func _marks(state: MatchState, p: Dictionary) -> PackedStringArray:
	var out := PackedStringArray()
	if p.get("landsPlayedThisTurn") != null and p.get("landPlaysAllowed") != null and p.playerId == TableView.text(state.view.turn, "activePlayerId"):
		out.append("Lands %d/%d" % [p.landsPlayedThisTurn, p.landPlaysAllowed])
	var most: Variant = p.get("maxHandSize")
	if most is int and most != 7: out.append("No hand limit" if most == NO_LIMIT else "Hand limit %d" % most)
	if p.get("leaderDamageTaken") is Dictionary:
		for id: String in p.leaderDamageTaken: if p.leaderDamageTaken[id] > 0: out.append("Leader damage %d from %s" % [p.leaderDamageTaken[id], _leader(state, id)])
	if state.series and state.series.best_of > 1: out.append("Games won %d" % state.series.wins[state.seats.find(state.seat(p.playerId))])
	if TableView.text(state.view.turn, "monarch") == p.playerId: out.append("Monarch")
	if TableView.text(state.view.turn, "initiative") == p.playerId: out.append("Initiative")
	var held: Dictionary = p.designations if p.get("designations") is Dictionary else {}
	if held.get("speed") != null: out.append("Speed %d" % held.speed)
	if held.get("citysBlessing") == true: out.append("City's blessing")
	if held.get("ringTemptCount"): out.append("Ring %d" % held.ringTemptCount)
	var rest := held.duplicate()
	for key: String in ["speed", "citysBlessing", "ringTemptCount", "companion", "companionOptions"]: rest.erase(key)
	out.append_array(MatchState.designations(rest))
	return out

## Name of a leader by the id that the card keeps through every zone.
static func _leader(state: MatchState, card_id: String) -> String:
	var view := state.view
	for list: Array in [view.battlefield, view.command, view.exile, view.stack] + view.graveyards.values() + view.hands.values():
		for c: Dictionary in list: if TableView.key_of(c) == card_id and "objectId" in c: return state.label(c.objectId)
	return CardReading.UNKNOWN

static func _entry(state: MatchState, i: int) -> UiTypes.StackItem:
	var out := UiTypes.StackItem.new()
	var entry: Dictionary = state.frame.stack[i]
	var shown: Dictionary = state.view.stack[i] if i < state.view.stack.size() else {}
	var source := TableView.text(entry, "object")
	if source == "": source = TableView.text(entry, "source")
	if source == "": source = shown.get("objectId", "")
	var card := shown if shown else state.view.card(source)
	out.key = shown.get("objectId", source)
	out.kind = entry.kind
	out.title = state.label(out.key) if card.get("cardDefId") else state.label(source) if entry.kind == "spell" or state.card(source) else "%s %s ability" % ["An" if entry.kind == "activated" else "A", entry.kind]
	out.controller = state.name_of(entry.controller)
	out.mine = state.is_mine(entry.controller)
	out.face = state.pack.face_of(card)
	out.unread = state.unread(card)
	var announced: Dictionary = shown.announcement if shown.get("announcement") is Dictionary else {}
	var id_of_ability := TableView.text(announced, "abilityId")
	if id_of_ability == "": id_of_ability = state.sources.ability(out.key)
	if entry.kind != "spell" and id_of_ability:
		for id: String in [TableView.text(entry, "source"), out.key]: if out.text == "" and id: out.text = state.ability(id, id_of_ability)
	if card.get("cardDefId") and not TableView.is_face_down(card):
		var said := CardReading.chosen_modes(state.pack.description(card.cardDefId), (state.frame.get("modes", {}) as Dictionary).get(out.key, []))
		if said: out.text = "\n".join(PackedStringArray([out.text, "Chosen: " + " / ".join(said)]) if out.text else PackedStringArray(["Chosen: " + " / ".join(said)]))
	for target: Variant in entry.targets:
		if target == null: continue
		var id: String = target
		if id.begins_with("STACK_") and id.trim_prefix("STACK_").to_int() < state.view.stack.size(): id = state.view.stack[id.trim_prefix("STACK_").to_int()].objectId
		out.targets.append(state.label(id))
	return out

static func game_over(state: MatchState, director: Director, problem := "") -> UiTypes.GameOver:
	var out := UiTypes.GameOver.new()
	var end: Dictionary = state.frame.over if state.frame.get("over") else {}
	var winners := PackedStringArray()
	for w: Variant in end.get("winners", []): winners.append("PLAYER_%s" % w)
	if state.viewer and problem == "" and winners: out.result = 1 if state.viewer in winners else -1
	var names := " & ".join(Array(winners).map(state.name_of))
	out.title = problem if problem else "Victory" if out.result > 0 else "Defeat" if out.result < 0 else names + " wins" if names else "Draw"
	var several := state.series != null and state.series.best_of > 1
	if several:
		out.score = state.score()
		out.goes_on = state.series.goes_on()
	out.reason = "This %s cannot go on." % ("game" if several else "match") if problem else CardPack.words(TableView.text(end, "reason"))
	out.turns = state.view.turn.turnNumber
	out.hash = TableView.text(state.view.data, "stateHash")
	out.stats = [["Damage to players", str(director.damage_dealt)], ["Biggest hit", str(director.biggest_hit)],
		["Spells you cast" if state.viewer else "Spells cast", str(director.spells_cast)], ["Creatures fallen", str(director.creatures_fallen)],
		["Decisions", str(state.frame.decisions)]]
	return out
