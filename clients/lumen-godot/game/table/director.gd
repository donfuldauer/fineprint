# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Director
extends Node
## Choreography: turns the change from one frame to the next into blows, spells, deaths and arrivals.

## A moment that places, companions and music react to.
signal announced(event: StageEvent)
## The hits have landed, so the new life totals may show.
signal settled(view: TableView)

const LAND_BURST := {"W": "holy", "U": "frost", "B": "smoke", "R": "ember", "G": "leaf", "C": "dust"}
const HURT := Color("#ff8866")

@export_group("Combat")
## Seconds between two attackers, and with more than five of them.
@export var gap := 0.2
@export var crowded_gap := 0.09
@export var wind_up := 0.2
@export var lunge := 0.13
## The hit stop: how long a blow holds still.
@export var contact := 0.07
@export var recoil := 0.34
@export_group("Arrivals")
@export var cast_seconds := 0.42
@export var land_seconds := 0.42
## Until the next arrival starts, when several cards arrive.
@export var overlap := 0.16
## From this power on a creature lands heavily.
@export var big_power := 4

class Fight:
	var attacker: String
	var blockers: Array[String] = []
	var target: String

## For the end of the match.
var damage_dealt := 0
var biggest_hit := 0
var creatures_fallen := 0
var spells_cast := 0

var _table: Table
var _vfx: Vfx
var _timeline: Timeline

func setup(table: Table, vfx: Vfx) -> void:
	_table = table
	_vfx = vfx
	_timeline = table.timeline

## await. Plays the change from the last frame to this one. Returns when play may go on.
func present(frame: Dictionary, view: TableView) -> void:
	var before := _table.view
	_table.layout = TableLayout.new(view, _table.state.viewer, _table.tall, _table.shape())
	if before == null:
		_table.sync(view, true, [])
		return _table.read_stack(frame.stack)
	var events: Array = frame.events
	var fought: Array[Dictionary] = []
	var burned: Array[Dictionary] = []
	for e: Dictionary in events: if e.type == "DamageDealtEvent": (fought if e.get("combat") else burned).append(e)
	if fought: await _clash(before, fought)
	if before.stack and events.any(func(e: Dictionary) -> bool: return e.type == "StackResolvedEvent"): await _resolve(before.stack[0], view, burned)
	else: for e in burned: _wound(e)
	_change_lives(before, view)
	await _depart(before, view)
	var arrivals := _table.sync(view, false, events)
	await _declare(before, view)
	await _arrive_all(arrivals)
	_small_moments(events)
	_table.read_stack(frame.stack)

func _announce(type: String, values: Dictionary) -> void: announced.emit(StageEvent.make(type, values))

# ---------------------------------------------------------------------- combat

## One hit lands. `from` is where it came from, or Vector3.INF.
func _wound(e: Dictionary, from := Vector3.INF) -> void:
	var id := TableView.target(e)
	var at := _table.point(id) if id else Vector3.INF
	var amount: int = e.get("amount", 0)
	if not at.is_finite(): return
	var way := Vector3.UP
	if from.is_finite(): way = Vector3(at.x - from.x, 0, at.z - from.z).normalized()
	_vfx.impact(at, way, amount)
	# Portraits count their own losses.
	var player := id.begins_with("PLAYER_")
	if not player: _vfx.number(at, "-%d" % amount, "damage")
	_table.sfx("hit.heavy" if amount >= 4 else "hit.light", at)
	var actor := _table.actor_of(id)
	if actor: _blink(actor)
	_announce("impact", {"amount": amount, "at": at, "mine": _table.is_mine(id) or _table.is_mine(_table.view.card(id).get("controllerId", ""))})
	if player and not _table.is_mine(id): damage_dealt += amount
	biggest_hit = maxi(biggest_hit, amount)

func _blink(actor: CardActor) -> void:
	await _timeline.run(0.3, func(t: float) -> void: if is_instance_valid(actor.card): actor.card.set_flash(1.0 - t, HURT))

