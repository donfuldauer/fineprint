# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## Cards that go to the top or bottom of a library or to a graveyard, in an order.

const ABOUT: Dictionary[String, Array] = {"Top": ["Top of the library", "The first card is drawn first"], "Bottom": ["Bottom of the library", "In this order"], "Graveyard": ["Graveyard", ""]}

var _to: Array
var _sort: Sortable
var _boxes: Array[Container] = []
var _nodes: Dictionary = {}

func _layout() -> String: return "wide"

func _build() -> void:
	_to = payload.destinations
	title("Place these cards" if _to.size() > 1 else "Arrange these cards")
	origin()
	var items: Array[Array] = []
	for d: String in _to:
		var lane := preload("res://ui/decisions/lane.tscn").instantiate()
		(lane.get_node(^"%Title") as Label).text = ABOUT[d][0]
		(lane.get_node(^"%Hint") as Label).text = ABOUT[d][1]
		(lane.get_node(^"%Hint") as Label).visible = ABOUT[d][1] != ""
		var cards := lane.get_node(^"%Cards") as Container
		cards.accessibility_name = ABOUT[d][0]
		_boxes.append(cards)
		body.add_child(lane)
		items.append(payload.cards.duplicate() if items.is_empty() else [])
	var named := names(keys_of(payload.cards))
	for id: int in payload.cards:
		var n := preload("res://ui/decisions/place_card.tscn").instantiate() as PlaceCard
		n.fill(named[object_key(id)], face_of(object_key(id)), _to, _to.map(func(d: String) -> String: return ABOUT[d][0]))
		(n.get_node(^"%Left") as UiButton).pressed.connect(func() -> void: _sort.step(id, -1))
		(n.get_node(^"%Right") as UiButton).pressed.connect(func() -> void: _sort.step(id, 1))
		n.sent.connect(func(lane: int) -> void: _sort.move(id, lane, _sort.lanes[lane].size()))
		_nodes[id] = n
	if _boxes.is_empty(): return
	_sort = Sortable.new(_boxes, items, _nodes, false)
	_sort.changed.connect(func() -> void:
		UiKit.sfx("card.lift", {"gain": 0.6})
		refresh())
	watch(func() -> void: for lane in _sort.lanes.size():
		var there := _sort.lanes[lane]
		(_boxes[lane].get_parent().get_node(^"%Empty") as Control).visible = there.is_empty()
		for at in there.size(): (_nodes[there[at]] as PlaceCard).place(at, there.size(), lane))

func _fit() -> void:
	super()
	var room := get_viewport_rect().size
	var n := maxi(_nodes.size(), 1)
	var several := _boxes.size() > 1
	var width := minf(minf(144.0 if several else 153.6, (room.x - 80.0) / n - 13.0), room.y * (0.155 if several else 0.25))
	if UiKit.phone(self): width = (room.x - 80.0) / 3.0
	elif UiKit.low(self): width = 96.0
	width = floorf(maxf(width, 102.4))
	for id: Variant in _nodes: (_nodes[id] as PlaceCard).set_width(width)
	for box in _boxes:
		box.custom_minimum_size = Vector2(minf(minf(n * (width + 13.0) - 13.0 if box.get_child_count() == n else 386.0, room.x - 70.0), room.x - 70.0), width * 0.45)
		(box.get_parent().get_node(^"%Empty") as Control).custom_minimum_size = Vector2(minf(386.0, room.x * 0.9 - 30.0), 60)

func lane(d: String) -> Array: return _sort.lanes[_to.find(d)].duplicate() if d in _to else []

func _main() -> Dictionary:
	return {"text": "Confirm", "hint": " · ".join(_to.map(func(d: String) -> String: return "%d %s" % [lane(d).size(), d.to_lower()])) if _to.size() > 1 else "", "ready": not _to.is_empty()}
func _submit() -> void: submit({"submitOrdering": {"top": lane("Top"), "bottom": lane("Bottom"), "graveyard": lane("Graveyard")}})
