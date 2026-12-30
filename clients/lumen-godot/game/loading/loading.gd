# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name LoadingScreen
extends ColorRect
## Covers the window until the game is ready, or tells why it cannot start.

## The player doesn't want to wait for the remembered cards.
signal skip_requested

## Seconds until it covers everything.
const ARRIVAL := 0.25

@onready var _step: Label = %Step
@onready var _title: Label = %Title

func _ready() -> void:
	(%Skip as UiButton).pressed.connect(func() -> void:
		(%Skip as Control).hide()
		skip_requested.emit())
	($Middle/Column/Title/Halo as Control).resized.connect(_fit)
	_fit()

func _notification(what: int) -> void: if what == NOTIFICATION_RESIZED and is_node_ready(): _fit()

func _fit() -> void:
	(material as ShaderMaterial).set_shader_parameter(&"room", size)
	var halo: Control = $Middle/Column/Title/Halo
	(halo.material as ShaderMaterial).set_shader_parameter(&"room", halo.size)
	var failed := not (%Ring as Control).visible
	_title.add_theme_font_size_override(&"font_size", roundi(clampf(size.x * (0.05 if failed else 0.08), 24.0 if failed else 35.2, 41.6 if failed else 73.6)))

func tell(step: String) -> void: _step.text = step

func tell_part(part: float, step: String) -> void: tell("%s: %d %%" % [step, roundi(100.0 * part)])

## The name of the step is read out loud, the numbers are not.
func show_progress(progress: UiTypes.ImportProgress) -> void:
	if _step.text != progress.steps[progress.current]: tell(progress.steps[progress.current])
	(%Count as Label).text = UiWords.import_count(progress)
	(%Import as Control).show()
	UiKit.fill_bar(%Bar, progress)

func offer_skip() -> void: (%Skip as Control).show()

func end_progress() -> void:
	(%Import as Control).hide()
	(%Skip as Control).hide()

## Tab and Enter find the button.
func _unhandled_input(event: InputEvent) -> void:
	if not (%Skip as Control).visible or get_viewport().gui_get_focus_owner() != null: return
	if event.is_action_pressed(&"ui_focus_next") or event.is_action_pressed(&"ui_down") or event.is_action_pressed(&"ui_accept"):
		(%Skip as Control).grab_focus()
		accept_event()

## Comes back over the game. It lets go again with `leave`.
func arrive() -> void:
	modulate.a = 0.0
	# In real time, whatever the speed of the game.
	create_tween().set_ignore_time_scale().tween_property(self, ^"modulate:a", 1.0, ARRIVAL)

func fail(title: String, detail: String) -> void:
	(%Ring as Control).hide()
	_title.text = title
	_title.add_theme_font_override(&"font", preload("res://ui/fonts/title_bold.tres"))
	_step.text = detail
	_fit()

func leave() -> void:
	mouse_filter = MOUSE_FILTER_IGNORE
	var fade := create_tween()
	fade.tween_property(self, ^"modulate:a", 0.0, 0.9).set_trans(Tween.TRANS_SINE)
	fade.tween_callback(queue_free)
