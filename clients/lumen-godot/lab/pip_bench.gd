# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## Bench of the companions pip and umbra, with the options of the companions lab of the web version:
##   view=close|face|side|back|quarter|table|top  look=x,y,z  mood=menu|...  q=low|high|...  still=1
##   emote=hello  event=impact  poke=3  clip=fidget_1     from 0.5 s on
##   sheet=cheer&n=8&span=2.4    eight copies in one picture, each further in time. Also an event, a clip,
##                               poke3, and all (one per emote) or pokes at the moment `span`
## In the running scene keys 1 to 8 play the emotes and a click pokes.

const EMOTES: Array[String] = ["hello", "cheer", "gasp", "taunt", "sad", "think", "win", "lose"]
const AT := Vector3(-3, 0, 2)
const VIEWS: Dictionary[String, Array] = {
	"close": [Vector3(0, 1.75, 5), Vector3(0, 0.82, 0), 26.0],
	"face": [Vector3(0.3, 1.3, 3), Vector3(0, 0.95, 0), 24.0],
	"side": [Vector3(5, 1.6, 0.4), Vector3(0, 0.82, 0), 26.0],
	"back": [Vector3(-1.5, 1.9, -5), Vector3(0, 0.82, 0), 26.0],
	"quarter": [Vector3(3.1, 2.1, 3.75), Vector3(0, 0.82, 0), 26.0],
	"table": [Vector3(0, 14.2, 10.6), Vector3(0, 0, 0.9), 36.0],
	"top": [Vector3(0, 4.4, 3.3), Vector3(0, 0.7, 0), 26.0],
	"sheet": [Vector3(0, 6, 9.5), Vector3(0, 0.55, 0.1), 28.0],
}

@export var animal: PackedScene

var _cast: Array[Companion] = []
var _options: Dictionary = {}
var _time := 0.0
var _poked := 0
var _played := false

@onready var _stage := Stage.of(self)

func _ready() -> void:
	shot_setup({})

func shot_setup(options: Dictionary) -> void:
	_options = options
	for companion in _cast: companion.free()
	_cast.clear()
	var sheet: String = options.get("sheet", "")
	var  count := int(options.get("n", 8)) if sheet else 1
	(_stage.get("rig") as StageRig).drift = 0.0
	_stage.reduced_motion = options.has("still")
	_stage.set_quality(options.get("q", "high"))
	_stage.apply_mood(load("res://stage/moods/%s.tres" % options.get("mood", "menu")) as Mood)
	var row := ceili(count / 2.0) if sheet else 1
	for i in count:
		var companion := animal.instantiate() as Companion
		add_child(companion)
		_cast.append(companion)
		companion.position = Vector3((i % row - (row - 1) / 2.0) * 1.75, 0, (-1.6 if i < row else 1.6) if sheet else 0.0)
		if options.has("look"):
			var look: PackedFloat64Array = (options.look as String).split_floats(",")
			companion.look_toward(Vector3(look[0], look[1], look[2]))
	var view: String = options.get("view", "sheet" if sheet else "close")
	if view == "table":
		_cast[0].position = Vector3(-8.9, 0, 3.4)
		_cast[0].rotation.y = 0.5
	var pose := VIEWS[view]
	_stage.fly(pose[0], pose[1], pose[2])
	if sheet: _film(sheet, float(options.get("span", 0.9 if sheet in ["all", "pokes"] else 2.4)))

## Copies are started one after the other: a filmstrip in one picture.
func _film(sheet: String, span: float) -> void:
	for i in _cast.size():
		var companion := _cast[i]
		var  end := span if sheet in ["all", "pokes"] else (i + 0.6) * span / _cast.size()
		if sheet == "all": companion.emote(EMOTES[i % 8])
		elif sheet == "pokes": for k in i % 4 + 1: companion.poke()
		else: play(companion, sheet)
		var skeleton := companion.find_children("*", "Skeleton3D")[0] as Skeleton3D
		var t := 0.0
		while t < end:
			companion._process(1.0 / 60.0)
			skeleton.notification(Skeleton3D.NOTIFICATION_UPDATE_SKELETON)
			t += 1.0 / 60.0

func _process(delta: float) -> void:
	_time += delta
	if _options.has("sheet"): return
	if _time >= 0.5 and not _played:
		_played = true
		for what: String in ["emote", "event", "clip"]: if _options.has(what): play(_cast[0], _options[what])
	if _poked < int(_options.get("poke", 0)) and _time >= 0.5 + _poked * 0.3:
		_poked += 1
		_cast[0].poke()

func _unhandled_key_input(event: InputEvent) -> void:
	var key := event as InputEventKey
	if key.pressed and not key.echo and key.keycode >= KEY_1 and key.keycode <= KEY_8: _cast[0].emote(EMOTES[key.keycode - KEY_1])

func _unhandled_input(event: InputEvent) -> void:
	var click := event as InputEventMouseButton
	if click == null or not click.pressed: return
	var from := _stage.camera.project_ray_origin(click.position)
	var ray := PhysicsRayQueryParameters3D.create(from, from + _stage.camera.project_ray_normal(click.position) * 100.0, 4)
	var hit := get_world_3d().direct_space_state.intersect_ray(ray)
	if hit: ((hit.collider as Node).get_parent() as Companion).poke(hit.position)

## An emote, an event of the match or a clip.
static func play(companion: Companion, what: String) -> void:
	if what.begins_with("poke") and what.substr(4).is_valid_int(): for i in int(what.substr(4)): companion.poke()
	elif what in EMOTES: companion.emote(what)
	elif events().has(what): companion.react(events()[what])
	else: companion.call(&"perform", what)

static func events() -> Dictionary[String, StageEvent]:
	return {
		"turn": _event("turn", true), "cast": _event("cast", true), "enter": _event("enter", true),
		"signature": _event("enter", true, {"id": "titan"}), "attack": _event("attack", true, {"amount": 2}),
		"defend": _event("attack", false, {"amount": 2}), "impact": _event("impact", false, {"amount": 4}),
		"blow": _event("impact", false, {"amount": 7}), "death": _event("death", true), "kill": _event("death", false),
		"hurt": _event("life", true, {"amount": -3}), "wound": _event("life", true, {"amount": -6}),
		"heal": _event("life", true, {"amount": 3}), "feast": _event("life", true, {"amount": 5}),
		"strike": _event("life", false, {"amount": -5}), "sweep": _event("sweep", false),
		"victory": _event("gameover", true, {"result": 1}), "defeat": _event("gameover", true, {"result": -1}), "draw": _event("gameover", true),
	}

static func _event(type: String, mine: bool, values := {}) -> StageEvent:
	return StageEvent.make(type, values.merged({"mine": mine, "at": AT}))
