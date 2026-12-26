# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardPiles
extends Node
## Card backs: libraries, and hands that the viewer cannot see.

## Backs of one hand that are drawn at most.
@export var most_backs := 24
## Cards of a library for each layer that is drawn.
@export var cards_per_layer := 13
@export var most_layers := 5
@export var back_size := 0.62

## Player id to Array[CardActor], the topmost last.
var _backs := {}
var _libraries := {}
@onready var _table: Table = get_parent()

func _process(delta: float) -> void:
	for group: Dictionary in [_backs, _libraries]:
		for list: Array in group.values(): for actor: CardActor in list: actor.update(delta)

func arrange(view: TableView, layout: TableLayout, viewer: String, jump: bool) -> void:
	for p: Dictionary in view.players:
		var base := layout.pile(p.playerId, "library")
		var layers := mini(most_layers, 1 + floori(p.libraryCount / float(cards_per_layer))) if p.libraryCount else 0
		_fill(_libraries, p.playerId, layers, func(i: int) -> CardPose: return CardPose.new(base.position + Vector3.UP * i * 0.05, CardPose.hidden(), base.scale), base, true)
		var count := 0 if viewer == p.playerId else mini(p.handCount, most_backs)
		_fill(_backs, p.playerId, count, _held_back.bind(count, layout, layout.area(p.playerId)), base, jump)

func _held_back(i: int, count: int, layout: TableLayout, a: TableLayout.Area) -> CardPose:
	var k := i - (count - 1) / 2.0
	var step := minf(0.36 * a.scale, a.half * 1.2 / maxi(1, count))
	var side := 0.0 if a.near else a.half * 0.4 if layout.far.size() > 1 else 2.6 if layout.tall else 3.5
	var depth := (5.6 if layout.tall else 6.4) if a.near else (-5.2 if layout.tall else -4.75) - a.scale * 0.35
	return CardPose.new(Vector3(a.x + side + k * step, (1.2 if a.near else 0.9) - absf(k) * 0.02 + i * 0.004, depth),
		CardPose.standing() * Quaternion(Vector3.UP, PI) * Quaternion(Vector3.BACK, k * 0.05), back_size * a.scale)

func _fill(group: Dictionary, seat: String, count: int, place: Callable, from: CardPose, jump: bool) -> void:
	var list: Array = group.get_or_add(seat, [])
	while list.size() > count: _table.retire(list.pop_back())
	while list.size() < count:
		var actor := _table.make_actor(seat)
		actor.card.set_face(null)
		actor.card.set_mode("card", true)
		var status := CardStatus.new()
		status.face_down = true
		actor.card.set_status(status)
		actor.set_home(from.turned(CardPose.hidden()), true)
		if not jump: _table.sfx("card.draw", from.position, 0.5, list.size() * 0.05)
		list.append(actor)
	for i in list.size(): (list[i] as CardActor).set_home(place.call(i), jump)

## Where an unseen hand gives a card from, or null.
func back_of(seat: String) -> CardPose:
	var list: Array = _backs.get(seat, [])
	return (list[-1] as CardActor).current() if list else null
