# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Table
extends Node3D
## The cards of one match in 3D: which card is where, what it shows, and what the pointer touches.
## The Director turns each change into motion before the cards come to rest here.

const CARD_LAYER := 2

@export var wide: TableShape
@export var narrow: TableShape
@export_group("Parts")
@export var timeline: Timeline
@export var fan: HandFan
@export var piles: CardPiles
@export var links: LinkArrows
@export var director: Director
## Holds the cards.
@export var holder: Node3D
@export_group("Motion")
@export var stiffness := 10.0
@export var hand_stiffness := 15.0
@export var raised_stiffness := 20.0
@export var dragged_stiffness := 24.0
@export var dragged_size := 1.25

var state: MatchState
## func(seat: String) -> Vector3 in front of a portrait.
var seat_point: Callable
var layout: TableLayout
var view: TableView
var slots: Dictionary[String, TableLayout.Slot] = {}
var decision: DecisionPanel: set = _set_decision
## Object under the pointer, or "".
var hovered := ""
## Position in the hand of the raised card, or -1.
var focus := -1
## Object ids of my hand from left to right.
var hand: Array[String] = []
var actors: Dictionary[String, CardActor] = {}
## Object id to the key of its actor, for every object on the table.
var keys: Dictionary[String, String] = {}

## Set before the first frame. Later changes go through `reshape`.
var tall := false
var _stack_links: Array[Dictionary] = []
## Object id of an ability on the stack to where it comes from.
var _sources := {}
var _lit := {}
var _dragged := ""
var _drag_point := Vector3.ZERO
var _leaving: Array[CardActor] = []

func setup(state_: MatchState, vfx: Vfx, seat_point_: Callable) -> void:
	state = state_
	seat_point = seat_point_
	links.vfx = vfx
	links.place_of = point
	director.setup(self, vfx)

func camera() -> Camera3D: return get_viewport().get_camera_3d()
func shape() -> TableShape: return narrow if tall else wide
func is_mine(seat: String) -> bool: return seat == layout.near
func sfx(sound: String, at := Vector3.ZERO, gain := 1.0, delay := 0.0) -> void:
	UiKit.sfx(sound, {"pan": clampf(at.x / 9.0, -0.8, 0.8), "gain": gain, "delay": delay})

# ----------------------------------------------------------------------- actors

func actor_of(id: String) -> CardActor: return actors.get(keys.get(id, ""))
## Where arrows and effects meet an object or a player. Vector3.INF for something unseen.
func point(id: String) -> Vector3:
	if id.begins_with("PLAYER_"): return seat_point.call(id)
	var actor := actor_of(id)
	return actor.position + Vector3.UP * 0.14 if actor else Vector3.INF

func make_actor(owner_seat: String) -> CardActor:
	var card := CardFactory.main.create()
	holder.add_child(card)
	card.set_sleeve(state.seat(owner_seat).sleeve if state.seat(owner_seat) else "ember")
	card.hit_body().collision_layer = 0
	return CardActor.new(card, timeline)

func retire(actor: CardActor) -> void:
	if not is_instance_valid(actor.card): return
	actor.cast_shadows(true)
	actor.card.hit_body().collision_layer = CARD_LAYER
	CardFactory.main.recycle(actor.card)

func drop(id: String) -> void:
	var actor := actor_of(id)
	actors.erase(keys.get(id, ""))
	keys.erase(id)
	if actor: retire(actor)

# ------------------------------------------------------------------------ rest

## Finds the slot of every card on the table. Returns [[card, zone], ...].
func _place(next: TableView) -> Array[Array]:
	slots = layout.arrange(next)
	var present: Array[Array] = []
	for c: Dictionary in next.battlefield: present.append([c, "battlefield"])
	for c: Dictionary in next.stack: present.append([c, "stack"])
	if state.viewer: for c: Dictionary in next.own_hand(state.viewer): present.append([c, "hand"])
	for p: Dictionary in next.players:
		# Only the top of a pile is a card of its own.
		for pair: Array in [[TableView.top_of(next.graveyards.get(p.playerId, [])), "graveyard"], [TableView.newest_of(next.exile_of(p.playerId)), "exile"]]:
			var top: Dictionary = pair[0]
			if top.is_empty(): continue
			present.append([top, pair[1]])
			slots[top.objectId] = TableLayout.Slot.new(layout.pile(p.playerId, pair[1]), "card")
		var command := next.command_of(p.playerId).slice(0, 4)
		for i in command.size():
			var pose := layout.pile(p.playerId, "command")
			pose.position += Vector3((-1 if is_mine(p.playerId) else 1) * i * 0.3, i * 0.02, 0)
			present.append([command[i], "command"])
			slots[command[i].objectId] = TableLayout.Slot.new(pose, "card")
	return present

