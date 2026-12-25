# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Pet
extends Companion
## What Ember and Tock share. Their acting is in the clips of the AnimationPlayer (library acting.res):
## bones, the face below, and calls of `cue` for sounds and sparks. This chooses clips, and adds what
## can't be in a clip: gaze, blinks, breath, mood and flinches. The numbers are those of the web version.

const FADE := 0.1
## Marks where a performance ends. After it, springs swing out.
const END := &"end"
## Lids, lip and light of the last clip fade when the next one starts, like its bones.
const ACROSS := -0.5

@export var pitch := 1.0
## Seconds between fidgets.
@export var patience := 6.0
@export var breath := 2.4
@export var fidgets: Array[StringName] = []
## Answers to one, two, three ... quick pokes. The last one has to play out before a poke counts again.
@export var pokes: Array[StringName] = []
## Cue to sound. A puff of the same name fires with it.
@export var cues: Dictionary[StringName, PetCue] = {}
@export_group("Gaze")
@export var eye_height := 0.74
## How far the pupils travel.
@export var gaze_reach := Vector2(0.3, 0.26)
@export var head_reach := Vector2(0.95, 0.5)
@export_group("Face")
## The clips move these. 0 open, 1 closed, negative wide.
@export var lid := 0.0
## Lower lid.
@export var low := 0.0
@export var anger := 0.0
@export var happy := 0.0
@export var pupil := 0.0
@export var eye := Vector2.ZERO
@export var smile := 0.0
@export var open := 0.0
## Inner light: 0 normal, 1 blazing, -1 almost out.
@export var glow := 0.0
## Speed of clockwork.
@export var special := 0.0
## How far a clip takes over the gaze, 0 to 1.
@export var hold := 0.0
@export_group("Parts")
@export var player: AnimationPlayer
@export var rig: PetRig
@export var eyes: GeometryInstance3D
## Meshes whose shaders know clock, power and ambience.
@export var surfaces: Array[GeometryInstance3D] = []
@export var ground: GeometryInstance3D
@export var stream: PetStream
## Their children are the puffs, named after their cues.
@export var puffs: Array[Node3D] = []

static var _born := 0

var _clock := 0.0
var _rand := RandomNumberGenerator.new()
var _puffs: Dictionary[StringName, PetPuff] = {}
var _later: Array[Dictionary] = []
var _stage: Stage

var _clip := &""
var _kind := &""
var _since := 0.0
var _end := 0.0
var _next_fidget := 0.0
var _poke_count := 0
var _poked := -9.0
var _spoke := -9.0
## -1 crushed to 1 delighted. Fades over a minute.
var _spirits := 0.0

var _goal := Vector3.INF
var _glance := Vector3.INF
var _glance_until := 0.0
var _wander := Vector2.ZERO
var _at_visitor := false
var _next_wander := 0.0
var _head := Vector2.ZERO
var _eye := Vector2.ZERO
var _blink := 9.0
var _next_blink := 0.0
var _flinch_x := PetSpring.new(220.0, 15.0)
var _flinch_z := PetSpring.new(220.0, 15.0)
var _flinch_squash := PetSpring.new(320.0, 14.0)
var _ambience := 1.0
var _ambience_at := -1.0

func _ready() -> void:
	# After the clip of this frame, before the skeleton.
	process_priority = 1
	_stage = Stage.of(self)
	_rand.seed = hash(name) + 977 * _born
	_born += 1
	_next_blink = 0.8 + _rand.randf() * 2.5
	_next_fidget = 3.0 + _rand.randf() * patience
	# A second entry for every clip, so that one can fade into itself.
	player.add_animation_library(&"again", player.get_animation_library(&"").duplicate() as AnimationLibrary)
	for group in puffs:
		for puff: PetPuff in group.get_children(): _puffs[StringName(puff.name.to_snake_case())] = puff
	_process(0.0)

func emote(kind: String) -> void:
	if not player.has_animation(kind): return
	_play(kind, &"emote")
	if kind == "win" or kind == "cheer": _spirits = maxf(_spirits, 0.6)
	elif kind == "lose": _spirits = -1.0

