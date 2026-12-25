# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## Bench of the battlefield Meridian in the light of the real stage.
##   tools/shot.sh res://lab/meridian.tscn out.png 0.5,1.2 "cam=table&q=high" 960x540
## The options are those of the web version (src/lab/neon.lab.ts), so pictures can be compared:
## cam=table|menu|corner|left|right|back|centre|rim|home|prop:<n>   q=low|medium|high|ultra
## poke=0@0.5,3@1 (prop index @ seconds)   event=signature@0.5   still=1 (reduced motion)
## live=1 draws every frame, which flying particles need. stats=1 prints what was drawn.
## Clicking pokes a prop. Keys 1 to 9 and 0 fire moments of the match.

const PROPS := 4
const AT := Vector3(1.2, 0.1, 2)
const EVENTS: Dictionary[String, Dictionary] = {
	"turn": {"type": "turn", "mine": true, "amount": 3}, "theirs": {"type": "turn", "amount": 4},
	"cast": {"type": "cast", "colors": ["U", "R"], "mine": true}, "enter": {"type": "enter", "colors": ["R"], "mine": true, "at": AT},
	"signature": {"type": "enter", "colors": ["U", "R"], "mine": true, "at": AT, "id": "storm"},
	"attack": {"type": "attack", "amount": 3, "mine": true}, "impact": {"type": "impact", "amount": 3, "at": AT, "mine": true},
	"heavy": {"type": "impact", "amount": 7, "at": AT}, "death": {"type": "death", "colors": ["B"], "mine": true, "at": AT},
	"life": {"type": "life", "amount": -6, "mine": true, "at": Vector3(0, 0, 6)}, "gain": {"type": "life", "amount": 4, "mine": true, "at": Vector3(0, 0, 6)},
	"sweep": {"type": "sweep"}, "won": {"type": "gameover", "result": 1}, "lost": {"type": "gameover", "result": -1},
}
## Position and target of the camera.
const VIEWS: Dictionary[String, Array] = {
	"table": [Vector3(0, 14.2, 10.6), Vector3(0, 0, 0.9)], "menu": [Vector3(0, 3.2, 15), Vector3(0, 1.6, -6)],
	"corner": [Vector3(4.5, 5.5, 3), Vector3(10, -0.2, -4)], "left": [Vector3(-4.2, 4.6, 5), Vector3(-10, -0.4, -1.4)],
	"right": [Vector3(4.2, 4.6, 5), Vector3(10, -0.4, -1.4)], "back": [Vector3(0, 4.6, 1), Vector3(0, 0, -7.5)],
	"centre": [Vector3(0, 6, 5), Vector3.ZERO], "rim": [Vector3(13, 3, 11), Vector3(7, 0, 4)],
	"home": [Vector3(-6.4, 4.3, 12.2), Vector3(-1.6, 1.5, -1.5)], # The start screen of the game.
}

var _time := 0.0
var _plan: Array[Dictionary] = []
@onready var _stage: Stage = $Stage
@onready var _field: Meridian = $Field

func _ready() -> void:
	_stage.apply_mood(_field.mood)
	_look("table")

func shot_setup(options: Dictionary) -> void:
	(_stage.get("rig") as StageRig).drift = 0.0 if options.has("still0") else 1.0
	_stage.reduced_motion = options.has("still")
	_stage.set_quality(options.get("q", "high"))
	_look(options.get("cam", "table"))
	if options.has("stats"): RenderingServer.frame_post_draw.connect(_print_stats)
	for item: String in str(options.get("poke", "")).split(",", false): _plan.append({"at": _when(item), "do": _poke.bind(item.get_slice("@", 0).to_int())})
	for item: String in str(options.get("event", "")).split(",", false): _plan.append({"at": _when(item), "do": _react.bind(item.get_slice("@", 0))})

func props() -> Array[Node]:
	return _field.find_children("*", "CollisionObject3D", true, false).filter(func(b: Node) -> bool: return b.has_meta(&"label"))

func _look(view: String) -> void:
	if view.begins_with("prop:"):
		var at := (props()[view.get_slice(":", 1).to_int()] as Node3D).global_position
		_stage.fly(at + Vector3(-signf(at.x) * 1.6, 3.4, 4.2), at, 34)
	else: _stage.fly(VIEWS[view][0], VIEWS[view][1], 36)

func _process(delta: float) -> void:
	_time += delta
	for step: Dictionary in _plan.duplicate():
		if step["at"] <= _time:
			_plan.erase(step)
			step["do"].call()

func _unhandled_input(event: InputEvent) -> void:
	var click := event as InputEventMouseButton
	if click and click.pressed and click.button_index == MOUSE_BUTTON_LEFT:
		var camera := _stage.camera
		var ray := PhysicsRayQueryParameters3D.create(camera.project_ray_origin(click.position), camera.project_position(click.position, 200.0), PROPS)
		var found := get_world_3d().direct_space_state.intersect_ray(ray)
		if found: _call_poke(found["collider"], found["position"])
	var key := event as InputEventKey
	if key and key.pressed and not key.echo and key.keycode >= KEY_0 and key.keycode <= KEY_9: _react(EVENTS.keys()[key.keycode - KEY_0])

func _poke(index: int) -> void:
	var body := props()[index] as Node3D
	_call_poke(body, body.global_position)

func _call_poke(body: Node, at: Vector3) -> void:
	(body if body.has_method(&"poke") else body.get_parent()).call(&"poke", at)

func _react(moment: String) -> void: _field.react(StageEvent.make(EVENTS[moment]["type"], EVENTS[moment]))

func _print_stats() -> void:
	var view := get_viewport()
	for kind: Viewport.RenderInfoType in [Viewport.RENDER_INFO_TYPE_VISIBLE, Viewport.RENDER_INFO_TYPE_SHADOW]:
		print("%s: %d draw calls, %d triangles" % ["shadows" if kind else "seen", view.get_render_info(kind, Viewport.RENDER_INFO_DRAW_CALLS_IN_FRAME), view.get_render_info(kind, Viewport.RENDER_INFO_PRIMITIVES_IN_FRAME)])

static func _when(item: String) -> float: return item.get_slice("@", 1).to_float() if item.contains("@") else 0.4
