# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PhaseBar
extends Control
## The five beats of a turn as a track. Small gems count the steps of a beat.

const ICONS: Array[String] = ["sun", "diamond", "swords", "diamond", "moon"]
@export var beat_size := 25.6: set = _set_beat_size
var step := "": set = _set_step
var mine := true: set = _set_mine
var _light: Array[float] = [0, 0, 0, 0, 0]
var _tween: Tween

func _set_beat_size(v: float) -> void:
	beat_size = v
	custom_minimum_size.y = v + (8.8 if v > 22 else 2.0)
	queue_redraw()
func _set_mine(v: bool) -> void:
	mine = v
	queue_redraw()
func _set_step(v: String) -> void:
	if v == step: return
	step = v
	var at := UiWords.phase_index(v)
	if _tween: _tween.kill()
	if UiKit.still or not is_inside_tree():
		for i in 5: _light[i] = 1.0 if i == at else 0.0
		return queue_redraw()
	_tween = create_tween().set_parallel().set_trans(Tween.TRANS_EXPO).set_ease(Tween.EASE_OUT)
	for i in 5: _tween.tween_method(func(x: float) -> void:
		_light[i] = x
		queue_redraw(), _light[i], 1.0 if i == at else 0.0, 0.35)

func _draw() -> void:
	var at := UiWords.phase_index(step)
	var r := beat_size * 0.5
	var y := r
	for x in 24:
		var from := lerpf(13.0, size.x - 13.0, x / 24.0)
		draw_line(Vector2(from, y), Vector2(from + (size.x - 26.0) / 24.0, y), Color(get_theme_color(&"rail"), 0.55), 1.0)
	for i in 5:
		var c := Vector2(lerpf(r, size.x - r, i / 4.0), y)
		var grown := r * (1.0 + 0.3 * _light[i])
		var box := Rect2(c - Vector2.ONE * grown, Vector2.ONE * grown * 2.0)
		draw_style_box(get_theme_stylebox(&"beat"), box)
		var ink := get_theme_color(&"past" if i < at else &"idle")
		if _light[i] > 0.01:
			draw_style_box(get_theme_stylebox(&"lit_mine" if mine else &"lit_theirs"), box)
			ink = get_theme_color(&"ink")
		var icon := UiKit.icon(ICONS[i], roundi(beat_size * (0.72 if _light[i] > 0.5 else 0.56)))
		draw_texture(icon, (c - icon.get_size() * 0.5).round(), ink)
		var steps: Array = UiWords.PHASES[i].steps
		if steps.size() < 2 or beat_size < 22: continue
		var now := steps.find("COMBAT_DAMAGE" if step == "FIRST_STRIKE_DAMAGE" else step)
		for k in steps.size():
			var p := Vector2(c.x + (k - (steps.size() - 1) * 0.5) * 8.0, y + 24.0)
			var lit := i == at and k <= now
			draw_colored_polygon([p + Vector2(0, -3.4), p + Vector2(3.4, 0), p + Vector2(0, 3.4), p + Vector2(-3.4, 0)], get_theme_color(&"pip_lit" if lit else &"pip"))

func _make_custom_tooltip(_text: String) -> Object: return null
func _get_tooltip(at: Vector2) -> String: return UiWords.PHASES[clampi(roundi((at.x - beat_size * 0.5) / maxf(size.x - beat_size, 1.0) * 4.0), 0, 4)].name