## The window turned between tall and wide.
func reshape(tall_: bool) -> void:
	if tall_ == tall: return
	tall = tall_
	if view == null: return
	layout = TableLayout.new(view, state.viewer, tall, shape())
	_place(view)
	for id in slots: if actor_of(id): actor_of(id).set_home(slots[id].pose)
	piles.arrange(view, layout, state.viewer, true)

## Brings the actors in line with a view. Returns what has to be shown one after another:
## coroutines that play arrivals.
func sync(next: TableView, first: bool, events: Array) -> Array[Callable]:
	var before := view
	view = next
	var present := _place(next)
	# Keep an actor when the same card changes zones, under its new object id.
	var next_keys: Dictionary[String, String] = {}
	var wanted := {}
	for pair in present:
		var key := TableView.key_of(pair[0])
		if key in wanted: key = pair[0].objectId
		next_keys[pair[0].objectId] = key
		wanted[key] = true
	for key: String in actors.keys():
		if key in wanted: continue
		_leave(actors[key], key, before, next)
		actors.erase(key)
	keys = next_keys
	_order_hand(next)
	var zones := _zones_of(before)
	var arrivals: Array[Callable] = []
	var drawn := 0
	for pair in present:
		var c: Dictionary = pair[0]
		var zone: String = pair[1]
		var key := keys[c.objectId]
		var from: String = zones.get(key, "")
		var created := key not in actors
		var token := state.pack.is_token(c.get("cardDefId", "")) or events.any(func(e: Dictionary) -> bool: return e.type == "TokenCreatedEvent" and e.get("objectId") == c.objectId)
		if created: actors[key] = _enter(c, zone, token)
		var actor := actors[key]
		var card := actor.card
		var slot: TableLayout.Slot = slots.get(c.objectId)
		card.set_face(state.face(c))
		actor.cast_shadows(zone != "hand")
		card.hit_body().collision_layer = 0 if zone == "hand" else CARD_LAYER
		actor.stiffness = hand_stiffness if zone == "hand" else stiffness
		if slot: actor.set_home(slot.pose, first and zone != "hand")
		if zone == "hand":
			card.set_mode("card", created)
			if created: _draw(actor, drawn * (0.12 if first else 0.16))
			drawn += int(created)
		elif zone == "battlefield" and from != "battlefield" and not first:
			arrivals.append(director.arrive.bind(c, actor, slot.pose, token, created))
		else:
			card.set_mode(slot.mode if slot else "card", first)
			if zone == "stack" and from != "stack":
				var cast := director.cast(c, actor, slot.pose)
				if cast.is_valid(): arrivals.append(cast)
	piles.arrange(next, layout, state.viewer, first)
	show_status()
	return arrivals

## Keeps the order that the player sees and adds new cards at the end.
func _order_hand(next: TableView) -> void:
	var order: Array[String] = []
	if state.viewer: for c: Dictionary in next.own_hand(state.viewer): order.append(c.objectId)
	hand = hand.filter(func(id: String) -> bool: return id in order)
	for id in order: if id not in hand: hand.append(id)
	focus = mini(focus, hand.size() - 1)

func _zones_of(of: TableView) -> Dictionary:
	var zones := {}
	if of == null: return zones
	for c: Dictionary in of.battlefield: zones[TableView.key_of(c)] = "battlefield"
	for c: Dictionary in of.stack: zones[TableView.key_of(c)] = "stack"
	for seat: String in of.hands: for c: Dictionary in of.own_hand(seat): zones[TableView.key_of(c)] = "hand"
	return zones

## A new actor where the card seems to come from.
func _enter(c: Dictionary, zone: String, token: bool) -> CardActor:
	var actor := make_actor(c.ownerId)
	var slot: TableLayout.Slot = slots.get(c.objectId)
	var pose: CardPose
	if token and zone == "battlefield" and slot: pose = CardPose.new(Vector3(slot.pose.position.x, 1.2, slot.pose.position.z), slot.pose.rotation, 0.01)
	elif slot and zone not in ["battlefield", "stack"]: pose = slot.pose
	elif zone == "hand": pose = layout.pile(c.ownerId, "library").turned(CardPose.hidden())
	else:
		var from: String = c.controllerId if c.get("controllerId") else c.ownerId
		pose = piles.back_of(from)
		if pose == null: pose = CardPose.new(layout.hand_point(from), CardPose.standing(), piles.back_size)
	actor.set_home(pose, true)
	return actor

