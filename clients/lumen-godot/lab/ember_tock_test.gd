# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node
## Smoke test of Ember and Tock without graphics: every performance, event and poke, the gaze, a click,
## reduced motion, a stage that is missing and an animal that leaves in the middle of it all.
##   godot --headless --fixed-fps 60 --path . res://lab/ember_tock_test.tscn

const Bench := preload("res://lab/ember.gd")

var _failed := 0

func _ready() -> void:
	await get_tree().process_frame
	for id: String in ["ember", "tock"]:
		var scene := load("res://companions/%s/%s.tscn" % [id, id]) as PackedScene
		for staged: bool in [true, false]: await _perform(id, scene, staged)
	# Let the last sounds end. They play in real time.
	var quiet := Time.get_ticks_msec() + 4000
	while Time.get_ticks_msec() < quiet: await get_tree().process_frame
	print("failed: ", _failed)
	get_tree().quit(mini(_failed, 1))

func _perform(id: String, scene: PackedScene, staged: bool) -> void:
	var stage: Stage = null
	if staged:
		stage = (load("res://stage/stage.tscn") as PackedScene).instantiate() as Stage
		add_child(stage)
	var pet := scene.instantiate() as Pet
	add_child(pet)
	await _wait(5)
	for clip in pet.player.get_animation_list():
		var animation := pet.player.get_animation(clip)
		for track in animation.get_track_count():
			_check(pet.get_node_or_null(NodePath(animation.track_get_path(track).get_concatenated_names())) != null, "%s: track of %s" % [id, clip])
	# What moves has to come back to rest.
	var skeleton := pet.rig.get_skeleton()
	for kind in Bench.EMOTES:
		pet.emote(kind)
		var seen := Vector2.ZERO
		await _wait(12)
		_check(String(pet.player.current_animation).get_file() == kind, "%s: plays %s" % [id, kind])
		for i in 90:
			await get_tree().process_frame
			var head := skeleton.get_bone_global_pose(skeleton.find_bone("head"))
			seen.x = maxf(seen.x, head.basis.get_rotation_quaternion().get_angle())
			_check(head.is_finite() and head.origin.length() < 3.0, "%s: %s stays in place" % [id, kind])
		_check(seen.x > 0.03, "%s: %s moves the head" % [id, kind])
	await _wait(420)
	_check(absf(pet.lid) + absf(pet.open) + absf(pet.hold) < 0.01 or pet.player.is_playing(), id + ": face rests")
	for what: String in Bench.EVENTS:
		for mine: bool in [true, false]:
			var event := StageEvent.make(Bench.EVENTS[what].get("type", what), Bench.EVENTS[what])
			event.mine = mine
			pet.react(event)
			await _wait(20)
	for amount: int in [-6, -2, 2, 5]:
		pet.react(StageEvent.make("life", {"mine": true, "amount": amount}))
		await _wait(60)
	await _wait(400)
	for i in pet.pokes.size():
		pet.poke()
		await _wait(6)
	_check(String(pet.player.current_animation).get_file() == pet.pokes[-1], id + ": the last poke is the finale")
	# Only the clip that plays has a voice, not the one that fades out.
	pet.emote("cheer")
	await _wait(2)
	pet.emote("gasp")
	await _wait(4)
	_check(pet._due("sign.bang") and not pet._due("voice.happy"), id + ": an old clip is quiet")
	pet.look_toward(Vector3(4, 1, 4))
	await _wait(300)
	_check(pet._head.x > 0.2, id + ": looks to its left")
	pet.look_toward(Vector3(-4, 1, 4))
	await _wait(60)
	_check(pet._head.x < -0.2, id + ": looks to its right")
	pet.look_around()
	# Fidgets come by themselves.
	var idle := false
	for i in 1500:
		await get_tree().process_frame
		idle = idle or pet.player.current_animation in pet.fidgets
	_check(idle, id + ": fidgets")
	await get_tree().physics_frame
	var ray := PhysicsRayQueryParameters3D.create(pet.global_position + Vector3(0, 0.9, 6), pet.global_position + Vector3(0, 0.9, 0), 4)
	var hit := pet.get_world_3d().direct_space_state.intersect_ray(ray)
	_check(hit and (hit.collider as Node).get_meta("label", "") == pet.name, id + ": can be clicked")
	if hit:
		hit.collider.poke(hit.position)
		_check(pet._poke_count > 0, id + ": the click pokes")
	if staged:
		stage.reduced_motion = true
		pet.emote("win")
		for i in 200:
			await get_tree().process_frame
			var y := pet.to_local(pet.rig.spot(&"root").origin).y
			_check(y < 0.2, id + ": jumps less with reduced motion")
	# Leaves in the middle of a clip, with a cheer still to come.
	pet.react(StageEvent.make("enter", {"mine": true, "id": "titan"}))
	pet.emote("win")
	await _wait(10)
	pet.free()
	await _wait(70)
	if stage: stage.free()
	print(id, " with stage" if staged else " alone", ": done")

func _wait(frames: int) -> void:
	for i in frames: await get_tree().process_frame

func _check(ok: bool, what: String) -> void:
	if ok: return
	_failed += 1
	if _failed < 30: printerr("FAILED ", what)
