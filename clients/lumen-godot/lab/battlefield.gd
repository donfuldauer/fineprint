# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Stage
## Bench for a battlefield. It lights and grades it the way the web version does, without stage/.
##   tools/shot.sh res://lab/battlefield.tscn out.png 0.5,1.2 "id=ziggurat&cam=table" 960x540
## cam=table|menu|x,y,z,tx,ty,tz[,fov]   poke=0@1,3@1.5 (prop index @ seconds)   react=signature@1
## lights=0 leaves only the ambient light of the materials, lights=open casts no shadows.
## cards=1 lays plain cards on the rows. live=1 draws every frame, which flying particles need.
## stats=1 prints what the graphics card had to draw.
## Clicking a prop pokes it. Keys 1 to 9 and 0 fire moments of the match.

const PROPS := 4
const MOMENTS: Dictionary[String, Dictionary] = {
	"mine": {"type": "turn", "mine": true, "amount": 3}, "theirs": {"type": "turn", "amount": 4},
	"castR": {"type": "cast", "colors": ["R"], "mine": true}, "castU": {"type": "cast", "colors": ["U"]},
	"enter": {"type": "enter", "colors": ["G"], "mine": true, "at": Vector3(1.5, 0, 2)},
	"signature": {"type": "enter", "colors": ["W"], "mine": true, "at": Vector3(0, 0, 2), "id": "titan"},
	"attack": {"type": "attack", "amount": 3, "mine": true}, "impact": {"type": "impact", "amount": 6, "at": Vector3(0, 0, -5), "mine": true},
	"death": {"type": "death", "colors": ["G"], "mine": true, "at": Vector3(-2, 0, 2)},
	"hurt": {"type": "life", "amount": -4, "mine": true, "at": Vector3(0, 0, 6)}, "heal": {"type": "life", "amount": 4, "mine": true, "at": Vector3(0, 0, 6)},
	"sweep": {"type": "sweep"}, "win": {"type": "gameover", "result": 1}, "lose": {"type": "gameover", "result": -1},
}

@export var id := "ziggurat"

var field: Battlefield
var _live := false
var _time := 0.0
var _plan: Array[Dictionary] = []
@onready var _view: SubViewport = $View
@onready var _picture: TextureRect = $Picture

func _enter_tree() -> void: add_to_group(&"stage")

func _ready() -> void:
	camera = $View/Camera
	_resize()
	get_viewport().size_changed.connect(_resize)
	for arg in OS.get_cmdline_user_args(): if arg.begins_with("id="): id = arg.get_slice("=", 1).get_slice("&", 0)
	await get_tree().process_frame
	if not field: show_field(id)

func shot_setup(options: Dictionary) -> void:
	_live = options.has("live")
	particles = float(options.get("particles", 1.0))
	reduced_motion = options.has("still")
	show_field(options.get("id", id))
	var cam: String = options.get("cam", "table")
	if cam == "menu": fly(Vector3(0, 3.2, 15), Vector3(0, 1.6, -6), 36)
	elif cam != "table":
		var v := cam.split_floats(",")
		fly(Vector3(v[0], v[1], v[2]), Vector3(v[3], v[4], v[5]), v[6] if v.size() > 6 else 36.0)
	$View/Cards.visible = options.has("cards")
	for light: Light3D in [$View/Key, $View/Rim]: light.visible = options.get("lights", "1") != "0"
	if options.get("lights") == "open": $View/Key.shadow_enabled = false
	if options.has("stats"): RenderingServer.frame_post_draw.connect(_print_stats)
	for item: String in str(options.get("poke", "")).split(",", false): _plan.append({"at": _when(item), "do": _poke.bind(item.get_slice("@", 0).to_int())})
	for item: String in str(options.get("react", "")).split(",", false): _plan.append({"at": _when(item), "do": _react.bind(item.get_slice("@", 0))})

func _print_stats() -> void:
	var kinds: Dictionary[String, Viewport.RenderInfoType] = {"seen": Viewport.RENDER_INFO_TYPE_VISIBLE, "shadows": Viewport.RENDER_INFO_TYPE_SHADOW}
	for kind in kinds:
		print("%s: %d draw calls, %d triangles" % [kind,
			_view.get_render_info(kinds[kind], Viewport.RENDER_INFO_DRAW_CALLS_IN_FRAME),
			_view.get_render_info(kinds[kind], Viewport.RENDER_INFO_PRIMITIVES_IN_FRAME)])

