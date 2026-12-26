# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Narrator
extends RefCounted
## Turns the visible events of one frame into lines of the log. Hidden cards stay unnamed.

static func tell(events: Array, state: MatchState, before: TableView, after: TableView) -> void:
	var name := func(id: String) -> String: return state.label(id, before)
	var owner := func(id: String) -> String:
		return TableView.text(before.card(id) if before.card(id) else after.card(id), "controllerId")
	for e: Dictionary in events:
		var id := TableView.text(e, "objectId")
		var player := TableView.text(e, "playerId")
		match e.type:
			"SpellCastEvent": state.note("%s casts %s." % [name.call(player), name.call(id)], player)
			"ZoneChangedEvent":
				var c := after.card(id)
				if e.get("to") == "BATTLEFIELD" and e.get("from") != "STACK" and after.on_table(id) and TableView.is_type(c, "LAND"): state.note("%s plays %s." % [name.call(c.controllerId), name.call(id)], c.controllerId)
			"AttackDeclaredEvent": state.note("%s attacks %s." % [name.call(e.attackerId), name.call(TableView.target(e))], owner.call(e.attackerId))
			"BlockDeclaredEvent": state.note("%s blocks %s." % [name.call(e.blockerId), name.call(e.attackerId)], owner.call(e.blockerId))
			"DamageDealtEvent": if TableView.target(e): state.note("%s takes %d damage." % [name.call(TableView.target(e)), e.amount])
			"TriggerPutOnStackEvent": if e.get("sourceId"): state.note("%s triggers." % name.call(e.sourceId), owner.call(e.sourceId))
			"TokenCreatedEvent": state.note("%s appears." % name.call(id), owner.call(id))
			"CardsDrawnEvent": state.note("%s draws %s." % [name.call(player), UiKit.plural(e.get("count", 1), "card")], player)
			"PlayerLeftGameEvent": state.note("%s leaves the game." % name.call(player))
