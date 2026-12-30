# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name TableInput
extends Control
## Mouse, touch and keys for everything that isn't interface: the cards of the match and the scenery.
## It fills the window below the interface, so it only gets what no button wants.

const NEAR := 14.0

## Seconds that the pointer rests on a card before it is shown larger.
@export var inspect_after := 0.32
## Seconds of a touch that opens a card.
@export var hold_after := 0.42
## A card dropped above this part of the window is played.
@export var drop_line := 0.71

## The match that listens, or null.
var match_flow: MatchFlow
var world: World
var hud: Hud

class Press:
	var id := ""
	var from_hand := false
	var at: Vector2
	var since := 0
	var drag := false
	var touch := false
	## The card was raised before this touch.
	var raised := false

var _press: Press
var _inside := false
var _pointer := Vector2.ZERO
var _hovered := ""
var _resting := 0.0
var _inspecting := false

func _ready() -> void:
	mouse_entered.connect(func() -> void: _inside = true)
	mouse_exited.connect(func() -> void: _inside = false)

func _table() -> Table: return match_flow.table if match_flow and hud.is_visible_in_tree() else null
func _hit() -> String: return _table().hit(_pointer) if _table() else ""

func _gui_input(event: InputEvent) -> void:
	var mouse := event as InputEventMouse
	if mouse == null: return
	_pointer = mouse.global_position
	_inside = true
	var button := event as InputEventMouseButton
	if button == null: return _drag()
	if button.button_index == MOUSE_BUTTON_RIGHT and button.pressed and _hit(): match_flow.detail(_hit())
	if button.button_index != MOUSE_BUTTON_LEFT: return
	accept_event()
	if button.canceled: _let_go(false)
	elif button.pressed: _grab_card(button.device == InputEvent.DEVICE_ID_EMULATION)
	else: _let_go(true)

func _grab_card(touch: bool) -> void:
	get_viewport().gui_release_focus()
	_press = Press.new()
	_press.id = _hit()
	_press.from_hand = _press.id != "" and _table().is_in_hand(_press.id)
	_press.at = _pointer
	_press.since = Time.get_ticks_msec()
	_press.touch = touch
	_press.raised = _press.from_hand and _table().hovered == _press.id

func _drag() -> void:
	if _press == null or _press.id == "" or _table() == null: return
	if _press.from_hand and _pointer.y < _press.at.y - NEAR: _press.drag = true
	if _press.drag: _table().drag(_press.id, _pointer)

func _let_go(commit: bool) -> void:
	var press := _press
	_press = null
	if _table(): _table().drag("")
	if press == null or not commit: return
	if press.drag:
		if _table() and _pointer.y < size.y * drop_line: match_flow.choose(press.id)
	elif _pointer.distance_to(press.at) < NEAR:
		if press.id == "" or _table() == null:
			var prop := world.prop_at(_pointer)
			if prop: prop.poke()
		elif press.touch and Time.get_ticks_msec() - press.since > hold_after * 1000.0: match_flow.detail(press.id)
		# The first tap raises a card, the second plays it.
		elif press.touch and press.from_hand and not press.raised: _table().hover(press.id, _pointer)
		else: match_flow.click(press.id)

func _unhandled_input(event: InputEvent) -> void:
	if _table() == null or event.is_echo(): return
	if event.is_action_pressed(&"ui_cancel"):
		if not match_flow.take_back(): hud.open_menu()
		accept_event()
	elif event.is_action_pressed(&"ui_accept"):
		match_flow.confirm()
		accept_event()

## Once per frame, because cards move under a resting pointer.
func _process(delta: float) -> void:
	if _press and _press.drag: return
	var table := _table()
	# A finger leaves nothing under it, so a raised card stays raised until the next touch.
	var id := _hit() if _inside else ""
	if table: table.hover(id, _pointer)
	if id != _hovered:
		_hovered = id
		_resting = 0.0
		_stop_inspecting()
	_resting += delta
	if id and not _inspecting and _resting > inspect_after and not table.is_in_hand(id):
		var face := match_flow.state.face_of(id)
		_inspecting = face != null
		if face: hud.inspect(face, table.screen(id), match_flow.state.notes(id), match_flow.state.unread(match_flow.state.card(id)))
	var prop := world.prop_at(_pointer) if _inside and id == "" else null
	mouse_default_cursor_shape = CURSOR_POINTING_HAND if id or prop else CURSOR_ARROW
	tooltip_text = prop.label if prop else ""

func _stop_inspecting() -> void:
	if _inspecting: hud.inspect(null)
	_inspecting = false