## Attackers lift, tilt, lunge into what they hit and recoil.
func _clash(before: TableView, hits: Array[Dictionary]) -> void:
	var by_target := {}
	for e in hits: by_target[TableView.target(e)] = e
	var fights: Array[Fight] = []
	for c: Dictionary in before.battlefield:
		if TableView.attacking(c) == "": continue
		var fight := Fight.new()
		fight.attacker = c.objectId
		for b: Dictionary in before.battlefield: if c.objectId in TableView.blocking(b): fight.blockers.append(b.objectId)
		fight.target = fight.blockers[0] if fight.blockers else TableView.attacking(c)
		if ([fight.attacker, fight.target] + fight.blockers).any(func(id: String) -> bool: return id in by_target): fights.append(fight)
	var told := {}
	var all := _timeline.together()
	for i in fights.size():
		var actor := _table.actor_of(fights[i].attacker)
		if actor and _table.point(fights[i].target).is_finite():
			all.add(_timeline.hold.bind(actor, _strike.bind(actor, fights[i], i * (crowded_gap if fights.size() > 5 else gap), by_target, told)))
	await all.done()
	# Damage that no attacker told, for example from more blockers than one.
	for id: String in by_target: if id not in told: _wound(by_target[id])

func _strike(actor: CardActor, fight: Fight, delay: float, by_target: Dictionary, told: Dictionary) -> void:
	var goal := _table.point(fight.target)
	var start := actor.current()
	await _timeline.wait(delay)
	var away := Vector3(goal.x - start.position.x, 0, goal.z - start.position.z)
	var reach := away.length()
	away = away.normalized()
	var lean := (Quaternion(Vector3(away.z, 0, -away.x), 0.42) * start.rotation).normalized() if away else start.rotation
	# Anticipation, strike, a beat of contact, recoil.
	var back := start.position - away * 0.4
	await actor.move(CardPose.new(Vector3(back.x, 1.05, back.z), lean.slerp(start.rotation, 1.6), start.scale * 1.08), wind_up, Timeline.ease_out)
	_table.sfx("attack.whoosh", start.position)
	var there := start.position + away * maxf(0.3, reach - (0.72 if fight.blockers else 0.35))
	await actor.move(CardPose.new(Vector3(there.x, goal.y + 0.35, there.z), lean, start.scale * 1.12), lunge, Timeline.ease_in)
	for id: String in [fight.target] + fight.blockers + [fight.attacker]:
		if id not in by_target or id in told: continue
		told[id] = true
		_wound(by_target[id], start.position)
	if fight.blockers: _table.sfx("block", goal)
	for id in fight.blockers: if _table.actor_of(id): _push(_table.actor_of(id), away)
	await _timeline.wait(contact)
	await actor.move(start, recoil, Timeline.ease_back, 0.35)

## A blocker gives way and comes back.
func _push(actor: CardActor, away: Vector3) -> void:
	var rest := actor.current()
	var there := rest.position + away * 0.34
	await actor.move(rest.at(Vector3(there.x, 0.35, there.z)), 0.09, Timeline.ease_out)
	if is_instance_valid(actor.card): await actor.move(rest, 0.26, Timeline.ease_back)

## New attackers stamp the ground.
func _declare(before: TableView, view: TableView) -> void:
	var fresh := view.battlefield.filter(func(c: Dictionary) -> bool:
		return TableView.attacking(c) != "" and before.card(c.objectId) and TableView.attacking(before.card(c.objectId)) == "")
	if fresh.is_empty(): return
	_table.sfx("attack.declare")
	_announce("attack", {"amount": fresh.size(), "mine": _table.is_mine(fresh[0].controllerId)})
	for c: Dictionary in fresh: _vfx.burst("dust", _table.point(c.objectId), {"count": 10, "power": 0.6})
	await _timeline.wait(0.35)

# ---------------------------------------------------------------------- spells

