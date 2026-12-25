# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxSpray
extends GPUParticles3D
## One layer of a puff. Its look is the ShaderMaterial in `process_material`, see spray.gdshader.
## Turn `emitting` on in the editor for a preview.

enum Tone { OWN, CORE, MAIN, DEEP, ALT }

## Take the colors from the hue that the effect is played with.
@export var tone_a := Tone.OWN
@export var tone_b := Tone.OWN
## Quality and reduced motion never thin this one out.
@export var constant := false
## Parameters at force 1, for example "speed" or "amount". The material holds those at force 0.
@export var heavy: Dictionary[StringName, Variant] = {}

## Particles in the scene.
var usual := 0
var _material: ShaderMaterial
var _own: Dictionary[StringName, Variant] = {}

func setup() -> void:
	_material = process_material as ShaderMaterial
	usual = amount
## Starts from scratch. Options are parameters of the shader, plus hue, count, force and color.
func play(kit: VfxKit, options: Dictionary) -> void:
	for key in _own: _material.set_shader_parameter(key, _own[key])
	_own.clear()
	var n := float(usual)
	var force: float = options.get("force", 0.0)
	if force > 0.0:
		for key in heavy:
			if key == &"amount": n = lerpf(n, heavy[key], force)
			else: _change(key, lerp(_value(key), heavy[key], force))
	var hue: VfxHue = options.get("hue")
	if hue:
		if tone_a: _change(&"color_a", _tone(hue, tone_a).linear_to_srgb())
		if tone_b: _change(&"color_b", _tone(hue, tone_b).linear_to_srgb())
	if "color" in options: _paint(options["color"])
	for key: String in options:
		if key not in ["hue", "count", "force", "color", "layers", "total"]: _change(key, options[key])
	n *= float(options.get("count", 1.0)) * (1.0 if constant else kit.density)
	if one_shot:
		n = floorf(n) + (1.0 if kit.rand.randf() < fmod(n, 1.0) else 0.0)
		lifetime = maxf(_longest(), 0.05)
	visible = n >= 1.0 or not one_shot
	if not visible: return
	amount = maxi(1, roundi(n))
	seed = kit.rand.randi()
	restart(true)
## Turns a running stream.
func steer(direction: Vector3) -> void:
	_change(&"direction", direction)
func _longest() -> float:
	var life: Vector2 = _value(&"life", Vector2.ONE)
	var delay: Vector2 = _value(&"delay", Vector2.ZERO)
	var wave: Vector2 = _value(&"wave", Vector2.ZERO)
	var late := 0.0
	for i: int in _value(&"spot_count", 0): late = maxf(late, _value(&"spots", PackedVector4Array())[i].w)
	return life.y + delay.y + late + (wave.y + 0.05 if wave.x > 0.0 else 0.0)
## A color from outside, at the brightness of this layer.
func _paint(color: Color) -> void:
	var a: Color = (_value(&"color_a", Color.WHITE) as Color).srgb_to_linear()
	var c := VfxMath.pure(color) * maxf(a.r, maxf(a.g, a.b))
	_change(&"color_a", c.linear_to_srgb())
	_change(&"color_b", (c * 0.6).linear_to_srgb())
	_change(&"palette_size", 0)
func _tone(hue: VfxHue, tone: Tone) -> Color:
	return [Color.WHITE, hue.core, hue.main, hue.deep, hue.alt][tone]
func _change(key: StringName, value: Variant) -> void:
	if key not in _own: _own[key] = _material.get_shader_parameter(key)
	_material.set_shader_parameter(key, value)
## Parameters that the material leaves out have the default of the shader, repeated here as `usually`.
func _value(key: StringName, usually: Variant = null) -> Variant:
	var value: Variant = _material.get_shader_parameter(key)
	return value if value != null else usually