func poke(_point := Vector3.ZERO) -> void:
	_poke_count = _poke_count + 1 if _clock - _poked < 2.6 else 1
	_poked = _clock
	var i := mini(_poke_count, pokes.size()) - 1
	_flinch_squash.v += 3.2
	_flinch_x.v += (_rand.randf() - 0.5) * 1.6
	if i < 0 or _busy(0.85, &"finale"): return
	var last := i == pokes.size() - 1
	_play(pokes[i], &"finale" if last else &"poke")
	if last: _poke_count = 0

func look_toward(target: Vector3) -> void: _goal = target
func look_around() -> void: _goal = Vector3.INF

func react(event: StageEvent) -> void:
	# Events speak for the player at the bottom. Across the table their joy is my sorrow.
	var across := global_position.z < ACROSS
	var mine := event.mine != across
	var calm := _kind == &"fidget" or not _busy(0.7)
	match event.type:
		"turn": if mine and calm: _play(&"turn")
		"cast": _look(Vector3(0, 1.2, -2 if across else 2), 0.9)
		"enter":
			_look(event.at, 1.3)
			if event.id: _after(0.9, emote.bind("cheer" if mine else "gasp"))
			elif mine and calm and _rand.randf() < 0.45: _play(&"nod")
		"attack":
			_look(Vector3(0, 0.3, 0), 1.2)
			if calm: _play(&"charge" if mine else &"brace")
		"impact":
			_look(event.at, 0.8)
			_recoil(event.at, clampf(event.amount / 5.0, 0.25, 1.5) / (1.0 + global_position.distance_to(event.at) * 0.12))
			if event.amount >= 5 and calm: emote("cheer" if mine else "gasp")
		"death":
			_look(event.at, 1.0)
			_lift(-0.22 if mine else 0.12)
			if calm: _play(&"wince" if mine else &"smirk")
		"life": _feel(event, mine, calm)
		"sweep":
			_look(event.at, 1.6)
			_play(&"duck")
			_recoil(event.at, 1.4)
		"gameover": emote("think" if event.result == 0 else ("win" if (event.result > 0) != across else "lose"))

## A moment of a clip. The clips call this with names like "voice.happy", "sign.heart" and "land".
func cue(what: String) -> void:
	if not _due(what): return
	var group := what.get_slice(".", 0)
	var key := StringName(what.get_slice(".", 1) if "." in what else what)
	if group == "voice":
		if _clock - _spoke < 0.22: return
		_spoke = _clock
		_say("companion." + key, 0.8)
		return
	if _puffs.has(key): _puffs[key].fire(rig, _clock)
	if cues.has(key): _say(cues[key].sound, cues[key].gain, cues[key].pitch)
	rig.strike(key)

func _process(delta: float) -> void:
	delta = minf(delta, 0.05)
	_clock += delta
	for item: Dictionary in _later.filter(func(l: Dictionary) -> bool: return l.at <= _clock):
		_later.erase(item)
		(item.run as Callable).call()
	if _clock > _next_fidget and not _busy() and fidgets: _play(fidgets[_rand.randi() % fidgets.size()], &"fidget")
	var pose := _breathe(delta)
	_gaze(pose, delta)
	_blink_now(pose, delta)
	_recover(pose, delta)
	rig.still = _still()
	rig.advance(delta, _clock)
	_show(pose)

## -------------------------------------------------------------------- acting

func _play(clip: StringName, kind := &"answer") -> void:
	var playing := player.is_playing()
	var again := StringName("again/" + clip)
	_clip = again if playing and player.current_animation == clip else clip
	_kind = kind
	_since = _clock
	_end = player.get_animation(_clip).get_marker_time(END)
	# A clip starts at rest and has its own way in, so only a change needs a fade.
	if not playing: player.stop()
	player.play(_clip, FADE if playing else 0.0)
	_next_fidget = _clock + _end + patience * (0.7 + _rand.randf() * 0.8)

## Whether a performance (of this kind) is still in its first part.
func _busy(share := 1.0, kind := &"") -> bool:
	return _clip and _clock - _since < _end * share and (not kind or kind == _kind)