## The top of the stack happens.
func _resolve(top: Dictionary, view: TableView, hits: Array[Dictionary]) -> void:
	var actor := _table.actor_of(top.objectId)
	var spell := TableView.text(top, "cardId") != ""
	var permanent := spell and view.battlefield.any(func(c: Dictionary) -> bool: return c.get("cardId") == top.cardId)
	var from := actor.position if actor else _table.point(_table.source_of(top.objectId))
	if not from.is_finite(): from = Vector3(5, 2, 0)
	if actor and not permanent:
		_table.sfx("resolve", from)
		await _timeline.run(0.22, func(t: float) -> void: actor.card.set_flash(sin(t * PI) * 0.4))
	var sweep := _table.state.pack.sweep(top.get("cardDefId", ""))
	if sweep and spell and not permanent:
		_announce("sweep", {})
		await _vfx.sweep(sweep, Vector3.ZERO)
		for e in hits: _wound(e)
		return
	var colors := _table.state.colors(top)
	var all := _timeline.together()
	if hits.is_empty():
		# Point out what a spell touched even when it deals no damage.
		for id in _table.targets_of(top.objectId).slice(0, 4):
			var to := _table.point(id)
			if to.is_finite(): all.add(_vfx.bolt.bind(from, to, {"colors": colors, "power": 1.0}))
	elif hits.size() > 4: for e in hits: _wound(e, from)
	else: for e in hits: all.add(_shoot.bind(e, from, colors))
	await all.done()

func _shoot(e: Dictionary, from: Vector3, colors: PackedStringArray) -> void:
	var id := TableView.target(e)
	var to := _table.point(id) if id else Vector3.INF
	if to.is_finite(): await _vfx.bolt(from, to, {"colors": colors, "power": float(e.get("amount", 1))})
	_wound(e, from)

## A new entry of the stack. Returns a coroutine for a spell, and an invalid callable for others.
func cast(c: Dictionary, actor: CardActor, home: CardPose) -> Callable:
	if TableView.text(c, "cardId") == "":
		# An ability, not a spell.
		_table.sfx("resolve", actor.position, 0.6)
		return Callable()
	if TableView.is_type(c, "LAND"): return Callable()
	var colors := _table.state.colors(c)
	var mine := _table.is_mine(c.controllerId)
	spells_cast += int(mine)
	_table.sfx("card.play", actor.position)
	_table.sfx("cast." + (colors[0] if colors else "C"), home.position, 0.9, 0.05)
	_announce("cast", {"colors": colors, "mine": mine})
	return func() -> void:
		await actor.move(home, cast_seconds, Timeline.ease_out, 0.5)
		_vfx.shockwave(home.position, {"radius": 1.4, "duration": 0.5})

# --------------------------------------------------------------- lives, deaths

func _change_lives(before: TableView, after: TableView) -> void:
	settled.emit(after)
	for p: Dictionary in after.players:
		var delta: int = p.life - before.player(p.playerId).get("life", p.life)
		if delta == 0: continue
		var at: Vector3 = _table.seat_point.call(p.playerId)
		if delta > 0: _vfx.burst("holy", at, {"count": 18, "power": 0.7})
		_table.sfx("life.gain" if delta > 0 else "life.loss", at, 0.8)
		_announce("life", {"amount": delta, "mine": _table.is_mine(p.playerId), "at": at})

## Permanents that leave the battlefield, told by how they leave.
func _depart(before: TableView, after: TableView) -> void:
	var all := _timeline.together()
	var gone: Array[String] = []
	var leaving := before.battlefield.filter(func(c: Dictionary) -> bool: return not after.on_table(c.objectId))
	for i in leaving.size():
		var c: Dictionary = leaving[i]
		var actor := _table.actor_of(c.objectId)
		var to := _whereabouts(c, after)
		if actor == null or to == "hand": continue
		gone.append(c.objectId)
		all.add(_timeline.hold.bind(actor, _end.bind(c, actor, to, minf(i * 0.07, 0.5), before, after)))
	await all.done()
	for id in gone: _table.drop(id)

func _whereabouts(c: Dictionary, after: TableView) -> String:
	if TableView.text(c, "cardId") == "": return "gone"
	var same := func(x: Dictionary) -> bool: return x.get("cardId") == c.cardId
	if after.graveyards.values().any(func(list: Array) -> bool: return list.any(same)): return "graveyard"
	if after.exile.any(same): return "exile"
	if after.hands.values().any(func(list: Array) -> bool: return list.any(same)): return "hand"
	return "gone"

