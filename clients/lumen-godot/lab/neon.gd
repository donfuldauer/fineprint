# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## Bench of the neon battlefield on the real stage. The options are those of neon.lab.ts of the web version:
##   tools/shot.sh res://lab/neon.tscn out.png 0.5,1.2 "cam=table&q=high" 960x540
## cam=table|menu|corner|left|right|back|centre|rim|prop:<index>
## poke=0@0.5,3@1 (props in the order of the web version)   event=signature@0.5
## q=low|medium|high|ultra  still=1 reduced motion  nobloom=1  cards=1  drift=1  stats=1
## sprays=1 draws the frames before a picture tiny, so that particles fly.
## Clicking a prop pokes it. Keys 1 to 9 and 0 fire moments of the match.

const MOMENTS: Dictionary[String, Dictionary] = {
	"turn": {"type": "turn", "mine": true, "amount": 3}, "theirs": {"type": "turn", "amount": 4},
	"cast": {"type": "cast", "colors": ["U", "R"], "mine": true}, "enter": {"type": "enter", "colors": ["R"], "mine": true, "at": Vector3(1.2, 0.1, 2)},
	"signature": {"type": "enter", "colors": ["U", "R"], "mine": true, "at": Vector3(1.2, 0.1, 2), "id": "storm"},
	"attack": {"type": "attack", "amount": 3, "mine": true}, "impact": {"type": "impact", "amount": 3, "at": Vector3(1.2, 0.1, 2), "mine": true},
	"heavy": {"type": "impact", "amount": 7, "at": Vector3(1.2, 0.1, 2)}, "death": {"type": "death", "colors": ["B"], "mine": true, "at": Vector3(1.2, 0.1, 2)},
	"life": {"type": "life", "amount": -6, "mine": true, "at": Vector3(0, 0, 6)}, "gain": {"type": "life", "amount": 4, "mine": true, "at": Vector3(0, 0, 6)},
	"sweep": {"type": "sweep"}, "won": {"type": "gameover", "result": 1}, "lost": {"type": "gameover", "result": -1},
}
const VIEWS: Dictionary[String, Array] = {
	"table": [Vector3(0, 14.2, 10.6), Vector3(0, 0, 0.9)], "menu": [Vector3(0, 3.2, 15), Vector3(0, 1.6, -6)],
	"corner": [Vector3(4.5, 5.5, 3), Vector3(10, -0.2, -4)], "left": [Vector3(-4.2, 4.6, 5), Vector3(-10, -0.4, -1.4)],
	"right": [Vector3(4.2, 4.6, 5), Vector3(10, -0.4, -1.4)], "back": [Vector3(0, 4.6, 1), Vector3(0, 0, -7.5)],
	"centre": [Vector3(0, 6, 5), Vector3.ZERO], "rim": [Vector3(13, 3, 11), Vector3(7, 0, 4)],
}

var _time := 0.0
var _sprays := false
var _plan: Array[Dictionary] = []
@onready var _stage: Stage = $Stage
@onready var _place: Battlefield = $Neon

func _ready() -> void: _stage.apply_mood(_place.mood)

func shot_setup(options: Dictionary) -> void:
	(_stage.get("rig") as StageRig).drift = 1.0 if options.has("drift") else 0.0
	_stage.reduced_motion = options.has("still")
	_stage.set_quality(options.get("q", "high"))
	_sprays = options.has("sprays")
	if options.has("nobloom"): (_stage.get("post") as StagePost).bloom = false
	var cam: String = options.get("cam", "table")
	if cam.begins_with("prop:"):
		var p := (props()[cam.get_slice(":", 1).to_int()] as Node3D).global_position
		_stage.fly(p + Vector3(-signf(p.x) * 1.6, 3.4, 4.2), p, 34)
	else:
		var view: Array = VIEWS[cam]
		_stage.fly(view[0], view[1], 36)
	if options.has("cards"): _lay_cards()

	if options.has("stats"): RenderingServer.frame_post_draw.connect(_print_stats)
	for item: String in str(options.get("poke", "")).split(",", false): _plan.append({"at": _when(item), "do": poke.bind(item.get_slice("@", 0).to_int())})
	for item: String in str(options.get("event", "")).split(",", false): _plan.append({"at": _when(item), "do": fire.bind(item.get_slice("@", 0))})

func props() -> Array[Node]:
	return _place.find_children("*", "CollisionObject3D", true, false).filter(func(body: Node) -> bool: return body.has_meta(&"label"))

func poke(index: int) -> void:
	var body := props()[index] as Node3D
	body.get_parent().call(&"poke", body.global_position)

func fire(moment: String) -> void: _place.react(StageEvent.make(MOMENTS[moment]["type"], MOMENTS[moment]))

func _process(delta: float) -> void:
	_time += delta
	if _sprays:
		var skipped := not RenderingServer.render_loop_enabled
		_stage.set("max_pixel_ratio", 0.06 if skipped else 8.0)
		_stage.call(&"_fit")
		RenderingServer.render_loop_enabled = true
	for step: Dictionary in _plan.duplicate():
		if step["at"] > _time: continue
		_plan.erase(step)
		(step["do"] as Callable).call()

func _unhandled_input(event: InputEvent) -> void:
	var click := event as InputEventMouseButton
	if click and click.pressed and click.button_index == MOUSE_BUTTON_LEFT:
		var ray := PhysicsRayQueryParameters3D.create(_stage.camera.project_ray_origin(click.position), _stage.camera.project_position(click.position, 200.0), 4)
		var found := get_world_3d().direct_space_state.intersect_ray(ray)
		if found: (found["collider"] as Node).get_parent().call(&"poke", found["position"])
	var key := event as InputEventKey
	if key and key.pressed and not key.echo and key.keycode >= KEY_0 and key.keycode <= KEY_9: fire(MOMENTS.keys()[key.keycode - KEY_0])

func _print_stats() -> void:
	for kind: Viewport.RenderInfoType in [Viewport.RENDER_INFO_TYPE_VISIBLE, Viewport.RENDER_INFO_TYPE_SHADOW]:
		print("%s: %d draw calls, %d triangles" % ["seen" if kind == Viewport.RENDER_INFO_TYPE_VISIBLE else "shadows",
			get_viewport().get_render_info(kind, Viewport.RENDER_INFO_DRAW_CALLS_IN_FRAME), get_viewport().get_render_info(kind, Viewport.RENDER_INFO_PRIMITIVES_IN_FRAME)])

## Plain cards on the rows, to judge how readable the table is.
func _lay_cards() -> void:
	const TINTS: Array[Color] = [Color("8a4a3a"), Color("3a5a8a"), Color("6a5a8a"), Color("4a7a5a"), Color("a08a5a")]
	for row: Vector2 in [Vector2(4.3, 6), Vector2(2, 5), Vector2(-1.7, 4), Vector2(-3.9, 5)]:
		for i in int(row.y):
			var card := MeshInstance3D.new()
			card.mesh = BoxMesh.new()
			(card.mesh as BoxMesh).size = Vector3(1, 0.04, 1)
			var paint := StandardMaterial3D.new()
			paint.albedo_color = TINTS[(i + int(row.y)) % 5]
			paint.roughness = 0.5
			card.material_override = paint
			card.position = Vector3((i - (row.y - 1.0) / 2.0) * 1.35, 0.08, row.x)
			add_child(card)

static func _when(item: String) -> float: return item.get_slice("@", 1).to_float() if item.contains("@") else 0.4
