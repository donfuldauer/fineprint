# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name CostRow
extends PrintPart
## Mana gems. Most styles start them at the left edge, because a fanned hand hides the right side of
## every card. The control's origin is the outer edge of the row, at the height of its middle.

@export var radius := 21.5
@export var right_aligned := false

var _symbols := PackedStringArray()

func show_face(face: CardFace, _status: CardStatus) -> void:
	_symbols.clear()
	for m in RegEx.create_from_string("\\{[^{}\\s]{1,6}\\}").search_all(face.cost).slice(0, 9): _symbols.append(m.get_string())
	queue_redraw()

func count() -> int:
	return _symbols.size()

func _step() -> float:
	return radius * (1.75 if _symbols.size() > 6 else 2.16)

## Where the row ends, seen from the origin.
func edge() -> float:
	var reach := radius * 2 + (_symbols.size() - 1) * _step()
	return -reach - radius * 0.6 if right_aligned else reach + radius * 0.62

func _draw() -> void:
	for i in _symbols.size():
		var x := -radius - (_symbols.size() - 1 - i) * _step() if right_aligned else radius + i * _step()
		CardGlyphs.draw(self, _symbols[i], Vector2(x, 0), radius)