func show_field(name_: String) -> void:
	if field: field.free()
	field = (load("res://battlefields/%s/%s.tscn" % [name_, name_]) as PackedScene).instantiate()
	apply_mood(field.mood)
	_view.add_child(field)

func apply_mood(mood: Mood, _seconds := 0.0) -> void:
	_sun($View/Key, mood.key_color, mood.key_intensity, mood.key_position)
	_sun($View/Rim, mood.rim_color, mood.rim_intensity, mood.rim_position)
	var env := ($View/World as WorldEnvironment).environment
	env.background_color = mood.background.linear_to_srgb()
	env.fog_light_color = mood.fog_color.linear_to_srgb()
	env.fog_depth_begin = mood.fog_near
	env.fog_depth_end = mood.fog_far
	env.ambient_light_color = ((mood.fill_sky + mood.fill_ground) / 2.0).linear_to_srgb()
	env.ambient_light_energy = mood.fill_intensity / PI
	env.glow_intensity = mood.bloom_strength * 1.8 # Close to the wide passes of the web version.
	env.glow_hdr_threshold = mood.bloom_threshold
	var grade := _picture.material as ShaderMaterial
	for key: String in ["exposure", "saturation", "vignette"]: grade.set_shader_parameter(key, mood.get(key))
	for key: String in ["lift", "gain"]: grade.set_shader_parameter(key, Vector3(mood.get(key).r, mood.get(key).g, mood.get(key).b))

func fly(from: Vector3, to: Vector3, fov: float, _seconds := 0.0) -> void:
	camera.look_at_from_position(from, to)
	camera.fov = fov

func _sun(light: DirectionalLight3D, color: Color, intensity: float, from: Vector3) -> void:
	light.light_color = color.linear_to_srgb()
	light.light_energy = intensity / PI
	light.look_at_from_position(from, Vector3.ZERO)

func _process(delta: float) -> void:
	_time += delta
	if _live:
		# shot.gd skips the frames before a picture, but particles only move in drawn ones: draw them tiny.
		var skipped := not RenderingServer.render_loop_enabled
		_view.size = Vector2i(32, 18) if skipped else Vector2i(get_viewport().get_visible_rect().size)
		($View/Key as DirectionalLight3D).shadow_enabled = not skipped
		RenderingServer.render_loop_enabled = true
	for step: Dictionary in _plan.duplicate():
		if step["at"] <= _time:
			_plan.erase(step)
			step["do"].call()

func _unhandled_input(event: InputEvent) -> void:
	var click := event as InputEventMouseButton
	if click and click.pressed and click.button_index == MOUSE_BUTTON_LEFT:
		var ray := PhysicsRayQueryParameters3D.create(camera.project_ray_origin(click.position), camera.project_position(click.position, 200.0), PROPS)
		var found := _view.find_world_3d().direct_space_state.intersect_ray(ray)
		if found: _call_poke(found["collider"], found["position"])
	var key := event as InputEventKey
	if key and key.pressed and not key.echo and key.keycode >= KEY_0 and key.keycode <= KEY_9:
		_react(MOMENTS.keys()[key.keycode - KEY_0])

func _poke(index: int) -> void:
	var bodies := field.find_children("*", "CollisionObject3D", true, false).filter(func(b: CollisionObject3D) -> bool: return b.has_meta(&"label"))
	_call_poke(bodies[index], (bodies[index] as Node3D).global_position)

func _call_poke(body: Node3D, at: Vector3) -> void:
	(body if body.has_method(&"poke") else body.get_parent()).call(&"poke", at)

func _react(moment: String) -> void: field.react(StageEvent.make(MOMENTS[moment]["type"], MOMENTS[moment]))

func _resize() -> void: _view.size = get_viewport().get_visible_rect().size

static func _when(item: String) -> float: return item.get_slice("@", 1).to_float() if item.contains("@") else 0.5
