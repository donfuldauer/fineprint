# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name TableLayout
extends RefCounted
## Where everything lies on the table. The same view always gives the same places.

class Slot:
	var pose: CardPose
	## Card or tile, see CardNode.set_mode.
	var mode: String
	func _init(pose_: CardPose, mode_ := "tile") -> void:
		pose = pose_
		mode = mode_

## The strip of table that belongs to a seat.
class Area:
	var x := 0.0
	var half := 0.0
	var near := false
	var scale := 1.0

## Lands of one kind, or another permanent on its own.
class Cell:
	var cards: Array
	var size: float
	var lap: float
	var width: float
	func _init(cards_: Array, size_: float, lap_: float) -> void:
		cards = cards_
		size = size_
		lap = lap_
		width = size + lap * (cards.size() - 1)

var shape: TableShape
## A window taller than wide gets a narrow, deep table, so cards stay large.
var tall: bool
## Seat at the near edge.
var near := ""
## The others from left to right along the far edge.
var far: Array[String] = []

static func is_tall(aspect: float) -> bool: return aspect < 0.9

func _init(view: TableView, viewer: String, tall_: bool, shape_: TableShape) -> void:
	tall = tall_
	shape = shape_
	var ids: Array[String] = []
	for p: Dictionary in view.players: ids.append(p.playerId)
	var at := maxi(0, ids.find(viewer))
	near = ids[at]
	far = ids.slice(at + 1) + ids.slice(0, at)

func area(seat: String) -> Area:
	var a := Area.new()
	a.half = shape.half
	a.near = seat == near
	if a.near: return a
	var n := maxi(1, far.size())
	var width := shape.half * 2.0 / n
	a.x = -shape.half + width * (maxi(0, far.find(seat)) + 0.5)
	a.half = width / 2.0 - (0.15 if n > 1 else 0.0)
	a.scale = maxf(0.62, 1.0 - (n - 1) * 0.14) if n > 1 else 1.0
	return a

## `zone` is library, graveyard, exile or command.
func pile(seat: String, zone: String) -> CardPose:
	var a := area(seat)
	var depth := ["library", "graveyard", "exile", "command"].find(zone)
	# A tall table has no room at the sides, so piles lie in the corners behind the lands.
	if tall and (a.near or far.size() == 1): return CardPose.new(Vector3((-3.75 if a.near else -4.1) + depth * 0.85, 0.08, 5.55 if a.near else -5.5), CardPose.flat(0.0 if a.near else PI), 0.7)
	# One column between the rows and the raised edge of the table. A second one would lie under the edge.
	# The library stands tall and needs a wider gap, or it hides a part of the graveyard.
	if a.near: return CardPose.new(Vector3(7.75, 0.08, 3.42 - depth * 1.22 + (0.13 if depth == 0 else 0.0)), CardPose.flat(), 0.82)
	if far.size() == 1: return CardPose.new(Vector3(-7.75, 0.08, -3.3 + depth * 1.22), CardPose.flat(PI), 0.82)
	return CardPose.new(Vector3(a.x - a.half + 0.35 + depth * 0.62, 0.08, -5.2 if tall else -4.55), CardPose.flat(PI), 0.42)

## Where a seat's hand is held, for cards that come and go unseen.
func hand_point(seat: String) -> Vector3:
	return Vector3(0, 4.2, 6.6) if seat == near else Vector3(area(seat).x, 1.6, -7)

## Object id to Slot, for the battlefield and the stack.
func arrange(view: TableView) -> Dictionary[String, Slot]:
	var slots: Dictionary[String, Slot] = {}
	var board := {}
	for c: Dictionary in view.battlefield: board[c.objectId] = c
	for p: Dictionary in view.players:
		var own := view.battlefield.filter(func(c: Dictionary) -> bool: return c.controllerId == p.playerId and not _is_attached(c, board))
		_rows(slots, own, area(p.playerId))
	for c: Dictionary in view.battlefield:
		if _is_attached(c, board) and _attach(slots, board, c, 0) == null: slots[c.objectId] = Slot.new(CardPose.new(Vector3(0, 0.1, 0.3)))
	# The stack stands to the right, facing the players, newest in front.
	for i in view.stack.size():
		var above := view.stack.size() - 1 - i
		slots[view.stack[i].objectId] = Slot.new(CardPose.new(Vector3(shape.stack - i * 0.12, 3.1 + above * 0.12 - i * 0.34, 0.35 - i * 0.62), CardPose.standing(0.1), 1.72 - i * 0.12), "card")
	return slots

