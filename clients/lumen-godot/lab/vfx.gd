# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## Bench for the effects. Options, as in the web version:
##   id=burst&kind=  impact&power=  bolt&c=R  arrive&c=G[&big][&far]  signature&sig=titan[&theirs]
##   sweep&sweep=bell  destroy&c=B  banish  mana  numbers  arrows[&release=]  victory&won=1|0|draw
##   shock&r=  idle      x= z= target   still  reduced motion   tier=low   bare  without a stage
##   free=0.6  frees the card in the middle   loop=4  plays again
## Without options, keys 1 to 9 play the signatures and sweeps.

const FACES: Dictionary[String, Array] = {
	"titan": ["ixaru", "WG"], "spectral": ["countess_orsolya", "WB"], "storm": ["kaida_nine", "UR"], "eclipse": ["nyxaltis", "UB"], "grand": ["vinebound_colossus", "G"],
	"W": ["candlelit_sentry", "W"], "U": ["holo_courier", "U"], "B": ["sanguine_courtier", "B"], "R": ["skyrail_enforcer", "R"], "G": ["vinebound_colossus", "G"], "C": ["facet_golem", ""],
}
const KINDS: PackedStringArray = ["spark", "ember", "petal", "shard", "smoke", "dust", "holy", "toxic", "frost", "arcane", "blood", "leaf", "coin", "confetti"]
const KEYS: PackedStringArray = ["titan", "spectral", "storm", "eclipse", "grand", "bell", "storm", "horizon", "wall"]

@export var vfx: Vfx
@export var stage: Stage
@export var card_scene: PackedScene

var _options := {}
var _time := 0.0
var _next := 0.1
var _card: CardNode
var _arrows: Array[Node3D] = []

func shot_setup(options: Dictionary) -> void:
	_options = options
	# tools/shot.gd takes each picture one step late.
	_time = -1.0 / 60.0
	stage.reduced_motion = "still" in options
	stage.tier = options.get("tier", "high")
	stage.particles = {"low": 0.35, "medium": 0.7, "ultra": 1.4}.get(stage.tier, 1.0)
	if "bare" in options: stage.remove_from_group(&"stage")
	if _id() in ["arrive", "signature", "destroy", "banish", "idle"]:
		_card = _lay(_place())
		if _id() == "signature" or "far" in options: _card.position = _place() + Vector3(1.5, 1.91, 2.5)
func _ready() -> void:
	if get_tree().current_scene == self: shot_setup({"id": "none"})
func _unhandled_key_input(event: InputEvent) -> void:
	var key := event as InputEventKey
	if not key.pressed or key.echo or key.keycode < KEY_1 or key.keycode > KEY_9: return
	var i := key.keycode - KEY_1
	if is_instance_valid(_card): _card.queue_free()
	shot_setup({"id": "signature", "sig": KEYS[i]} if i < 5 else {"id": "sweep", "sweep": KEYS[i]})
	_next = _time
func _id() -> String: return _options.get("id", "signature")
func _number(key: String, usual: float) -> float: return str(_options[key]).to_float() if key in _options else usual
func _place() -> Vector3:
	return Vector3(_number("x", 0.0), 0.09, -1.9 if "theirs" in _options else _number("z", 2.0))
func _colors() -> PackedStringArray:
	var c: String = _options.get("c", "G")
	return PackedStringArray() if c == "C" else c.split("")
func _lay(at: Vector3) -> CardNode:
	var card := card_scene.instantiate() as CardNode
	var face := CardFace.new()
	var look: Array = FACES.get(_options.get("sig", "titan"), FACES["grand"]) if _id() == "signature" else FACES[_options.get("c", "G")[0]]
	face.art = look[0]
	face.colors = look[1].split("", false)
	add_child(card)
	card.set_face(face)
	card.position = at
	card.rotation.x = -PI / 2.0
	return card
func _process(dt: float) -> void:
	if _time >= _next and _options:
		_next = _time + _number("loop", INF)
		_play()
	if "free" in _options and _time >= _number("free", 0.0) and is_instance_valid(_card): _card.free()
	if "release" in _options and _time > _number("release", 1.0):
		for one in _arrows: one.call(&"release")
		_arrows.clear()
	_time += dt
	_keep_drawing()
## Particles live on the graphics card, so every frame has to be drawn. tools/shot.gd draws only those
## before a picture: draw the others too, but small.
func _keep_drawing() -> void:
	get_viewport().scaling_3d_scale = 1.0 if RenderingServer.render_loop_enabled else 0.25
	RenderingServer.render_loop_enabled = true
func _note(what: String) -> void: print("%s settled at %.2f" % [what, _time])
func _play() -> void:
	var id := _id()
	var at := _place()
	var power := _number("power", 0.0)
	match id:
		"burst":
			var kinds: PackedStringArray = _options["kind"].split(",") if "kind" in _options else KINDS
			for i in kinds.size():
				vfx.burst(kinds[i], at if kinds.size() < 2 else Vector3((i % 5 - 2) * 3.2, 0.3, i / 5 * 3.4 - 3.0), {"power": power if power else 1.0})
		"impact": vfx.impact(Vector3(0.0, 0.2, 0.0), Vector3(0.3, 0.0, -1.0), power if power else 5.0)
		"bolt": await vfx.bolt(Vector3(-5.0, 0.2, 3.6), Vector3(3.3, 0.2, -1.9), {"colors": _colors(), "power": power if power else 3.0})
		"arrive": await vfx.arrive(_card, at, _colors(), "big" in _options)
		"signature": await vfx.signature(_options.get("sig", "titan"), _card, at, "theirs" not in _options)
		"sweep": await vfx.sweep(_options.get("sweep", ""), Vector3.ZERO)
		"destroy": await vfx.destroy(_card, _colors())
		"banish": await vfx.banish(_card)
		"mana":
			for i in 6: vfx.mana(Vector3(i * 1.6 - 4.0, 0.1, 4.6), Vector3(0.0, 0.6, 1.0), "WUBRGC"[i])
		"numbers":
			vfx.number(Vector3(-3.9, 0.3, -1.9), "-3", "damage")
			vfx.number(Vector3(0.0, 0.3, 0.0), "-12", "damage")
			vfx.number(Vector3(3.9, 0.3, 2.0), "+4", "heal")
			vfx.number(Vector3(-3.9, 0.3, 2.0), "+3/+3", "buff")
			vfx.number(Vector3(3.9, 0.3, -1.9), "Countered", "neutral")
		"arrows":
			_point("target", Vector3(-3.9, 0.2, 2.0), Vector3(-3.3, 0.2, -1.9))
			_point("attack", Vector3(-1.3, 0.2, 2.0), Vector3(-1.1, 0.2, -1.9))
			_point("block", Vector3(1.3, 0.2, 2.0), Vector3(3.3, 0.2, -1.9))
			_point("stack", Vector3(8.0, 0.2, -3.0), Vector3(3.9, 0.2, 2.0))
		"victory": vfx.victory({"0": -1, "draw": 0}.get(_options.get("won", "1"), 1))
		"shock": vfx.shockwave(Vector3.ZERO, {"radius": _number("r", 5.0)})
	_note(id)
	if is_instance_valid(_card): print("card ", _card.transform)
func _point(style: String, from: Vector3, to: Vector3) -> void:
	var one := vfx.arrow(style)
	one.call(&"set_ends", from, to)
	_arrows.append(one)
