# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Plays everything that pip and umbra can do without a window, and frees them in the middle of it.
##   godot --headless --path . --script res://lab/pip_umbra_test.gd
## Ends with "ok" and exit code 0. Any script error in the output is a failure too.

const Bench := preload("res://lab/pip_bench.gd")
const STEP := 1.0 / 60.0
const LIMIT := 1000000

var _failures := 0
var _cues := 0

func _initialize() -> void:
	var stage := (load("res://stage/stage.tscn") as PackedScene).instantiate() as Stage
	root.add_child(stage)
	await process_frame
	for id: String in ["pip", "umbra"]:
		var scene := load("res://companions/%s/%s.tscn" % [id, id]) as PackedScene
		await _performs(scene, id, stage)
		await _answers(scene, id, stage)
		await _leaves_early(scene, stage)
		_weighs(id)
	print("ok, %d cues" % _cues if _failures == 0 else "%d failures" % _failures)
	quit(mini(_failures, 1))

## Every clip moves the body, ends, and leads back to the pose at rest.
func _performs(scene: PackedScene, id: String, stage: Stage) -> void:
	var player := scene.instantiate() as Companion
	stage.add_child(player)
	var animations := player.get_node(^"AnimationPlayer") as AnimationPlayer
	var skeleton := player.find_children("*", "Skeleton3D")[0] as Skeleton3D
	await process_frame
	for clip in animations.get_animation_list():
		if clip == "RESET": continue
		var animation := animations.get_animation(clip)
		_check(animation.has_marker(&"end"), "%s %s has no end" % [id, clip])
		player._next_fidget = INF
		if clip in Bench.EMOTES: player.emote(clip)
		else: player.perform(clip)
		var furthest := 0.0
		for i in ceili((animation.length + 0.3) / STEP):
			_step(player, skeleton)
			furthest = maxf(furthest, _strain(player.acting))
			_cues += 1 if player._act != &"" and player._due(_cue_at(animation, player._act_time)) else 0
			if i % 20 == 0: _check(skeleton.get_bone_global_pose(0).is_finite() and skeleton.get_bone_global_pose(skeleton.get_bone_count() - 1).is_finite(), "%s %s breaks a bone" % [id, clip])
		_check(furthest > 0.1, "%s %s does nothing" % [id, clip])
		_check(player._act == &"" and _strain(player.acting) < 0.02, "%s %s does not end" % [id, clip])
	player.free()

## Events from both ends of the table, pokes in a row, gaze and reduced motion.
func _answers(scene: PackedScene, id: String, stage: Stage) -> void:
	for still: bool in [false, true]:
		stage.reduced_motion = still
		for z: float in [3.5, -4.6]:
			var player := scene.instantiate() as Companion
			stage.add_child(player)
			player.position = Vector3(8.4, 0, z)
			var skeleton := player.find_children("*", "Skeleton3D")[0] as Skeleton3D
			var events := Bench.events()
			for name: String in events:
				player.react(events[name])
				for i in 90: _step(player, skeleton)
			for i in 3:
				player._last_poke = -9.0 if i == 0 else player._last_poke
				player.poke()
				_check(player._act == player.pokes[i], "%s poke %d" % [id, i + 1])
				for k in 20: _step(player, skeleton)
			player.poke()
			_check(player._kind == &"finale", "%s has no finale" % id)
			for i in 30: _step(player, skeleton)
			player.poke()
			_check(player._kind == &"finale", "%s interrupts its finale" % id)
			for i in 300: _step(player, skeleton)
			player.look_toward(player.to_global(Vector3(3, 1, 3)))
			for i in 60: _step(player, skeleton)
			_check(player.layer.turn > 0.3, "%s does not turn its head" % id)
			player.look_around()
			for i in 900: _step(player, skeleton)
			var touch := player.get_node(^"Touch") as CollisionObject3D
			_check(touch.collision_layer == 4 and touch.has_meta(&"label"), "%s can't be clicked" % id)
			player.free()
		await process_frame
	stage.reduced_motion = false

## A new match can begin at any moment.
func _leaves_early(scene: PackedScene, stage: Stage) -> void:
	for kind in Bench.EMOTES:
		var player := scene.instantiate() as Companion
		stage.add_child(player)
		player.emote(kind)
		player.react(Bench.events()["signature"])
		for i in 3: await process_frame
		player.queue_free()
	var never := scene.instantiate()
	never.free()
	await process_frame

func _weighs(id: String) -> void:
	var bytes := 0
	for file: String in ["models/%s.glb" % id, "acting.res"]: bytes += FileAccess.get_file_as_bytes("res://companions/%s/%s" % [id, file]).size()
	print(id, "  ", bytes, " bytes, and ", FileAccess.get_file_as_bytes("res://companions/shared/pets2/textures/studio.exr").size(), " shared")
	_check(bytes < LIMIT, "%s is too large" % id)

func _step(player: Companion, skeleton: Skeleton3D) -> void:
	player._process(STEP)
	skeleton.notification(Skeleton3D.NOTIFICATION_UPDATE_SKELETON)

func _cue_at(clip: Animation, time: float) -> String:
	var track := clip.find_track(^".", Animation.TYPE_METHOD)
	if track < 0: return ""
	for key in clip.track_get_key_count(track):
		var at := clip.track_get_key_time(track, key)
		if at >= time - STEP and at < time: return clip.method_track_get_params(track, key)[0]
	return ""

func _strain(acting: Node) -> float:
	var most := 0.0
	for property in acting.get_property_list():
		if property.usage & PROPERTY_USAGE_SCRIPT_VARIABLE and property.type == TYPE_FLOAT: most = maxf(most, absf(acting.get(property.name)))
	return most

func _check(fine: bool, what: String) -> void:
	if fine: return
	_failures += 1
	printerr("FAILED ", what)
