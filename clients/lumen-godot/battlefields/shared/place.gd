# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Place
extends Battlefield
## Clock and weather of a battlefield. It feeds the global shader parameters `place_*`, so leaves,
## water, light and particles of a place move together. Extend it for each battlefield.

## Gust strength above the ordinary breeze. Fades by itself.
var gust := 0.0
## Momentary surge of the lamps, fires and shafts of light, 0..1. Fades by itself.
var surge := 0.0
## Direct light eases to this. Multiplies the key and rim light, linear.
var sun := Color.WHITE
## Seconds since the place appeared.
var time := 0.0

var _drift := 0.0
var _shown := Color.WHITE

static func of(node: Node) -> Place:
	while node and not node is Place: node = node.get_parent()
	return node as Place

func _ready() -> void:
	if mood and not backstage:
		RenderingServer.global_shader_parameter_set(&"place_key", mood.key_position.normalized())
		RenderingServer.global_shader_parameter_set(&"place_fill_sky", _vector(mood.fill_sky) * mood.fill_intensity / PI)
		RenderingServer.global_shader_parameter_set(&"place_fill_ground", _vector(mood.fill_ground) * mood.fill_intensity / PI)
	_weather(0.0)

func _process(delta: float) -> void:
	_weather(delta)

## A gust at least this strong.
func blow(strength: float) -> void: gust = maxf(gust, strength)
func brighten(amount: float) -> void: surge = maxf(surge, amount)
## Tints the sun for a while, then `calm` applies.
func tint_sun(color: Color, seconds: float, calm: Color) -> void:
	sun = color
	after(seconds, func() -> void: sun = calm)

func after(seconds: float, what: Callable) -> void:
	create_tween().tween_callback(what).set_delay(seconds)

## Calls `what` with 0..1 over some seconds.
func glide(seconds: float, what: Callable) -> Tween:
	var tween := create_tween()
	tween.tween_method(what, 0.0, 1.0, seconds)
	return tween

func sfx(sound: String, at: Vector3, options := {}) -> void:
	var board := get_node_or_null(^"/root/Sound") as SoundBoard
	if board: board.sfx(sound, options.merged({"pan": clampf(at.x / 12.0, -0.8, 0.8)}))

func shake(trauma: float) -> void:
	var stage := Stage.of(self)
	if stage: stage.shake(trauma)

func flash(amount: float, color := Color.WHITE) -> void:
	var stage := Stage.of(self)
	if stage: stage.flash(amount, color)

func _weather(delta: float) -> void:
	time += delta
	gust = maxf(0.0, gust - delta * (0.35 + gust * 0.5))
	surge = maxf(0.0, surge - delta * (0.5 + surge))
	var stage := Stage.of(self)
	var calm := 0.4 if stage and stage.reduced_motion else 1.0
	var breeze := 0.75 + 0.35 * sin(time * 0.37) + 0.2 * sin(time * 0.91 + 2.0)
	_drift += delta * (1.0 + gust * 2.4) * calm
	_shown = _shown.lerp(sun, 1.0 - exp(-delta * 1.6))
	if backstage: return
	RenderingServer.global_shader_parameter_set(&"place_time", time)
	RenderingServer.global_shader_parameter_set(&"place_drift", _drift)
	RenderingServer.global_shader_parameter_set(&"place_wind", (breeze + gust * 1.6) * calm)
	RenderingServer.global_shader_parameter_set(&"place_sun", _vector(_shown))
	RenderingServer.global_shader_parameter_set(&"place_breeze", Vector3(0.35 + gust * 5.0, gust * 0.6, 0.12 + gust * 1.4))

static func _vector(c: Color) -> Vector3: return Vector3(c.r, c.g, c.b)