func _draw(actor: CardActor, after: float) -> void:
	await timeline.hold(actor, timeline.wait.bind(after))
	sfx("card.draw", actor.position, 0.8)

## A card that no longer has a place: under its pile, or gone.
func _leave(actor: CardActor, key: String, before: TableView, after: TableView) -> void:
	_leaving.append(actor)
	actor.card.hit_body().collision_layer = 0
	var card := {}
	if before:
		for list: Array in [before.stack, before.battlefield] + before.hands.values():
			for c: Dictionary in list: if card.is_empty() and "objectId" in c and TableView.key_of(c) == key: card = c
	if card:
		var to := layout.pile(card.ownerId, "library").turned(CardPose.hidden())
		for p: Dictionary in after.players:
			if (after.graveyards.get(p.playerId, []) as Array).any(func(c: Dictionary) -> bool: return c.get("cardId") == card.get("cardId")): to = layout.pile(p.playerId, "graveyard")
		await actor.move(to.sized(to.scale * 0.9), 0.35, Timeline.ease_both, 0.6)
	_leaving.erase(actor)
	retire(actor)

## Changes whose hand is shown, for a shared device. Nothing of the last player may stay visible, so
## the whole table is laid out again.
func look() -> void:
	hover("")
	drag("")
	for id: String in keys.keys(): drop(id)
	# Cards in flight are freed, because something may still move them.
	for actor in _leaving: actor.card.queue_free()
	_leaving.clear()
	hand.clear()
	_stack_links.clear()
	links.show_links([])
	view = null

# ---------------------------------------------------------------------- status

func _set_decision(panel: DecisionPanel) -> void:
	decision = panel
	if panel: panel.changed.connect(show_status)
	show_status()

## Damage, counters, keywords, halos and badges on every card, and the arrows.
func show_status() -> void:
	if view == null: return
	var halos := decision.halos() if decision else {}
	var badges := decision.badges() if decision else {}
	for id in keys:
		var c := view.card(id)
		var actor := actor_of(id)
		if actor == null or c.is_empty(): continue
		var here := view.on_table(id)
		var status := CardStatus.new()
		status.halo = halos.get(id, "none")
		if status.halo == "none" and decision and decision.kind == "PRIORITY_ACTION" and _cards_of(pile_of(id)).any(func(below: Dictionary) -> bool: return below.objectId in halos): status.halo = "playable"
		if status.halo == "none" and here: status.halo = "attacking" if TableView.attacking(c) else "blocking" if TableView.blocking(c) else "none"
		if id in _lit: status.halo = "source"
		status.tapped = here and TableView.is_tapped(c)
		status.summoning_sick = here and c.get("summoningSick") == true and TableView.is_type(c, "CREATURE")
		status.damage = c.get("markedDamage", 0)
		status.counters = c.get("counters", {})
		if here: status.keywords = TableView.keywords(c)
		status.badge = badges.get(id, 0)
		status.face_down = TableView.is_face_down(c)
		status.flipped = here and TableView.has_state(c, "flipped")
		status.phased_out = here and TableView.has_state(c, "phasedOut")
		actor.card.set_status(status)
	_show_links()

## Reads the targets of everything on the stack.
func read_stack(entries: Array) -> void:
	_stack_links.clear()
	_sources.clear()
	for i in entries.size():
		var entry: Dictionary = entries[i]
		var shown: String = view.stack[i].objectId if i < view.stack.size() else ""
		var from := shown
		if from == "": from = TableView.text(entry, "object")
		if from == "": from = TableView.text(entry, "source")
		if shown and entry.get("source"): _sources[shown] = entry.source
		if from == "": continue
		for target: Variant in entry.targets:
			if target == null: continue
			var to := on_stack(target)
			if to: _stack_links.append({"from": from, "to": to, "style": "stack"})
	_show_links()

## "STACK_2" to the object id of the third entry. Other ids stay.
func on_stack(id: String) -> String:
	if not id.begins_with("STACK_"): return id
	var at := id.trim_prefix("STACK_").to_int()
	return view.stack[at].objectId if at < view.stack.size() else ""
