# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Control
## Soundboard: every scene, every effect, the mix and the intensity of a match.

const COMBINATIONS: Dictionary[String, Array] = {
	"signature arrival": [["cast.W", 0.0, 0.0], ["signature.rise", 0.5, 0.0], ["signature.hit", 2.45, 0.0]],
	"combat of five": [
		["attack.declare", 0.0, 0.0], ["attack.whoosh", 0.7, -1.0], ["hit.light", 0.95, -1.0], ["attack.whoosh", 0.92, -0.5], ["hit.heavy", 1.17, -0.5],
		["attack.whoosh", 1.14, 0.0], ["hit.light", 1.39, 0.0], ["attack.whoosh", 1.36, 0.5], ["hit.heavy", 1.61, 0.5], ["attack.whoosh", 1.58, 1.0],
		["hit.light", 1.83, 1.0], ["life.loss", 2.1, 0.0]],
	"board wipe": [
		["cast.B", 0.0, 0.0], ["sweep", 0.7, 0.0], ["death", 1.6, -1.0], ["death", 1.69, -0.6], ["death", 1.78, -0.2], ["death", 1.87, 0.2],
		["death", 1.96, 0.6], ["death", 2.05, 1.0]],
	"opening hand": [
		["card.shuffle", 0.0, 0.0], ["card.draw", 1.8, -0.5], ["card.draw", 1.92, -0.33], ["card.draw", 2.04, -0.17], ["card.draw", 2.16, 0.0],
		["card.draw", 2.28, 0.17], ["card.draw", 2.4, 0.33], ["card.draw", 2.52, 0.5]],
}

@export var board: LumenSoundBoard

var _mix := {"master": 0.9, "music": 0.8, "effects": 0.9, "ambience": 0.7}
var _pan := 0.0
var _pitch := 1.0
@onready var _rows: VBoxContainer = %Rows

func _ready() -> void:
	if board == null: board = get_node(^"/root/Sound") as LumenSoundBoard
	var group := ButtonGroup.new()
	var scenes := _row("Scene")
	for id: String in ["menu", "ziggurat", "vesper", "neon", "meridian", ""]:
		var button := _button(scenes, id if id else "silence", board.scene.bind(id))
		button.toggle_mode = true
		button.button_group = group
	var pause := _button(scenes, "pause", Callable())
	pause.toggle_mode = true
	pause.toggled.connect(board.pause)
	var mix := _row("Mix")
	_slider(mix, "intensity", 0.2, board.intensity)
	for key: String in _mix: _slider(mix, key, _mix[key], _on_fader.bind(key))
	_slider(mix, "pan", 0.5, func(x: float) -> void: _pan = x * 2.0 - 1.0)
	_slider(mix, "pitch", 0.5, func(x: float) -> void: _pitch = 2.0 ** (x * 2.0 - 1.0))
	var rows: Dictionary[String, Container] = {}
	for id: StringName in board.effects:
		var family := id.get_slice(".", 0) if "." in id and id != &"draw.game" else "moments"
		if not rows.has(family): rows[family] = _row(family)
		_button(rows[family], String(id) if family == "moments" else id.get_slice(".", 1), _on_effect.bind(id))
	var combinations := _row("Combinations")
	for title in COMBINATIONS: _button(combinations, title, _on_combination.bind(title))

## Options: id, a scene to enter.
func shot_setup(options: Dictionary) -> void:
	board.scene(options.get("id", ""))

func _row(title: String) -> Container:
	var label := Label.new()
	label.text = title.to_upper()
	label.theme_type_variation = &"Heading"
	_rows.add_child(label)
	var row := HFlowContainer.new()
	_rows.add_child(row)
	return row

func _button(row: Container, text: String, pressed: Callable) -> Button:
	var button := Button.new()
	button.text = text
	if pressed.is_valid(): button.pressed.connect(pressed)
	row.add_child(button)
	return button

func _slider(row: Container, text: String, value: float, changed: Callable) -> void:
	var box := HBoxContainer.new()
	row.add_child(box)
	var label := Label.new()
	label.text = text
	box.add_child(label)
	var slider := HSlider.new()
	slider.max_value = 1.0
	slider.step = 0.01
	slider.value = value
	slider.custom_minimum_size = Vector2(140, 0)
	slider.size_flags_vertical = SIZE_SHRINK_CENTER
	slider.value_changed.connect(changed)
	box.add_child(slider)

func _on_fader(value: float, key: String) -> void:
	_mix[key] = value
	board.volumes(_mix)

func _on_effect(id: StringName) -> void:
	board.sfx(id, {"pan": _pan, "pitch": _pitch})

func _on_combination(title: String) -> void:
	for step: Array in COMBINATIONS[title]: board.sfx(step[0], {"delay": step[1], "pan": step[2]})
