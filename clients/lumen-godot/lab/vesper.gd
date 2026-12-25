# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## Bench of Vesper Court on the real stage.
##   tools/shot.sh res://lab/vesper.tscn out.png 0.5,1.2 "cam=table&poke=7@0.3" 960x540
## cam=table|menu|x,y,z,tx,ty,tz[,fov]   poke=0@1,3@1.5 (prop index @ seconds)   react=signature@1
## q=low|medium|high|ultra   still=1 for reduced motion   cards=1 lays plain cards on the rows
## fly=1 lets particles move in the frames before a picture (live=1 does too, but slowly)   stats=1 prints what was drawn
## Clicking a prop pokes it. Keys 1 to 9 and 0 fire moments of the match.
##   godot --headless --path . --fixed-fps 30 --script res://lab/vesper_test.gd   runs every poke and every moment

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

var _plan: Array[Dictionary] = []
var _time := 0.0
var _flying := false
var _shadows := false
@onready var stage: Stage = $Stage
@onready var field: Battlefield = $Vesper

func _ready() -> void:
	stage.apply_mood(field.mood)
	stage.fly(Vector3(0, 14.2, 10.6), Vector3(0, 0, 0.9), 36)

func shot_setup(options: Dictionary) -> void:
	_flying = options.has("fly")
	stage.set_quality(options.get("q", "high"))
	stage.reduced_motion = options.has("still")
	_shadows = stage.key.shadow_enabled
	var cam: String = options.get("cam", "table")
	if cam == "menu": stage.fly(Vector3(0, 3.2, 15), Vector3(0, 1.6, -6), 36)
	elif cam != "table":
		var v := cam.split_floats(",")
		stage.fly(Vector3(v[0], v[1], v[2]), Vector3(v[3], v[4], v[5]), v[6] if v.size() > 6 else 36.0)
	$Cards.visible = options.has("cards")
	if options.has("stats"): RenderingServer.frame_post_draw.connect(_print_stats)
	for item: String in str(options.get("poke", "")).split(",", false): _plan.append({"at": _when(item), "do": poke.bind(item.get_slice("@", 0).to_int())})
	for item: String in str(options.get("react", "")).split(",", false): _plan.append({"at": _when(item), "do": react.bind(item.get_slice("@", 0))})

func props() -> Array[Node]:
	return field.find_children("*", "CollisionObject3D", true, false).filter(func(b: Node) -> bool: return b.has_meta(&"label"))

func poke(index: int) -> void:
	var body := props()[index] as Node3D
	_call_poke(body, body.global_position)

func react(moment: String) -> void: field.react(StageEvent.make(MOMENTS[moment]["type"], MOMENTS[moment]))

func _process(delta: float) -> void:
	_time += delta
	if _flying:
		# shot.gd skips the frames before a picture, but particles only move in drawn ones: draw nothing else.
		var skipped := not RenderingServer.render_loop_enabled
		stage.camera.cull_mask = ~2 if skipped else 0xFFFFF
		stage.key.shadow_enabled = _shadows and not skipped
		get_viewport().scaling_3d_scale = 0.1 if skipped else 1.0
		RenderingServer.render_loop_enabled = true
	for step: Dictionary in _plan.duplicate():
		if step["at"] <= _time:
			_plan.erase(step)
			step["do"].call()

func _unhandled_input(event: InputEvent) -> void:
	var click := event as InputEventMouseButton
	if click and click.pressed and click.button_index == MOUSE_BUTTON_LEFT:
		var ray := PhysicsRayQueryParameters3D.create(stage.camera.project_ray_origin(click.position), stage.camera.project_position(click.position, 200.0), PROPS)
		var found := get_world_3d().direct_space_state.intersect_ray(ray)
		if found: _call_poke(found["collider"], found["position"])
	var key := event as InputEventKey
	if key and key.pressed and not key.echo and key.keycode >= KEY_0 and key.keycode <= KEY_9:
		react(MOMENTS.keys()[key.keycode - KEY_0])

func _call_poke(body: Node, at: Vector3) -> void:
	(body if body.has_method(&"poke") else body.get_parent()).call(&"poke", at)

func _print_stats() -> void:
	var kinds: Dictionary[String, Viewport.RenderInfoType] = {"seen": Viewport.RENDER_INFO_TYPE_VISIBLE, "shadows": Viewport.RENDER_INFO_TYPE_SHADOW}
	for kind in kinds:
		print("%s: %d draw calls, %d triangles" % [kind,
			get_viewport().get_render_info(kinds[kind], Viewport.RENDER_INFO_DRAW_CALLS_IN_FRAME),
			get_viewport().get_render_info(kinds[kind], Viewport.RENDER_INFO_PRIMITIVES_IN_FRAME)])

static func _when(item: String) -> float: return item.get_slice("@", 1).to_float() if item.contains("@") else 0.5
