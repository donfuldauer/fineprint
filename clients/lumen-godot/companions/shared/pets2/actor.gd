# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Companion
## What pip and umbra share. Performances are clips of the AnimationPlayer: every emote by its name,
## fidget_1.., poke_1.. and the small answers to the match. The AnimationTree adds them to the pose
## at rest, so one can fade out while the next begins. On top of them this script directs gaze, blinks,
## breath, flinches and mood, which reach the bones through a LiveLayer and the face through its shader.
##
## Clips call `cue` from their method track: voice.*, sign.*, burst, land, tear, and the
## effects of each animal, which are the children of `motes`.

const Acting := preload("res://companions/shared/pets2/acting.gd")
const LiveLayer := preload("res://companions/shared/pets2/live_layer.gd")
const Whip := preload("res://companions/shared/pets2/whip.gd")
const SLOTS := 3
const MAX_STEP := 0.05
const LUMA := Vector3(0.3, 0.59, 0.11)

@export_group("Temper")
## Pitch of the voice.
@export var pitch := 1.0
@export var glow := Color(1, 1, 1)
@export var glow_amount := 0.1
## Seconds between fidgets.
@export var patience := 6.0
## Radians per second.
@export var breath := 1.6
@export var fidgets: Array[StringName] = [&"fidget_1", &"fidget_2", &"fidget_3"]
## Answers to one, two, three ... quick pokes. The last one plays out before the next poke counts.
@export var pokes: Array[StringName] = [&"poke_1", &"poke_2", &"poke_3", &"poke_4"]
@export_group("Gaze")
## How far the pupils and the head travel.
@export var eye_reach := Vector2(0.3, 0.26)
@export var head_reach := Vector2(0.95, 0.5)
@export var head_height := 0.9
## Height at which the body floats.
@export var hover := 0.0
@export_group("Parts")
@export var tree: AnimationTree
@export var acting: Acting
@export var layer: LiveLayer
## Everything whose shader shows the mood.
@export var skins: Array[GeometryInstance3D] = []
@export var eyes: GeometryInstance3D
@export var ground: GeometryInstance3D
@export var motes: Node3D
## Where tears come from.
@export var face: Node3D

static var _born := 0

var time := 0.0

var _rand := RandomNumberGenerator.new()
var _player: AnimationPlayer
var _shots: AnimationNodeBlendTree
var _slot := 0
var _act := &""
var _kind := &""
var _act_time := 0.0
var _act_seconds := 0.0
var _goal := Vector3.INF
var _glance := Vector3.INF
var _glance_until := 0.0
var _wander := Vector2.INF
var _next_wander := 0.0
var _head := Vector2.ZERO
var _eye := Vector2.ZERO
var _next_blink := 0.0
var _blink := 9.0
var _next_fidget := 0.0
var _pokes := 0
var _last_poke := -9.0
var _spoke := -9.0
## -1 dejected .. 1 elated. Fades over a minute.
var _spirits := 0.0
var _flinch_x := Whip.new(1, 220, 15)
var _flinch_z := Whip.new(1, 220, 15)
var _flinch_squash := Whip.new(1, 320, 14)
var _next_look_at_light := 0.0
var _later: Array[Dictionary] = []

func _ready() -> void:
	_born += 1
	_rand.seed = hash(name) + 977 * _born
	_next_blink = 0.8 + _rand.randf() * 2.5
	_next_fidget = 3.0 + _rand.randf() * patience
	_player = tree.get_node(tree.anim_player) as AnimationPlayer
	_rest_on_neutral()
	# Each companion chooses its own clips.
	tree.tree_root = tree.tree_root.duplicate(true)
	_shots = tree.tree_root as AnimationNodeBlendTree
	_process(0.0)

## The tree adds a clip as its difference to the bones at rest. The model rests with straight limbs,
## and the clips are made from the relaxed pose of RESET, so that becomes the rest.
func _rest_on_neutral() -> void:
	var skeleton := layer.get_skeleton()
	var neutral := _player.get_animation(&"RESET")
	for bone in skeleton.get_bone_count():
		var path := NodePath("Model/Skeleton3D:" + skeleton.get_bone_name(bone))
		var turn := Basis(neutral.rotation_track_interpolate(neutral.find_track(path, Animation.TYPE_ROTATION_3D), 0.0))
		var size := neutral.scale_track_interpolate(neutral.find_track(path, Animation.TYPE_SCALE_3D), 0.0)
		var place := neutral.position_track_interpolate(neutral.find_track(path, Animation.TYPE_POSITION_3D), 0.0)
		skeleton.set_bone_rest(bone, Transform3D(turn.scaled_local(size), place))

