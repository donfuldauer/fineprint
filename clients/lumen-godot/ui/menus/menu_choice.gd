# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MenuChoice
extends UiButton
## A line of the main menu. A thread of light runs under it when it is highlighted.

@export var title := ""
@export var hint := ""
@export var sign_name := ""
## The bigger first line.
@export var first := false
var _lit := 0.0
var _run: Tween

func fill(title_: String, hint_: String, sign_: String, first_: bool) -> MenuChoice:
	title = title_
	hint = hint_
	sign_name = sign_
	first = first_
	return self

func _ready() -> void:
	(%Title as Label).text = title
	(%Hint as Label).text = hint
	(%Sign as UiIcon).symbol = sign_name
	accessibility_name = title
	accessibility_description = hint
	super()
	for s: Signal in [mouse_entered, mouse_exited, focus_entered, focus_exited]: s.connect(_light)
	resized.connect(_paint)
	_paint()

func fit(tall: float, low: bool) -> void:
	var pad := clampf(tall * 0.0105, 4.8, 12.0)
	(%Pad as Control).add_theme_constant_override(&"margin_top", int(pad))
	(%Pad as Control).add_theme_constant_override(&"margin_bottom", int(pad))
	UiKit.tight(%Title, roundi(clampf(tall * 0.052, 27.0, 46.0) if first else clampf(tall * 0.035, 20.0, 31.0)), 1.12)
	(%Hint as Control).visible = not low

func _light() -> void:
	var to := 1.0 if is_hovered() or has_focus() else 0.0
	if _run: _run.kill()
	if UiKit.still or not is_inside_tree():
		_lit = to
		return _paint()
	_run = create_tween().set_trans(Tween.TRANS_EXPO).set_ease(Tween.EASE_OUT)
	_run.tween_method(func(v: float) -> void:
		_lit = v
		_paint(), _lit, to, 0.5)

func _paint() -> void:
	var on := _lit > 0.4
	(%Title as Label).add_theme_color_override(&"font_color", Color("#ded3c2").lerp(UiKit.color(&"gold_hi"), 1.0 if first else _lit))
	(%Gem as Control).theme_type_variation = &"ChoiceGemLit" if on or first else &"ChoiceGem"
	(%Pad as Control).add_theme_constant_override(&"margin_left", roundi(_lit * 12.8))
	(%Line as Control).scale.x = lerpf(0.12, 1.0, _lit)
	(%Line as Control).modulate.a = lerpf(0.55, 1.0, _lit)
	(%Sign as Control).modulate.a = _lit
	(%Sign as Control).offset_transform_enabled = true
	(%Sign as Control).offset_transform_position.x = (1.0 - _lit) * -10.0
	(%Glow as Control).modulate.a = _lit if has_focus() and UiKit.by_keyboard else 0.0
