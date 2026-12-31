# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Narrator
extends RefCounted
## Turns the visible events of one frame into lines of the log. Hidden cards stay unnamed.

const ZONES := {"GRAVEYARD": "graveyard", "EXILE": "exile", "HAND": "hand", "LIBRARY": "library", "BATTLEFIELD": "battlefield", "COMMAND": "command zone"}
const HONORS := {"monarch": "the crown of the monarch", "initiative": "the initiative", "citysBlessing": "the city's blessing"}
## A cost that is only mana or a tap.
static var _small_cost := RegEx.create_from_string("MANA|^TAP")

## Returns the lines on chance and votes, which the table itself does not show.
static func tell(events: Array, state: MatchState, before: TableView, after: TableView) -> PackedStringArray:
	var loud := PackedStringArray()
	var name := func(id: String) -> String: return state.spoken(id, before)
	var owner := func(id: String) -> String:
		return TableView.text(before.card(id) if before.card(id) else after.card(id), "controllerId")
	# Nothing is told of an event whose card this viewer cannot name.
	var known := func(id: Variant) -> bool: return id is String and id != "" and name.call(id) != CardReading.UNKNOWN
	# Damage already says how much life went.
	var hurt := {}
	var looked := {}
	for e: Dictionary in events: if e.type == "DamageDealtEvent": hurt["%s %d" % [TableView.target(e), e.amount]] = true
	for e: Dictionary in events:
		var id := TableView.text(e, "objectId")
		var player := TableView.text(e, "playerId")
		match e.type:
			"SpellCastEvent": state.note("%s casts %s." % [name.call(player), name.call(id)], player)
			"ZoneChangedEvent":
				var c := after.card(id)
				if e.get("to") == "BATTLEFIELD" and e.get("from") != "STACK" and after.on_table(id) and TableView.is_type(c, "LAND"): state.note("%s plays %s." % [name.call(c.controllerId), name.call(id)], c.controllerId)
				elif known.call(id) and ((e.get("from") != "STACK" and e.get("to") in ["GRAVEYARD", "EXILE"]) or (e.get("from") == "BATTLEFIELD" and e.get("to") == "HAND")):
					state.note("%s goes from the %s to %s." % [name.call(id), ZONES.get(e.get("from"), "table"), "exile" if e.to == "EXILE" else "the " + ZONES[e.to]])
			"AttackDeclaredEvent": state.note("%s attacks %s." % [name.call(e.attackerId), name.call(TableView.target(e))], owner.call(e.attackerId))
			"BlockDeclaredEvent": state.note("%s blocks %s." % [name.call(e.blockerId), name.call(e.attackerId)], owner.call(e.blockerId))
			"DamageDealtEvent": if TableView.target(e): state.note("%s takes %d damage." % [name.call(TableView.target(e)), e.amount])
			"TriggerPutOnStackEvent": if e.get("sourceId"): state.note("%s triggers." % name.call(e.sourceId), owner.call(e.sourceId))
			"TriggerRemovedEvent": if known.call(e.get("sourceId")):
				state.note("The ability of %s does nothing: %s." % [name.call(e.sourceId), "it has no legal target" if e.get("reason") == "NO_LEGAL_TARGETS" else "its condition is no longer met"], owner.call(e.sourceId))
			"AbilityActivatedEvent":
				# Tapping for mana is not worth a line.
				# Such an ability never uses the stack.
				if "stackObjectId" in e and e.stackObjectId == null: continue
				if known.call(e.get("sourceId")) and (after.stack.size() > before.stack.size() or events.any(func(x: Dictionary) -> bool: return x.type == "StackResolvedEvent")):
					state.note("%s uses %s." % [name.call(player), name.call(e.sourceId)], player)
			"StackResolvedEvent": if known.call(id): state.note("%s resolves." % name.call(id), TableView.text(e, "controllerId"))
			"CostPaidEvent":
				var paid := PackedStringArray()
				for x: String in e.get("objectIds", []): if known.call(x) and x != e.get("sourceId"): paid.append(name.call(x))
				var hidden: int = e.get("withheldObjectCount", 0)
				if hidden: paid.append(CardReading.UNKNOWN if hidden == 1 else "%d cards you can't see" % hidden)
				if paid and (e.get("costKinds", []) as Array).any(func(k: String) -> bool: return _small_cost.search(k) == null): state.note("%s pays with %s." % [name.call(player), ", ".join(paid)], player)
			"CountersChangedEvent":
				var to := TableView.target(e)
				if e.get("delta", 0) and known.call(to): state.note("%s %s %s." % [name.call(to), "gets" if e.delta > 0 else "loses", UiKit.plural(absi(e.delta), "counter")])
			"LifeChangedEvent":
				if e.get("delta", 0) and "%s %d" % [player, -e.delta] not in hurt: state.note("%s %s %d life." % [name.call(player), "gains" if e.delta > 0 else "loses", absi(e.delta)], player)
			"FaceDownRevealedEvent", "CardRevealedEvent": if known.call(id): state.note("%s is revealed." % name.call(id))
			"TransformEvent": if known.call(id): state.note("%s transforms." % name.call(id), owner.call(id))
			"MergeEvent", "MeldEvent": if known.call(e.get("resultId")): state.note("Cards join into %s." % name.call(e.resultId), owner.call(e.resultId))
			"ControlChangedEvent": if known.call(id): state.note("%s takes control of %s." % [name.call(e.toPlayerId), name.call(id)], e.toPlayerId)
			"AttachmentChangedEvent":
				var what := TableView.text(e, "attachmentId")
				var host := _holder(e.get("to"))
				if known.call(what): state.note("%s is attached to %s." % [name.call(what), name.call(host)] if host else "%s is no longer attached." % name.call(what), owner.call(what))
			"DesignationChangedEvent":
				var who := _holder(e.get("holder"))
				var key := TableView.text(e, "designation")
				if key and key not in MatchState.SILENT and known.call(who):
					var value: Variant = e.get("value")
					var honor: String = HONORS.get(key, UiKit.words(key).to_lower())
					if value == null or (value is bool and not value): state.note("%s no longer has %s." % [name.call(who), honor])
					else: state.note("%s now has %s%s." % [name.call(who), honor, " (%s)" % value if value is int or value is float or value is String else ""])
			"ShortcutAppliedEvent": state.note("The sequence that %s proposed is played for %s." % [name.call(player), UiKit.plural(e.get("iterations", 1), "step")], player)
			"DieRolledEvent", "CoinFlippedEvent", "VoteCastEvent":
				var line := _result(e, name)
				if line:
					state.note(line, player)
					loud.append(line)
			"LookedAtCardsEvent":
				var zone: String = ZONES.get(e.get("zone"), "")
				var where := "" if zone == "" else " in exile" if zone == "exile" else " in a " + zone
				var count: int = e.get("count", 1)
				# Cards that are looked at one by one make one line.
				if looked and looked.line == state.log[-1].id and looked.who == player and looked.where == where:
					count += looked.count
					state.log.pop_back()
				state.note("%s looks at %s%s." % [name.call(player), UiKit.plural(count, "card"), where], player)
				looked = {"line": state.log[-1].id, "who": player, "where": where, "count": count}
			# The viewer's event holds the kind only.
			"EngineFaultEvent": state.note("The rules engine could not carry something out and went on (%s)." % UiKit.words(TableView.text(e, "kind")).to_lower())
			"TokenCreatedEvent": state.note("%s appears." % name.call(id), owner.call(id))
			"CardsDrawnEvent": state.note("%s draws %s." % [name.call(player), UiKit.plural(e.get("count", 1), "card")], player)
			"PlayerLeftGameEvent": state.note("%s %s the game." % [name.call(player), {"CONCEDED": "concedes and leaves", "TIMED_OUT": "ran out of time and leaves"}.get(e.get("reason"), "leaves")])

	return loud