## Clips that fade out still call their cues, but have nothing to say any more.
func _due(what: String) -> bool:
	if not _clip: return false
	var animation := player.get_animation(_clip)
	var track := animation.find_track(^".", Animation.TYPE_METHOD)
	for i in animation.track_get_key_count(track) if track >= 0 else 0:
		var late := _clock - _since - animation.track_get_key_time(track, i)
		if animation.method_track_get_params(track, i)[0] == what and absf(late) < 0.12: return true
	return false

func _after(seconds: float, run: Callable) -> void: _later.append({"at": _clock + seconds, "run": run})

func _feel(event: StageEvent, mine: bool, calm: bool) -> void:
	var change := event.amount
	if not mine:
		if change <= -4 and calm: emote("cheer")
		elif change < 0 and calm: _play(&"smirk")
	elif change < 0:
		_lift(change * 0.09)
		_recoil(event.at, clampf(-change / 4.0, 0.4, 1.4))
		if change <= -5: emote("sad")
		elif calm: _play(&"wince")
	elif change > 0:
		_lift(change * 0.08)
		if calm: _play(&"cheer" if change >= 4 else &"glad")

func _lift(by: float) -> void: _spirits = clampf(_spirits + by, -1.0, 1.0)

func _recoil(from: Vector3, force: float) -> void:
	var way := to_local(from)
	var kick := force * 4.5 * (0.4 if _still() else 1.0) / maxf(Vector2(way.x, way.z).length(), 1e-4)
	_flinch_x.v -= way.x * kick
	_flinch_z.v -= way.z * kick
	_flinch_squash.v += force * 4.2 * (0.4 if _still() else 1.0)
	_blink = minf(_blink, 0.0)

func _say(sound: String, gain := 1.0, tone := 1.0) -> void:
	Sound.sfx(sound, {"pan": clampf(global_position.x / 12.0, -0.8, 0.8), "gain": gain, "pitch": tone * pitch * (0.96 + _rand.randf() * 0.08)})

func _still() -> bool: return _stage != null and _stage.reduced_motion

## -------------------------------------------------------------------- live layers

func _breathe(delta: float) -> PetPose:
	var pose := PetPose.new()
	# The chest leads, the head follows.
	pose.squash = -sin(_clock * breath) * 0.016
	pose.nod = sin(_clock * breath - 0.7) * 0.018
	pose.sway = sin(_clock * 0.63) * 0.014
	pose.tilt = sin(_clock * 0.47 + 1.0) * 0.022
	pose.smile = 0.35 + _spirits * 0.5
	_spirits *= exp(-0.035 * delta)
	# A low mood shows in ears, lids and light.
	var down := maxf(0.0, -_spirits)
	var up := maxf(0.0, _spirits)
	pose.ears = up * 0.25 - down * 0.75
	pose.lid = down * 0.24
	pose.anger = down * -0.5
	pose.nod += down * 0.1
	pose.glow = up * 0.2 - down * 0.45
	pose.wag = up * 0.4
	return pose

func _look(at: Vector3, seconds: float) -> void:
	_glance = at
	_glance_until = _clock + seconds

## Eyes jump, the head follows, and then the eyes come back to the middle.
func _gaze(pose: PetPose, delta: float) -> void:
	if _clock > _glance_until: _glance = Vector3.INF
	var target := _glance if _glance.is_finite() else _goal
	if not target.is_finite():
		if _clock > _next_wander:
			_next_wander = _clock + 1.1 + _rand.randf() * 2.8
			# Often back to the visitor, otherwise somewhere around.
			_at_visitor = _rand.randf() < 0.45
			_wander = Vector2((_rand.randf() - 0.5) * 1.5, (_rand.randf() - 0.45) * 0.55)
		var camera := get_viewport().get_camera_3d()
		if _at_visitor and camera: target = camera.global_position
	var to := _wander
	if target.is_finite():
		var way := to_local(target) - Vector3(0, eye_height, 0)
		to = Vector2(atan2(way.x, maxf(way.z, -0.2 * absf(way.x))), atan2(way.y, Vector2(way.x, way.z).length()))
	to = to.clamp(Vector2(-1.5, -0.8), Vector2(1.5, 0.85))
	var free := 1.0 - clampf(hold, 0.0, 1.0)
	_head = _head.lerp((to * Vector2(0.72, 0.7)).clamp(-head_reach, head_reach) * free, 1.0 - exp(-5.5 * delta))
	_eye = _eye.lerp(((to - _head) * 0.55).clamp(-gaze_reach, gaze_reach) * free, 1.0 - exp(-22.0 * delta))
	pose.turn = _head.x
	pose.nod -= _head.y
	pose.tilt += _head.x * 0.1

