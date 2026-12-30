# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardInspector
extends BoxContainer
## A large card beside the pointer, with help for its keywords.

var _face: CardFace

var _at := Vector2.ZERO

# The text beside the card knows its height only after it was laid out once.
func _ready() -> void: minimum_size_changed.connect(func() -> void: if visible: _place.call_deferred(_at))

func open(face: CardFace, at: Vector2, notes: PackedStringArray, unread := PackedStringArray()) -> void:
	if _face != face:
		_face = face
		UiKit.clear(%Card)
		var room := get_viewport_rect().size
		%Card.add_child(CardPicture.new(face, floorf(minf(240.0, room.y * 0.66) if UiKit.low(self) else minf(minf(280.0, room.y * 0.4427), room.x * 0.6))))
		UiKit.clear(%Side)
		for id in UiWords.keywords_of(face).slice(0, 4):
			var line := UiKit.rich("", &"RichKeyword", 13)
			line.tree_entered.connect(func() -> void:
				line.clear()
				line.push_color(UiKit.color(&"gold_hi"))
				line.push_bold()
				line.add_text(UiWords.KEYWORDS[id][0])
				line.pop()
				line.pop()
				line.add_text(" " + UiWords.KEYWORDS[id][1]))
			%Side.add_child(line)
		for n in notes.slice(0, 5): %Side.add_child(UiKit.rich(n, &"RichNote", 13))
		if unread: %Side.add_child(UiKit.gap_list(unread))
		(%Glass as Control).visible = %Side.get_child_count() > 0
	show()
	vertical = UiKit.phone(self)
	reset_size()
	_at = at
	_place(at)
	_place.call_deferred(at)

func close() -> void:
	_face = null
	hide()

func _place(at: Vector2) -> void:
	const GAP := 28.0
	const PAD := 10.0
	var room := get_viewport_rect().size
	var box := get_combined_minimum_size()
	size = box
	var right := at.x + GAP + box.x + PAD <= room.x
	var left := at.x - GAP - box.x >= PAD
	var x := at.x + GAP if right else at.x - GAP - box.x if left else clampf(at.x - box.x * 0.5, PAD, maxf(PAD, room.x - box.x - PAD))
	# Without room beside the pointer the card goes above or below it, never under it.
	var y := at.y - box.y * 0.5 if right or left else at.y - GAP - box.y if at.y > room.y * 0.5 else at.y + GAP
	move_child(%Card, 1 if left and not right else 0)
	position = Vector2(x, clampf(y, PAD, maxf(PAD, room.y - box.y - PAD))).round()