func source_of(id: String) -> String: return _sources.get(id, "")
func targets_of(id: String) -> Array[String]:
	var out: Array[String] = []
	for link in _stack_links: if link.from == id: out.append(link.to)
	return out

func _show_links() -> void:
	var all := _stack_links.duplicate()
	if decision: all.append_array(decision.links())
	if decision == null or decision.kind != "DECLARE_BLOCKERS":
		for c: Dictionary in view.battlefield if view else []:
			for attacker: String in TableView.blocking(c): all.append({"from": c.objectId, "to": attacker, "style": "block"})
	links.show_links(all)

## Lights a stack entry and everything it points at. "" ends it.
func glow(id: String) -> void:
	_lit.clear()
	if id: for lit in targets_of(id) + [id]: _lit[lit] = true
	show_status()

# --------------------------------------------------------------------- pointer

## Object at a point of the viewport, or "". Cards of the hand win.
func hit(at: Vector2) -> String:
	if _dragged == "":
		var i := fan.hit(camera(), hand.size(), focus, at)
		if i >= 0: return hand[i]
	var eye := camera()
	var from := eye.project_ray_origin(at)
	var found := get_world_3d().direct_space_state.intersect_ray(PhysicsRayQueryParameters3D.create(from, from + eye.project_ray_normal(at) * 100.0, CARD_LAYER))
	if found.is_empty(): return ""
	var card: CardNode = (found.collider as Node).get_meta(&"card")
	for id in keys: if actor_of(id) and actor_of(id).card == card: return id
	return ""

func is_in_hand(id: String) -> bool: return id in hand
## [seat, zone] of a card that lies in a graveyard or in exile, or [].
func pile_of(id: String) -> PackedStringArray:
	if view == null: return []
	for seat: String in view.graveyards: if (view.graveyards[seat] as Array).any(func(c: Dictionary) -> bool: return c.objectId == id): return [seat, "graveyard"]
	for c: Dictionary in view.exile: if c.objectId == id: return [c.ownerId, "exile"]
	return []

func _cards_of(pile: PackedStringArray) -> Array:
	if pile.is_empty(): return []
	return view.graveyards[pile[0]] if pile[1] == "graveyard" else view.exile_of(pile[0])

## The pointer is over an object, or over none with "".
func hover(id: String, at := Vector2.ZERO) -> void:
	if id != hovered:
		if actor_of(hovered): actor_of(hovered).card.clear_pointer()
		hovered = id
		var next := hand.find(id) if id else -1
		if next >= 0 and next != focus: sfx("card.hover", Vector3.ZERO, 0.7)
		focus = next
	var actor := actor_of(id) if id else null
	if actor == null: return
	var eye := camera()
	var middle := eye.unproject_position(actor.position)
	var right := eye.unproject_position(actor.card.transform * Vector3(0.5, 0, 0))
	var top := eye.unproject_position(actor.card.transform * Vector3(0, 0.7, 0))
	actor.card.set_pointer(Vector2((at.x - middle.x) / maxf(1.0, right.x - middle.x), (middle.y - at.y) / maxf(1.0, middle.y - top.y)))

## Carries a card of the hand, or drops it with "".
func drag(id: String, at := Vector2.ZERO) -> void:
	if id and _dragged == "": sfx("card.lift")
	_dragged = id
	if id: _drag_point = camera().project_ray_origin(at) + camera().project_ray_normal(at) * 8.2

## Where an object is in the viewport, or Vector2.INF.
func screen(id: String) -> Vector2:
	var at := point(id)
	return camera().unproject_position(at) if at.is_finite() else Vector2.INF

# ---------------------------------------------------------------------- update

func _process(delta: float) -> void:
	if hand: _hold_hand()
	for actor: CardActor in actors.values(): actor.update(delta)

func _hold_hand() -> void:
	var eye := camera()
	var poses := fan.poses(eye, hand.size(), -1 if _dragged else focus)
	for i in hand.size():
		var actor := actor_of(hand[i])
		if actor == null: continue
		if hand[i] == _dragged:
			var lean := clampf((_drag_point.x - actor.position.x) * -0.5, -0.4, 0.4)
			actor.set_home(CardPose.new(_drag_point, eye.global_basis.get_rotation_quaternion() * Quaternion(Vector3.BACK, lean), dragged_size))
			actor.stiffness = dragged_stiffness
		else:
			actor.set_home(poses[i])
			actor.stiffness = raised_stiffness if i == focus else hand_stiffness