func _blink_now(pose: PetPose, delta: float) -> void:
	if lid + pose.lid < -0.1: _next_blink = maxf(_next_blink, _clock + 0.3)
	if _clock > _next_blink:
		_blink = 0.0
		# Sometimes twice.
		_next_blink = _clock + (0.28 if _rand.randf() < 0.2 else 1.8 + _rand.randf() * 3.4)
	_blink += delta
	var shut := _blink / 0.07 if _blink < 0.07 else clampf(1.0 - (_blink - 0.1) / 0.11, 0.0, 1.0)
	pose.lid = maxf(pose.lid, pose.lid + (1.0 - lid - pose.lid) * shut)

func _recover(pose: PetPose, delta: float) -> void:
	pose.x = _flinch_x.step(0.0, delta) * 0.12
	pose.z = _flinch_z.step(0.0, delta) * 0.12
	pose.sway -= _flinch_x.x * 0.2
	pose.lean += _flinch_z.x * 0.2
	pose.squash += clampf(_flinch_squash.step(0.0, delta), -0.4, 0.8) * 0.28
	# The table camera looks down: a deep bow would hide the face.
	if pose.nod > 0.0: pose.nod *= 0.62
	rig.live = pose

func _show(pose: PetPose) -> void:
	var power := clampf(glow + pose.glow, -1.0, 1.6)
	if _clock - _ambience_at > 1.0 or _ambience_at < 0.0:
		_ambience_at = _clock
		_ambience = _brightness()
	for surface in surfaces:
		surface.set_instance_shader_parameter(&"clock", _clock)
		surface.set_instance_shader_parameter(&"power", power)
		surface.set_instance_shader_parameter(&"ambience", _ambience)
		surface.set_instance_shader_parameter(&"mouth", Vector2(clampf(smile + pose.smile, -1.2, 1.2), clampf(open, 0.0, 1.1)))
	eyes.set_instance_shader_parameter(&"gaze", (eye + _eye).clamp(Vector2(-0.36, -0.34), Vector2(0.36, 0.34)))
	eyes.set_instance_shader_parameter(&"lids", Vector4(clampf(lid + pose.lid, -0.3, 1.0), clampf(low, -0.2, 1.0), clampf(anger + pose.anger, -1.2, 1.2), clampf(happy, 0.0, 1.0)))
	eyes.set_instance_shader_parameter(&"pupil", pupil)
	stream.follow(rig, power)
	var root := to_local(rig.spot(&"root").origin)
	ground.position = Vector3(root.x, ground.position.y, root.z)
	ground.set_instance_shader_parameter(&"height", maxf(0.0, root.y))
	ground.set_instance_shader_parameter(&"brightness", (1.0 + 0.5 * power) * (1.0 + 0.06 * sin(_clock * 9.0) + 0.05 * sin(_clock * 23.0)))

## How bright the place is, from its hemisphere light, so that an animal never looks pasted in.
func _brightness() -> float:
	var world := get_world_3d().environment
	var sky := world.sky.sky_material as ShaderMaterial if world and world.sky else null
	var above: Variant = sky.get_shader_parameter(&"sky_radiance") if sky else null
	var below: Variant = sky.get_shader_parameter(&"ground_radiance") if sky else null
	if not above is Vector3 or not below is Vector3: return 1.0
	return minf(1.25, 0.55 + 0.9 * PI * ((above as Vector3) * 0.7 + (below as Vector3) * 0.3).dot(Vector3(0.3, 0.59, 0.11)))