func _is_attached(c: Dictionary, board: Dictionary) -> bool: return c.get("attachedTo") is String and c.attachedTo in board
func _tap(c: Dictionary) -> Quaternion: return CardPose.flat(-0.24 if TableView.is_tapped(c) else 0.0)

func _rows(slots: Dictionary[String, Slot], own: Array, a: Area) -> void:
	var creatures: Array[Dictionary] = []
	var rest: Array[Dictionary] = []
	# Equal lands overlap in stacks so a long game still fits.
	var lands := {}
	var land_count := 0
	for c: Dictionary in own:
		if TableView.is_type(c, "CREATURE"): creatures.append(c)
		elif TableView.is_type(c, "LAND"):
			(lands.get_or_add(c.cardDefId if c.get("cardDefId") else c.objectId, []) as Array).append(c)
			land_count += 1
		else: rest.append(c)
	# A young board gets larger cards.
	var big := (maxf(1.3, 1.62 - maxi(0, creatures.size() - 3) * 0.07) if a.half > 4 else 1.3) * a.scale
	var size := minf(big, a.half * 2.0 / maxi(1, creatures.size()) * 0.94)
	var step := minf(size + 0.2 * a.scale, (a.half * 2.0 - size) / (creatures.size() - 1)) if creatures.size() > 1 else 0.0
	for i in creatures.size():
		var c := creatures[i]
		var push := (-0.42 if a.near else 0.42) if TableView.attacking(c) else 0.0
		var place := Vector3(a.x + (i - (creatures.size() - 1) / 2.0) * step, 0.42 if push else 0.16, (shape.creatures if a.near else shape.far_creatures) + push)
		slots[c.objectId] = Slot.new(CardPose.new(place, _tap(c), size))
	var small := (maxf(0.92, 1.14 - own.size() * 0.012) if a.half > 4 else 0.92) * a.scale
	var lap := maxf(0.16, 0.44 - land_count * 0.02) * a.scale
	var cells: Array[Cell] = []
	for cards: Array in lands.values(): cells.append(Cell.new(cards, small, lap))
	for c in rest: cells.append(Cell.new([c], small * 1.12, 0.0))
	var gap := 0.24 * a.scale
	var total := -gap
	for cell in cells: total += cell.width + gap
	var squeeze := minf(1.0, a.half * 2.0 / maxf(total, 0.01))
	var x := a.x - total * squeeze / 2.0
	for cell in cells:
		for i in cell.cards.size():
			var place := Vector3(x + (cell.size / 2.0 + i * cell.lap) * squeeze, 0.07 + i * 0.012, shape.others if a.near else shape.far_others)
			slots[cell.cards[i].objectId] = Slot.new(CardPose.new(place, _tap(cell.cards[i]), cell.size * maxf(0.7, squeeze)))
		x += (cell.width + gap) * squeeze

## Attachments fan out behind their host.
func _attach(slots: Dictionary[String, Slot], board: Dictionary, c: Dictionary, depth: int) -> Slot:
	if c.objectId in slots: return slots[c.objectId]
	var host: Dictionary = board.get(c.attachedTo, {}) if c.get("attachedTo") is String else {}
	if host.is_empty() or depth >= 8: return null
	var base := _attach(slots, board, host, depth + 1)
	if base == null: return null
	var i: int = (host.attachments as Array).find(c.objectId) if host.get("attachments") else 0
	var p := base.pose.position
	var back := (1.0 if host.controllerId == near else -1.0) * (0.42 + i * 0.26) * base.pose.scale
	var slot := Slot.new(CardPose.new(Vector3(p.x + 0.3 * base.pose.scale, maxf(0.07, p.y - 0.05 - i * 0.015), p.z + back), _tap(c), base.pose.scale * 0.82))
	slots[c.objectId] = slot
	return slot
