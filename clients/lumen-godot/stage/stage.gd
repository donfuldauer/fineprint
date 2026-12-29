# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
extends Stage
## Camera, light, post-processing, quality and the clock. One per game, in the group "stage".
## Everything is in the scene. This script turns a Mood into the values of its nodes, see README.md.

## Three.js takes the light that a glossy surface mirrors (4 percent for anything but metal) away
## from its diffuse light. Godot doesn't, so diffuse light starts lower and highlights are raised.
const DIFFUSE_SHARE := 0.96
## The visibility term of Godot's highlights is an approximation that loses a little.
const HIGHLIGHT := 1.03
## Three.js scales the ACES curve by 1 / 0.6, Godot by 1.8. With the white point in the scene
## (where the curve reaches 1) both are the same function.
const EXPOSURE := 1.0 / 0.6 / 1.8
## Three.js fogs by depth, Godot by distance. This is the mean ratio of both over a 16:9 picture.
const FOG_STRETCH := 1.07
const ORDER: Array[String] = ["low", "medium", "high", "ultra"]
## Shadows reach this much behind what the camera looks at: the shadow area of the web version,
## which is 26 wide.
const SHADOW_MARGIN := 18.0

## Shown at the start and in the editor.
@export var mood: Mood: set = _set_mood
## low, medium, high, ultra or auto.
@export_enum("low", "medium", "high", "ultra", "auto") var start_quality := "high"
@export var tiers: Dictionary[String, StageTier] = {}
## The camera sways a little with the mouse.
@export var follow_pointer := true
## Extra limit for the ratio of pixels to points, for tests.
@export var max_pixel_ratio := 8.0
@export_group("Parts")
@export var rig: StageRig
@export var key: DirectionalLight3D
@export var rim: DirectionalLight3D
@export var surroundings: WorldEnvironment
@export var post: StagePost

## Seconds since the start, without long pauses.
var time := 0.0
## Lowers the tier when frames are slow. set_quality("auto") switches it on.
var adaptive := false

var _from: Mood
var _shown := Mood.new()
var _progress := 1.0
var _duration := 1.0
var _flash := 0.0
var _slow := 0
var _frames := 0

func _enter_tree() -> void:
	add_to_group(&"stage")
	if rig: camera = rig.camera

func _ready() -> void:
	# Whatever follows the camera reads it after this.
	process_priority = -100
	if mood: _show(mood)
	if Engine.is_editor_hint():
		set_process(false)
		set_process_input(false)
		return
	set_quality(start_quality)
	get_window().size_changed.connect(_fit)
	get_window().dpi_changed.connect(_fit)

func _process(delta: float) -> void:
	_measure(delta)
	delta = step(delta)
	time += delta
	rig.still = reduced_motion
	rig.advance(delta, time)
	key.directional_shadow_max_distance = rig.reach + SHADOW_MARGIN
	if _progress < 1.0:
		_progress = minf(1.0, _progress + delta / _duration)
		_show(_blend(_from, mood, _progress))
	post.flash = _flash
	post.time = time
	_flash = maxf(0.0, _flash - delta * 3.2)

func _input(event: InputEvent) -> void:
	var motion := event as InputEventMouseMotion
	if motion == null or not follow_pointer or motion.device == InputEvent.DEVICE_ID_EMULATION: return
	var at := motion.position / get_viewport().get_visible_rect().size * 2.0 - Vector2.ONE
	rig.pointer = Vector2(at.x, -at.y)

## The next tier below, or "" at the lowest.
func lower() -> String: return ORDER[ORDER.find(tier) - 1] if ORDER.find(tier) > 0 else ""

func set_quality(wanted: String) -> void:
	adaptive = wanted == "auto"
	_slow = 0
	_frames = 0
	_use(_guess() if adaptive else wanted)

func apply_mood(next: Mood, seconds := 0.0) -> void:
	if next == null: return
	_from = _shown.duplicate() as Mood
	_duration = maxf(seconds, 0.001)
	_progress = 0.0 if seconds > 0.0 else 1.0
	mood = next
	if _progress == 1.0: _show(next)

func shake(trauma: float) -> void:
	if not reduced_motion: rig.shake(trauma)

func flash(amount: float, color := Color.WHITE) -> void:
	_flash = maxf(_flash, amount * (0.15 if reduced_motion else 1.0))
	post.flash_color = color

func fly(to_position: Vector3, target: Vector3, fov: float, seconds := 0.0) -> void:
	rig.still = reduced_motion
	rig.move(to_position, target, fov, seconds)

func _set_mood(next: Mood) -> void:
	mood = next
	if Engine.is_editor_hint() and is_node_ready() and mood: _show(mood)

## Every value of a mood is a color, a number or a point.
func _blend(a: Mood, b: Mood, k: float) -> Mood:
	var result := Mood.new()
	for property in (Mood as Script).get_script_property_list():
		if property.usage & PROPERTY_USAGE_STORAGE:
			result.set(property.name, lerp(a.get(property.name), b.get(property.name), k))
	return result