func _end(c: Dictionary, actor: CardActor, to: String, delay: float, before: TableView, after: TableView) -> void:
	var at := actor.position
	var colors := _table.state.colors(c)
	await _timeline.wait(delay)
	if to == "gone" and not _table.state.pack.is_token(c.get("cardDefId", "")) and after.player(c.ownerId).get("handCount", 0) > before.player(c.ownerId).get("handCount", 0):
		# Back into a hand that this viewer cannot see.
		await actor.move(CardPose.new(_table.layout.hand_point(c.ownerId), CardPose.standing(), _table.piles.back_size), 0.45, Timeline.ease_both, 1.2)
		return
	if to == "exile":
		_table.sfx("exile", at)
		await _vfx.banish(actor.card)
		return
	_table.sfx("death", at, 0.9)
	if TableView.is_type(c, "CREATURE"):
		creatures_fallen += 1
		_announce("death", {"colors": colors, "mine": _table.is_mine(c.controllerId), "at": at})
	await _vfx.destroy(actor.card, colors)

# -------------------------------------------------------------------- arrivals

## Big arrivals one after another, plain ones overlapping.
func _arrive_all(arrivals: Array[Callable]) -> void:
	var all := _timeline.together()
	for go in arrivals:
		var one := _timeline.together()
		all.add(one.add.bind(go))
		if arrivals.size() > 1:
			one.add(_timeline.wait.bind(overlap))
			await one.down_to(1)
		else: await one.done()
	await all.done()

## await. A permanent reaches the battlefield.
func arrive(c: Dictionary, actor: CardActor, home: CardPose, token: bool, created: bool) -> void:
	var colors := _table.state.colors(c)
	var color := colors[0] if colors else "C"
	var mine := _table.is_mine(c.controllerId)
	var at := home.position
	var card := actor.card
	if TableView.is_type(c, "LAND"):
		card.set_mode("tile")
		_table.sfx("card.play", at, 0.8)
		await actor.move(home, land_seconds, Timeline.ease_both, 0.9)
		_table.sfx("land." + color, at)
		_vfx.shockwave(at, {"radius": 1.3, "duration": 0.6})
		return _vfx.burst(LAND_BURST[color], at, {"count": 16, "power": 0.6})
	if token and created:
		card.set_mode("tile", true)
		_table.sfx("token", at)
		_vfx.burst({"G": "leaf", "B": "smoke"}.get(color, "arcane"), at, {"count": 24, "power": 0.8})
		await actor.move(home, 0.4, Timeline.ease_back)
		return
	if created: card.set_mode("card", true)
	card.set_mode("tile")
	await actor.move(CardPose.new(at + Vector3.UP * 2.1, CardPose.flat(), home.scale), 0.34, Timeline.ease_out, 0.4)
	var signature := _table.state.pack.signature(c.get("cardDefId", ""))
	if signature:
		_announce("enter", {"colors": colors, "mine": mine, "at": at, "id": signature})
		await _timeline.hold(actor, _vfx.signature.bind(signature, card, at, mine))
		return
	var big := TableView.is_type(c, "CREATURE") and TableView.power(c) >= big_power
	_announce_later(0.33 if big else 0.19, {"colors": colors, "mine": mine, "at": at})
	await _timeline.hold(actor, _vfx.arrive.bind(card, at, colors, big))

func _announce_later(seconds: float, values: Dictionary) -> void:
	await _timeline.wait(seconds)
	_announce("enter", values)

## Counters and triggers.
func _small_moments(events: Array) -> void:
	for e: Dictionary in events:
		if e.type == "CountersChangedEvent":
			var id := TableView.target(e)
			var at := _table.point(id) if id else Vector3.INF
			if not at.is_finite(): continue
			_vfx.number(at, "%+d" % e.delta, "buff")
			_table.sfx("buff", at)
		elif e.type == "TriggerPutOnStackEvent" and e.get("sourceId"):
			var at := _table.point(e.sourceId)
			if at.is_finite(): _vfx.shockwave(at, {"radius": 1.1, "duration": 0.45})