func emote(kind: String) -> void:
	if not _player.has_animation(kind): return push_warning("No emote " + kind)
	_play(kind, kind)
	if kind in ["win", "cheer"]: _spirits = maxf(_spirits, 0.6)
	if kind == "lose": _spirits = -1.0

func poke(_point := Vector3.ZERO) -> void:
	_pokes = _pokes + 1 if time - _last_poke < 2.6 else 1
	_last_poke = time
	_flinch_squash.push(3.2)
	_flinch_x.push((_rand.randf() - 0.5) * 1.6)
	if pokes.is_empty() or (_kind == &"finale" and _act_time < _act_seconds * 0.85): return
	var i := mini(_pokes, pokes.size()) - 1
	var last := i == pokes.size() - 1
	_play(pokes[i], &"finale" if last else &"poke")
	if last: _pokes = 0

func look_toward(target: Vector3) -> void: _goal = target
func look_around() -> void: _goal = Vector3.INF

func react(event: StageEvent) -> void:
	# Events speak for the player at the bottom. Across the table their joy is my sorrow.
	var across := global_position.z < -0.5
	var mine := event.mine != across
	var calm := _act == &"" or _kind == &"fidget" or _act_time >= _act_seconds * 0.7
	match event.type:
		"turn":
			if mine and calm: _play(&"turn")
		"cast": _look(Vector3(0.0, 1.2, -2.0 if across else 2.0), 0.9)
		"enter":
			_look(event.at, 1.3)
			if event.id != "": _after(0.9, emote.bind("cheer" if mine else "gasp"))
			elif mine and calm and _rand.randf() < 0.45: _play(&"nod")
		"attack":
			_look(Vector3(0.0, 0.3, 0.0), 1.2)
			if calm: _play(&"charge" if mine else &"brace")
		"impact":
			_look(event.at, 0.8)
			var near := 1.0 / (1.0 + global_position.distance_to(event.at) * 0.12)
			_recoil(event.at, clampf(event.amount / 5.0, 0.25, 1.5) * near)
			if event.amount >= 5 and calm: emote("cheer" if mine else "gasp")
		"death":
			_look(event.at, 1.0)
			_cheer_up(-0.22 if mine else 0.12)
			if calm: _play(&"wince" if mine else &"smirk")
		"life": _life(event, mine, calm)
		"sweep":
			_look(event.at, 1.6)
			_play(&"duck")
			_recoil(event.at, 1.4)
		"gameover":
			emote("think" if event.result == 0 else ("win" if (event.result > 0) != across else "lose"))

func _life(event: StageEvent, mine: bool, calm: bool) -> void:
	var change := event.amount
	if not mine:
		if change <= -4 and calm: emote("cheer")
		elif change < 0 and calm: _play(&"smirk")
	elif change < 0:
		_cheer_up(change * 0.09)
		_recoil(event.at, clampf(-change / 4.0, 0.4, 1.4))
		if change <= -5: emote("sad")
		elif calm: _play(&"wince")
	elif change > 0:
		_cheer_up(change * 0.08)
		if calm: _play(&"cheer" if change >= 4 else &"glad")

## Plays a clip by name, for benches and tests too.
func perform(clip: StringName) -> void: _play(clip)

func _play(clip: StringName, kind := &"") -> void:
	for i in SLOTS:
		# One that was asked for a moment ago has not begun yet and never will.
		var begun: bool = tree.get("parameters/Act%d/active" % i)
		tree.set("parameters/Act%d/request" % i, AnimationNodeOneShot.ONE_SHOT_REQUEST_FADE_OUT if begun else AnimationNodeOneShot.ONE_SHOT_REQUEST_ABORT)
	_slot = (_slot + 1) % SLOTS
	(_shots.get_node("Clip%d" % _slot) as AnimationNodeAnimation).animation = clip
	tree.set("parameters/Act%d/request" % _slot, AnimationNodeOneShot.ONE_SHOT_REQUEST_FIRE)
	var animation := _player.get_animation(clip)
	_act = clip
	_kind = kind if kind else clip
	_act_time = 0.0
	_act_seconds = animation.get_marker_time(&"end") if animation.has_marker(&"end") else animation.length
	_next_fidget = time + _act_seconds + patience * (0.7 + _rand.randf() * 0.8)

func _process(delta: float) -> void:
	# Own clock: a companion that is loaded late still starts at the beginning. Springs can't take long frames.
	delta = minf(delta, MAX_STEP)
	time += delta
	for job in _later.duplicate():
		if job["at"] <= time:
			_later.erase(job)
			(job["run"] as Callable).call()
	if _act == &"":
		if time > _next_fidget and fidgets: _play(fidgets[_rand.randi() % fidgets.size()], &"fidget")
	else:
		_act_time += delta
		if _act_time >= _act_seconds: _act = &""
		if _act == &"": _kind = &""
	tree.advance(delta)
	_live(delta)