func _show(m: Mood) -> void:
	_shown = m
	_light(key, m.key_color, m.key_intensity, m.key_position)
	_light(rim, m.rim_color, m.rim_intensity, m.rim_position)
	var world := surroundings.environment
	var hemisphere := world.sky.sky_material as ShaderMaterial
	hemisphere.set_shader_parameter(&"sky_radiance", _rgb(m.fill_sky) * m.fill_intensity / PI)
	hemisphere.set_shader_parameter(&"ground_radiance", _rgb(m.fill_ground) * m.fill_intensity / PI)
	world.background_color = m.background.linear_to_srgb()
	world.fog_light_color = m.fog_color.linear_to_srgb()
	world.fog_depth_begin = m.fog_near * FOG_STRETCH
	world.fog_depth_end = m.fog_far * FOG_STRETCH
	RenderingServer.global_shader_parameter_set(&"stage_fog_color", _rgb(m.fog_color))
	RenderingServer.global_shader_parameter_set(&"stage_fog_range", Vector2(m.fog_near, m.fog_far))
	world.tonemap_exposure = m.exposure * EXPOSURE
	post.bloom_strength = m.bloom_strength
	post.bloom_radius = m.bloom_radius
	post.bloom_threshold = m.bloom_threshold
	post.lift = m.lift
	post.gain = m.gain
	post.saturation = m.saturation
	post.vignette = m.vignette

func _light(light: DirectionalLight3D, color: Color, intensity: float, from: Vector3) -> void:
	light.light_color = color.linear_to_srgb()
	light.light_energy = intensity / PI * DIFFUSE_SHARE
	light.light_specular = HIGHLIGHT / DIFFUSE_SHARE
	light.look_at_from_position(from, Vector3.ZERO, Vector3.FORWARD if absf(from.normalized().y) > 0.999 else Vector3.UP)

func _rgb(color: Color) -> Vector3:
	return Vector3(color.r, color.g, color.b)

## `midway` is for a change during play. It keeps the filter of the shadows, because Godot builds all
## pipelines anew when that changes, which can stop the picture for seconds.
func _use(next: String, midway := false) -> void:
	if not tiers.has(next):
		push_warning("No quality tier " + next)
		return
	tier = next
	var level := tiers[tier]
	particles = level.particles
	key.shadow_enabled = level.shadow_size > 0
	key.directional_shadow_mode = level.shadow_mode
	if level.shadow_size > 0:
		RenderingServer.directional_shadow_atlas_set_size(level.shadow_size, true)
		if not midway: RenderingServer.directional_soft_shadow_filter_set_quality(level.shadow_filter)
	post.bloom = level.bloom
	post.occlusion = level.occlusion
	surroundings.environment.volumetric_fog_enabled = level.haze
	get_viewport().msaa_3d = level.msaa
	get_viewport().screen_space_aa = level.smoothing
	_fit()
	quality_changed.emit()

## The web version limits the ratio of pixels to points. On an ordinary screen this changes nothing.
func _fit() -> void:
	var density := _density()
	var share := tiers[tier].pixel_ratio / density
	if picture_height < 0: share = 1.0
	elif picture_height > 0: share = float(picture_height) / maxf(1.0, get_window().size.y)
	get_viewport().scaling_3d_scale = clampf(minf(share, max_pixel_ratio / density), 0.25, 1.0)

func _set_picture_height(v: int) -> void:
	if v == picture_height: return
	picture_height = v
	if is_node_ready() and tiers.has(tier): _fit()

func _density() -> float:
	var screen := get_window().current_screen
	var scale_factor := DisplayServer.screen_get_scale(screen)
	# Not every system reports a scale. 96 dots per inch are the usual meaning of 1.
	if scale_factor <= 1.0 and OS.get_name() in ["Windows", "Linux"]:
		scale_factor = snappedf(DisplayServer.screen_get_dpi(screen) / 96.0, 0.25)
	return clampf(scale_factor, 1.0, 4.0)

## A first guess from the hardware. _measure lowers it if frames are slow.
func _guess() -> String:
	var type := RenderingServer.get_video_adapter_type()
	if type == RenderingDevice.DEVICE_TYPE_CPU: return "low"
	if OS.has_feature("mobile"): return "medium"
	if type == RenderingDevice.DEVICE_TYPE_DISCRETE_GPU: return "high"
	var modest := RegEx.create_from_string("(?i)intel|uhd|iris|mali|adreno|powervr")
	return "medium" if modest.search(RenderingServer.get_video_adapter_name()) else "high"

func _measure(delta: float) -> void:
	if not adaptive or get_window().mode == Window.MODE_MINIMIZED: return
	_frames += 1
	if _frames < 90: return
	_slow = _slow + 1 if delta > 1.0 / 38.0 else maxi(0, _slow - 1)
	if _slow > 70 and lower() != "":
		_slow = 0
		_frames = 0
		_use(lower(), true)
