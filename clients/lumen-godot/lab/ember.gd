# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## Bench for a companion on the real stage, with the options of the web version's companions.lab.ts.
##   tools/shot.sh res://lab/ember.tscn out.png 0.9 "emote=hello&look=0,1.5,5&live=1" 640x640
##   view=close|face|side|back|quarter|table|menu|top   emote=<kind>   poke=<n>   event=<name>   clip=<name>
##   look=x,y,z   q=low|medium|high|ultra   mood=<id>   still=1   live=1 for particles
##   sheet=<emote, event, clip or poke3>&span=2.4&n=8   copies further and further in time
## Without a camera run: keys 1 to 8 play emotes, 9 and 0 step through the events, a click pokes.

const EMOTES: Array[String] = ["hello", "cheer", "gasp", "taunt", "sad", "think", "win", "lose"]
const AT := Vector3(-3, 0, 2)
const EVENTS: Dictionary[String, Dictionary] = {
	"turn": {"mine": true, "amount": 1}, "cast": {"mine": true}, "enter": {"mine": true, "at": AT}, "signature": {"type": "enter", "mine": true, "at": AT, "id": "titan"},
	"attack": {"mine": true, "amount": 2}, "defend": {"type": "attack", "amount": 2}, "impact": {"amount": 4, "at": AT}, "death": {"mine": true, "at": AT},
	"hurt": {"type": "life", "mine": true, "amount": -3, "at": AT}, "heal": {"type": "life", "mine": true, "amount": 3, "at": AT}, "sweep": {"at": AT},
	"won": {"type": "gameover", "result": 1}, "lost": {"type": "gameover", "result": -1},
}
const VIEWS: Dictionary[String, Array] = {
	"close": [Vector3(0, 1.75, 5), Vector3(0, 0.82, 0), 26.0], "face": [Vector3(0.3, 1.3, 3), Vector3(0, 0.95, 0), 24.0],
	"side": [Vector3(5, 1.6, 0.4), Vector3(0, 0.82, 0), 26.0], "back": [Vector3(-1.5, 1.9, -5), Vector3(0, 0.82, 0), 26.0],
	"quarter": [Vector3(3.1, 2.1, 3.75), Vector3(0, 0.82, 0), 26.0], "table": [Vector3(0, 14.2, 10.6), Vector3(0, 0, 0.9), 36.0],
	"menu": [Vector3(0, 3.2, 15), Vector3(0, 1.6, -6), 36.0], "top": [Vector3(0, 4.4, 3.3), Vector3(0, 0.7, 0), 26.0], "sheet": [Vector3(0, 6, 9.5), Vector3(0, 0.55, 0.1), 28.0],
}

@export var companion: PackedScene

var _cast: Array[Pet] = []
var _time := 0.0
var _plan: Array[Dictionary] = []
var _event := 0
@onready var _stage := Stage.of(self)

func _ready() -> void:
	(_stage.get("rig") as StageRig).drift = 0.0
	_add()
	_look_from("close")

func shot_setup(options: Dictionary) -> void:
	_stage.reduced_motion = options.has("still")
	_stage.set_quality(options.get("q", "high"))
	if options.has("mood"): _stage.apply_mood(load("res://stage/moods/%s.tres" % options.mood) as Mood)
	_look_from(options.get("view", "sheet" if options.has("sheet") else "close"))
	if options.has("sheet"): _sheet(options.sheet, int(options.get("n", "8")), float(options.get("span", "2.4")))
	if options.get("view") == "table":
		_cast[0].position = Vector3(-8.9, 0, 3.4)
		_cast[0].rotation.y = 0.5
	if options.has("look"):
		var v := (options.look as String).split_floats(",")
		for pet in _cast: pet.look_toward(Vector3(v[0], v[1], v[2]))
	for key: String in ["emote", "event", "clip"]:
		if options.has(key): _plan.append({"at": 0.5, "do": _act.bind(_cast[0], options[key])})
	for i in int(options.get("poke", "0")): _plan.append({"at": 0.5 + i * 0.3, "do": _cast[0].poke})

func _process(delta: float) -> void:
	_time += delta
	# The clock of the web lab calls this before the step that reaches the time.
	for step: Dictionary in _plan.duplicate():
		if step.at <= _time - delta + 1e-4:
			_plan.erase(step)
			(step.do as Callable).call()

func _add() -> Pet:
	var pet := companion.instantiate() as Pet
	add_child(pet)
	_cast.append(pet)
	return pet

func _act(pet: Pet, what: String) -> void:
	if what in EMOTES: pet.emote(what)
	elif EVENTS.has(what): pet.react(_moment(what))
	elif what.begins_with("poke"): for i in maxi(1, int(what.right(-4))): pet.poke()
	else: pet.call(&"_play", StringName(what))

func _moment(what: String) -> StageEvent: return StageEvent.make(EVENTS[what].get("type", what), EVENTS[what])

func _look_from(view: String) -> void:
	var pose := VIEWS[view]
	_stage.fly(pose[0], pose[1], pose[2])

func _sheet(what: String, copies: int, span: float) -> void:
	while _cast.size() < copies: _add()
	var row := ceili(copies / 2.0)
	for i in copies:
		_cast[i].position = Vector3((i % row - (row - 1) / 2.0) * 1.75, 0, -1.6 if i < row else 1.6)
		# Copies that shall be further in time start earlier. Take the picture at `span`.
		# The web lab's picture is three frames further.
		_plan.append({"at": span - (i + 0.6) * span / copies - 0.05, "do": _act.bind(_cast[i], what)})

func _unhandled_input(event: InputEvent) -> void:
	var click := event as InputEventMouseButton
	if click and click.pressed and click.button_index == MOUSE_BUTTON_LEFT:
		var from := _stage.camera.project_ray_origin(click.position)
		var hit := get_world_3d().direct_space_state.intersect_ray(PhysicsRayQueryParameters3D.create(from, _stage.camera.project_position(click.position, 100.0), 4))
		if hit: (hit.collider as PetBody).poke(hit.position)
	var key := event as InputEventKey
	if key and key.pressed and not key.echo:
		if key.keycode >= KEY_1 and key.keycode <= KEY_8: _cast[0].emote(EMOTES[key.keycode - KEY_1])
		elif key.keycode == KEY_9 or key.keycode == KEY_0:
			_event = posmod(_event + (1 if key.keycode == KEY_0 else -1), EVENTS.size())
			_cast[0].react(_moment(EVENTS.keys()[_event]))