func _live(delta: float) -> void:
	var stage := Stage.of(self)
	_spirits = _damp(_spirits, 0.0, 0.035, delta)
	var down := maxf(0.0, -_spirits)
	var  high := maxf(0.0, _spirits)
	_gaze(delta, stage.camera if stage else null)
	var x := _flinch_x.step(0.0, delta)
	var z := _flinch_z.step(0.0, delta)
	var  squash := clampf(_flinch_squash.step(0.0, delta), -0.4, 0.8)

	# Breath: the chest leads, the head follows. Mood shows in ears, lids and light.
	layer.clock = time
	layer.still = stage != null and stage.reduced_motion
	layer.shift = Vector2(x, z) * 0.12
	layer.squash = -sin(time * breath) * 0.016 + squash * 0.28
	layer.lean = z * 0.2
	layer.sway = sin(time * 0.63) * 0.014 - x * 0.2
	layer.nod = sin(time * breath - 0.7) * 0.018 + down * 0.1 - _head.y
	layer.tilt = sin(time * 0.47 + 1.0) * 0.022 + _head.x * 0.1
	layer.turn = _head.x
	layer.ears = high * 0.25 - down * 0.75
	layer.wag = high * 0.4
	layer.get_skeleton().advance(delta)

	var lid := acting.lid + down * 0.24
	lid = maxf(lid, lerpf(lid, 1.0, _blinking(delta, lid)))
	eyes.set_instance_shader_parameter(&"look", Vector2(clampf(acting.eye_x + _eye.x, -0.36, 0.36), clampf(acting.eye_y + _eye.y, -0.34, 0.34)))
	eyes.set_instance_shader_parameter(&"lids", Vector4(clampf(lid, -0.3, 1.0), clampf(acting.low, -0.2, 1.0), clampf(acting.anger - down * 0.5, -1.2, 1.2), clampf(acting.happy, 0.0, 1.0)))
	eyes.set_instance_shader_parameter(&"pupil", acting.pupil)
	var power := clampf(acting.glow - down * 0.45 + high * 0.2, -1.0, 1.6)
	var mouth := Vector2(clampf(acting.smile + 0.35 + _spirits * 0.5, -1.2, 1.2), clampf(acting.open, 0.0, 1.1))
	for skin in skins:
		skin.set_instance_shader_parameter(&"clock", time)
		skin.set_instance_shader_parameter(&"power", power)
		skin.set_instance_shader_parameter(&"mouth_shape", mouth)
	if time >= _next_look_at_light:
		_next_look_at_light = time + 1.0
		_match_place(stage)

	var low := layer.still
	var at := Vector3((acting.x + layer.shift.x) * (0.3 if low else 1.0), acting.y * (0.25 if low else 1.0), acting.z + layer.shift.y)
	_ground(maxf(0.0, at.y) + _hover(), power)
	ground.position = Vector3(at.x, ground.position.y, at.z)
	_shed(power, minf(1.0, stage.particles + 0.2) if stage else 1.0)

## Steady trickles of specks depend on how the animal feels. `share` is what the quality tier allows.
func _shed(_power: float, _share: float) -> void: pass
func _hover() -> float: return hover

## Contact shadow and spill light. Height softens the shadow.
func _ground(height: float, power: float) -> void:
	var amount := glow_amount * (1.0 + 0.5 * power) * (1.0 + 0.06 * sin(time * 9.0) + 0.05 * sin(time * 23.0))
	ground.set_instance_shader_parameter(&"glow", Vector3(glow.r, glow.g, glow.b) * amount)
	ground.set_instance_shader_parameter(&"dark", minf(0.85, 0.66 / (1.0 + height * 1.4)))
	ground.set_instance_shader_parameter(&"core", 0.3 + height * 0.06)

## Light of the surroundings, so that a companion never looks pasted in.
func _match_place(stage: Stage) -> void:
	var mood: Mood = stage.get(&"mood") if stage else null
	if mood == null: return
	var sky := Vector3(mood.fill_sky.r, mood.fill_sky.g, mood.fill_sky.b)
	var  low := Vector3(mood.fill_ground.r, mood.fill_ground.g, mood.fill_ground.b)
	var bright := sky.dot(LUMA) * 0.7 + low.dot(LUMA) * 0.3
	for skin in skins:
		skin.set_instance_shader_parameter(&"ambience", minf(1.25, 0.55 + 0.9 * mood.fill_intensity * bright))
		skin.set_instance_shader_parameter(&"fill_sky", sky * mood.fill_intensity / PI)
		skin.set_instance_shader_parameter(&"fill_ground", low * mood.fill_intensity / PI)

