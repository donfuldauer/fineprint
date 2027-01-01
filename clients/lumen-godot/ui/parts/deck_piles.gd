# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name DeckPiles
extends ScrollContainer
## A deck as pictures: a pile for each mana value, and the sideboard at the end.

signal taken(id: String, from: String)
signal inspected(id: String)

const WIDTH := 148.0
## Visible part of a card under the next one.
const STEP := 30.0
## func(at: Control, id: String, from: String) -> Variant, and functions for what is dropped on a pile.
var lift: Callable
var accepts: Callable
var drop: Callable
var _line := HBoxContainer.new()

func _init() -> void:
	_line.add_theme_constant_override(&"separation", 20)
	_line.size_flags_vertical = SIZE_EXPAND_FILL
	add_child(_line)

func show_deck(deck: Dictionary, cards: DeckCatalog) -> void:
	UiKit.clear(_line)
	for g in cards.grouped(deck.main, "value"): _pile(g.title, "main", g.rows, cards)
	var side: Array = []
	for g in cards.grouped(deck.sideboard, "value"): side.append_array(g.rows)
	if side: _pile("Sideboard", "sideboard", side, cards)
	if _line.get_child_count() == 0: _line.add_child(UiKit.label("Your deck is empty.", &"Empty"))

func _pile(title: String, from: String, rows: Array, cards: DeckCatalog) -> void:
	var column := VBoxContainer.new()
	column.set_drag_forwarding(Callable(), func(_at: Vector2, data: Variant) -> bool: return accepts.call(data, from), func(_at: Vector2, data: Variant) -> void: drop.call(data, from))
	var number: int = rows.reduce(func(n: int, r: Dictionary) -> int: return n + r.count, 0)
	column.add_child(UiKit.label("%s · %d" % [title, number], &"Strong"))
	var stack := Control.new()
	stack.mouse_filter = MOUSE_FILTER_PASS
	stack.custom_minimum_size = Vector2(WIDTH, (rows.size() - 1) * STEP + roundf(WIDTH * 1.4) + 8.0)
	column.add_child(stack)
	_line.add_child(column)
	for i in rows.size():
		var id: String = rows[i].id
		var b := UiButton.make("", taken.emit.bind(id, from), &"Flat").named("Remove one %s from the %s" % [cards.name_of(id), "main deck" if from == "main" else "sideboard"])
		b.mouse_filter = MOUSE_FILTER_PASS
		b.least = Vector2(WIDTH, roundf(WIDTH * 1.4))
		b.position.y = i * STEP
		b.add_child(CardPicture.new(cards.face_of(id), WIDTH))
		if rows[i].count > 1:
			var badge := PanelContainer.new()
			badge.theme_type_variation = &"BuilderTag"
			badge.mouse_filter = MOUSE_FILTER_IGNORE
			badge.add_child(UiKit.label("%d×" % rows[i].count, &"Gold"))
			b.add_child(badge)
			badge.set_anchors_and_offsets_preset(PRESET_TOP_RIGHT)
			badge.position.x += 13
		b.gui_input.connect(func(event: InputEvent) -> void:
			var click := event as InputEventMouseButton
			if click and click.pressed and click.button_index == MOUSE_BUTTON_RIGHT:
				b.accept_event()
				inspected.emit(id))
		b.set_drag_forwarding(func(_at: Vector2) -> Variant: return lift.call(b, id, from), Callable(), Callable())
		stack.add_child(b)