## The result of a die, a coin or a vote in words, or "".
static func _result(e: Dictionary, name: Callable) -> String:
	var who: String = name.call(TableView.text(e, "playerId"))
	match e.type:
		"DieRolledEvent":
			var result: int = e.get("result", e.get("natural", 0))
			var natural: int = e.get("natural", result)
			var die := " on a %d-sided die" % e.sides if e.get("sides") else ""
			return "%s rolls %d%s%s." % [who, natural, die, "" if result == natural else ", which counts as %d" % result]
		"CoinFlippedEvent":
			var won: Variant = e.get("won")
			return "%s flips a coin: %s%s." % [who, "heads" if e.get("heads") == true else "tails", "" if not won is bool else ", and wins the flip" if won else ", and loses the flip"]
		"VoteCastEvent":
			var target := TableView.text(e, "targetId")
			var what: String = name.call(target) if target else UiKit.words(TableView.text(e, "label")).to_lower()
			return "%s votes for %s." % [who, what] if what else ""
	return ""

## What this viewer decided, where no event says it, or "".
static func decided(q: Dictionary, answer: Variant, state: MatchState) -> String:
	if not answer is Dictionary or not q.get("payload") is Dictionary: return ""
	var who := state.name_of(TableView.text(state.frame, "chooser"))
	if "selectModes" in answer:
		var labels: Array = q.payload.get("labels", [])
		var source: Variant = q.reason.get("source") if q.get("reason") is Dictionary else null
		var chosen := PackedStringArray()
		for i: int in answer.selectModes.modes: if i >= 0 and i < labels.size(): 
			var words := state.mode("OBJ_%d" % source if source != null else "", labels, i)
			# The log has no pictures of mana, so a color is only named.
			chosen.append(words.get_slice("} ", 1) if CardReading.is_colors(str(labels[i])) else words)
		if chosen: return "%s chooses: %s" % [who, "; ".join(chosen)]
	elif "selectReplacement" in answer:
		var effects: Array = q.payload.get("effects", [])
		var at: int = answer.selectReplacement.index
		if at >= 0 and at < effects.size(): return "%s applies this first: %s" % [who, state.effect(effects[at])[0]]
	return ""

static func _holder(h: Variant) -> String: return TableView.text(h, "id") if h is Dictionary else ""