## Blinks, sometimes twice. Returns how far the lids are shut.
func _blinking(delta: float, lid: float) -> float:
	if lid < -0.1: _next_blink = maxf(_next_blink, time + 0.3)
	if time > _next_blink:
		_blink = 0.0
		_next_blink = time + (0.28 if _rand.randf() < 0.2 else 1.8 + _rand.randf() * 3.4)
	_blink += delta
	if _blink < 0.07: return _blink / 0.07
	return 1.0 if _blink < 0.1 else maxf(0.0, 1.0 - (_blink - 0.1) / 0.11)

## Eyes jump, the head follows, and then the eyes come back to the middle.
func _gaze(delta: float, camera: Camera3D) -> void:
	if time > _glance_until: _glance = Vector3.INF
	var target := _glance if _glance.is_finite() else _goal
	if not target.is_finite() and time > _next_wander:
		_next_wander = time + 1.1 + _rand.randf() * 2.8
		# Often back to the visitor, otherwise somewhere around.
		_wander = Vector2.INF if _rand.randf() < 0.45 else Vector2((_rand.randf() - 0.5) * 1.5, (_rand.randf() - 0.45) * 0.55)
	if not target.is_finite() and not _wander.is_finite() and camera: target = camera.global_position
	var angle := _wander if _wander.is_finite() else Vector2.ZERO
	if target.is_finite():
		var v := to_local(target)
		angle = Vector2(atan2(v.x, maxf(v.z, -0.2 * absf(v.x))), atan2(v.y - head_height, Vector2(v.x, v.z).length()))
	angle = angle.clamp(Vector2(-1.5, -0.8), Vector2(1.5, 0.85))
	var free := 1.0 - clampf(acting.hold, 0.0, 1.0)
	_head = _head.lerp((angle * Vector2(0.72, 0.7)).clamp(-head_reach, head_reach) * free, 1.0 - exp(-5.5 * delta))
	_eye = _eye.lerp(((angle - _head) * 0.55).clamp(-eye_reach, eye_reach) * free, 1.0 - exp(-22.0 * delta))

func _look(at: Vector3, seconds: float) -> void:
	_glance = at
	_glance_until = time + seconds

func _recoil(from: Vector3, force: float) -> void:
	var v := to_local(from)
	var  stage := Stage.of(self)
	var away := Vector2(v.x, v.z).normalized() * force * 4.5 * (0.4 if stage and stage.reduced_motion else 1.0)
	_flinch_x.push(-away.x)
	_flinch_z.push(-away.y)
	_flinch_squash.push(force * 4.2 * (0.4 if stage and stage.reduced_motion else 1.0))
	_blink = minf(_blink, 0.0)

func _cheer_up(by: float) -> void: _spirits = clampf(_spirits + by, -1.0, 1.0)
func _after(seconds: float, what: Callable) -> void: _later.append({"at": time + seconds, "run": what})
static func _damp(from: float, to: float, rate: float, delta: float) -> float: return lerpf(from, to, 1.0 - exp(-rate * delta))

## A moment in a clip. The method tracks of the clips call this.
func cue(what: String) -> void:
	if not _due(what): return
	var detail := what.get_slice(".", 1)
	match what.get_slice(".", 0):
		"voice":
			if time - _spoke < 0.22: return
			_spoke = time
			_say("companion." + detail, 0.8)
		"sign": _fire("Signs/" + detail)
		"burst": _burst()
		"land":
			_fire(^"Dust")
			_say("land.C", 0.25, 1.4)
		"tear": _fire(^"Tear", face)
		_: _cue(what)

## A clip that fades out for the next one still runs for a moment, but has nothing more to say.
func _due(what: String) -> bool:
	if _act == &"": return false
	var clip := _player.get_animation(_act)
	var track := clip.find_track(^".", Animation.TYPE_METHOD)
	if track < 0: return false
	for key in clip.track_get_key_count(track):
		if absf(clip.track_get_key_time(track, key) - _act_time) < 0.1 and clip.method_track_get_params(track, key) == [what]: return true
	return false

## Names that only one animal knows.
func _cue(_what: String) -> void: pass
## Joy.
func _burst() -> void: pass

## Fires a burst, or every burst below a node, where it stands or at a marker.
func _fire(path: NodePath, at: Node3D = null) -> void:
	var node := motes.get_node(path) as Node3D
	# A burst that is busy adds copies of itself, which have no owner.
	var bursts: Array[Node] = node.get_children().filter(func(child: Node) -> bool: return child.owner != null) if not node is Burst else ([node] as Array[Node])
	for burst: Burst in bursts: burst.fire(at.global_position if at else burst.global_position)

func _say(id: String, gain := 1.0, higher := 1.0) -> void:
	Sound.sfx(id, {"pan": clampf(global_position.x / 12.0, -0.8, 0.8), "gain": gain, "pitch": higher * pitch * _rand.randf_range(0.96, 1.04)})
