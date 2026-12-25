# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxNumber
extends MeshInstance3D
## A floating number. The text is painted once in a small viewport: rim and fill. The shader
## adds a halo and a shadow.

## Text wider than this is set smaller.
const ROOM := 428.0

@export var canvas: SubViewport
@export var rim: Label
@export var fill: Label
@export var font_size := 172

var time := INF
var from: Vector3
var _side := 0.0
var _heavy := 0.0

func _ready() -> void:
	visible = false
	(material_override as ShaderMaterial).set_shader_parameter(&"text", canvas.get_texture())
func show_text(at: Vector3, text: String, tone: VfxNumberTone, side: float) -> void:
	# ASCII hyphens are too short next to capitals.
	_paint(text.replace("-", "\u2212").left(14), tone)
	from = at
	time = 0.0
	_side = side
	_heavy = clampf((absf(text.to_float()) if text.to_float() else 1.0) / 7.0, 0.0, 1.0)
	visible = true
	_place(false)
func _paint(text: String, tone: VfxNumberTone) -> void:
	var px := font_size
	var wide := fill.label_settings.font.get_string_size(text, HORIZONTAL_ALIGNMENT_LEFT, -1, px).x
	if wide > ROOM: px = int(px * ROOM / wide)
	for label: Label in [rim, fill]:
		label.text = text
		label.label_settings.font_size = px
	(material_override as ShaderMaterial).set_shader_parameter(&"glow", VfxMath.rgb(tone.glow))
	# A quarter of an outline size is what sticks out.
	rim.label_settings.outline_size = roundi(px * 0.26)
	rim.label_settings.outline_color = tone.rim
	rim.label_settings.font_color = tone.rim
	fill.label_settings.outline_size = roundi(px * 0.07)
	var ink := fill.material as ShaderMaterial
	ink.set_shader_parameter(&"top", tone.top)
	ink.set_shader_parameter(&"middle", tone.middle)
	ink.set_shader_parameter(&"bottom", tone.bottom)
	var middle := canvas.size.y * 0.5 + px * 0.35
	ink.set_shader_parameter(&"span", Vector2(middle - px * 0.72, middle + px * 0.04))
	var font := fill.label_settings.font
	for label: Label in [rim, fill]: label.position.y = middle - font.get_ascent(px)
	ink.set_shader_parameter(&"span", ink.get_shader_parameter(&"span") - Vector2.ONE * fill.position.y)
	canvas.render_target_update_mode = SubViewport.UPDATE_ONCE
## False when it has gone.
func tick(dt: float, calm: bool) -> bool:
	time += dt
	if _place(calm): return true
	visible = false
	return false
func _place(calm: bool) -> bool:
	var end := 1.25 + _heavy * 0.35
	var leave := VfxMath.part(time, end - 0.32, end)
	var punch := 1.65 - 0.65 * VfxMath.out_back(VfxMath.part(time, 0.1, 0.34), 2.2)
	if calm: punch = VfxMath.out_cubic(VfxMath.part(time, 0.0, 0.15))
	elif time < 0.1: punch = 0.4 + 1.25 * VfxMath.out_cubic(time / 0.1)
	scale = Vector3.ONE * maxf((0.95 + _heavy * 0.55) * punch * (1.0 - leave * 0.25), 0.001)
	var up := 0.55 + 0.5 * VfxMath.out_cubic(VfxMath.part(time, 0.0, 0.5)) + 0.45 * leave
	global_position = from + Vector3(_side * 0.12 * VfxMath.out_cubic(VfxMath.part(time, 0.0, end)), up, 0.0)
	set_instance_shader_parameter(&"turn", 0.0 if calm else _side * 0.1 * (1.0 - VfxMath.out_cubic(VfxMath.part(time, 0.0, 0.4))))
	set_instance_shader_parameter(&"fade", VfxMath.part(time, 0.0, 0.05) * (1.0 - leave))
	set_instance_shader_parameter(&"heat", 0.0 if calm else 0.7 * (1.0 - VfxMath.part(time, 0.02, 0.12)))
	return time < end
