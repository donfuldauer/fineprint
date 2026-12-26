# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Pokes every prop of the neon battlefield and fires every moment of the match, in normal and in
## reduced motion and on every quality tier. Any script or engine error fails.
## godot --headless --path . --script res://lab/neon_smoke.gd

## Counts the errors that Godot reports.
class Errors extends Logger:
	var seen: PackedStringArray = []
	func _log_error(_function: String, file: String, line: int, code: String, rationale: String, _notify: bool, type: int, _traces: Array[ScriptBacktrace]) -> void:
		if type != ERROR_TYPE_WARNING: seen.append("%s:%d %s %s" % [file, line, code, rationale])

const LABELS: Array[String] = ["sign", "sign", "sign", "robot", "drone", "vent", "fan", "tank", "lantern", "lantern", "lantern", "lantern", "lantern"]
const MAX_BYTES := 6_000_000

var _errors := Errors.new()
var _failed := 0
var _count := 0

func check(what: String, ok: bool, more: Variant = "") -> void:
	_count += 1
	if ok: return
	_failed += 1
	print("FAIL ", what, " ", more)

func _initialize() -> void:
	OS.add_logger(_errors)
	Engine.time_scale = 4.0
	Engine.max_fps = 0
	var bench := (load("res://lab/neon.tscn") as PackedScene).instantiate()
	root.add_child(bench)
	await process_frame
	var neon := bench.get_node(^"Neon") as Neon
	var stage := bench.get_node(^"Stage") as Stage
	_same_mood(neon.mood, load("res://stage/moods/neon.tres"))
	_small_enough()
	var props: Array[Node] = bench.call(&"props")
	check("number of props", props.size() == LABELS.size(), props.size())
	for body: CollisionObject3D in props:
		check("layer of " + body.name, body.collision_layer == 4, body.collision_layer)
		check("tooltip of " + body.name, str(body.get_meta(&"label")).length() > 3)
	await physics_frame
	await physics_frame
	var eye := stage.camera.global_position
	for body: CollisionObject3D in props:
		var ray := PhysicsRayQueryParameters3D.create(eye, eye + (body.global_position - eye) * 1.5, 4)
		var hit := root.world_3d.direct_space_state.intersect_ray(ray)
		check("click on " + body.get_parent().name, hit.get("collider") == body, hit)
	for calm: bool in [false, true]:
		stage.reduced_motion = calm
		for tier in ["low", "medium", "high", "ultra"]:
			stage.set_quality(tier)
			await create_timer(0.2).timeout
		for i in props.size():
			for again in 8 if i in [3, 7] else 2:
				bench.call(&"poke", i)
				await create_timer(0.35).timeout
		for moment: String in bench.get(&"MOMENTS"):
			bench.call(&"fire", moment)
			# A prop may be touched while the match goes on.
			bench.call(&"poke", _count % props.size())
			await create_timer(0.8).timeout
		# An event of a newer version, and one without any detail.
		neon.react(StageEvent.make("unheard", {}))
		neon.react(StageEvent.make("enter", {}))
		await create_timer(7.0).timeout
		check("the lights are back", not neon.city.is_dark and neon.power.value[1] > 0.5, neon.power.value)
	bench.free()
	await process_frame
	check("errors", _errors.seen.is_empty(), "\n".join(_errors.seen))
	print("ALL PASS (%d checks)" % _count if _failed == 0 else "%d of %d checks failed" % [_failed, _count])
	OS.remove_logger(_errors)
	quit(mini(_failed, 1))

## The copy beside the battlefield must not drift from the one of the stage.
func _same_mood(a: Mood, b: Mood) -> void:
	for property in a.get_property_list():
		if property["usage"] & PROPERTY_USAGE_SCRIPT_VARIABLE:
			check("mood " + property["name"], a.get(property["name"]) == b.get(property["name"]))

func _small_enough() -> void:
	var bytes := 0
	for folder: String in ["models", "textures"]:
		var path := "res://battlefields/neon/" + folder
		for file in DirAccess.get_files_at(path):
			if file.get_extension() != "import": bytes += FileAccess.get_file_as_bytes(path.path_join(file)).size()
	check("size of the binary files", bytes > 0 and bytes <= MAX_BYTES, bytes)
