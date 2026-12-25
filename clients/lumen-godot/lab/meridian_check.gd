# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Smoke test of Meridian: every prop and every moment of the match, at each quality, with and without
## reduced motion. Fails on any script error, and if the asset budget or the mood is off.
##   godot --headless --path . --fixed-fps 60 --script res://lab/meridian_check.gd

const FOLDER := "res://battlefields/meridian"
const BUDGET := 6_000_000
const BINARY: Array[String] = ["glb", "multimesh", "webp", "png", "exr"]

class Ear extends Logger:
	var errors := PackedStringArray()
	func _log_error(_function: String, file: String, line: int, code: String, rationale: String, _notify: bool, type: int, _traces: Array[ScriptBacktrace]) -> void:
		if type != ERROR_TYPE_WARNING: errors.append("%s:%d %s %s" % [file, line, code, rationale])

var _failed := PackedStringArray()

func _initialize() -> void:
	var ear := Ear.new()
	OS.add_logger(ear)
	_check_mood()
	_check_size(FOLDER)
	for setting: Array in [["high", false], ["low", false], ["ultra", false], ["high", true]]: await _play(setting[0], setting[1])
	_failed.append_array(ear.errors)
	for problem in _failed: print("FAILED  ", problem)
	print("Meridian: ", "%d problems" % _failed.size() if _failed else "all good")
	OS.remove_logger(ear)
	quit(1 if _failed else 0)

func _play(tier: String, still: bool) -> void:
	var lab := (load("res://lab/meridian.tscn") as PackedScene).instantiate()
	root.add_child(lab)
	await process_frame
	await lab.call(&"shot_setup", {"q": tier, "still": 1} if still else {"q": tier})
	var props: Array[Node] = lab.call(&"props")
	var field := lab.get_node(^"Field") as Meridian
	_expect(props.size() == 11, "11 props, found %d" % props.size())
	for i in props.size():
		var body := props[i] as CollisionObject3D
		_expect(body.collision_layer == 4 and str(body.get_meta(&"label")) != "", "layer and label of " + str(body.get_path()))
		# Three clicks break a crystal, a fourth coaxes it back.
		for k in 4:
			lab.call(&"_poke", i)
			if i < 3 and k == 2: _expect(not (field.get_node([^"Violet", ^"Blue", ^"Rose"][i]) as Growth).stone.visible, "a crystal breaks")
			await _wait(0.1)
	await _wait(1.6)
	_expect(field.chart > 0.5, "five tuning crystals wake the chart")
	await _wait(8.0)
	_expect((field.get_node(^"Violet") as Growth).stone.visible, "a crystal grows back")
	for moment: String in lab.get(&"EVENTS"):
		lab.call(&"_react", moment)
		await _wait(0.7)
	for id: String in ["storm", "eclipse", "titan"]:
		field.react(StageEvent.make("enter", {"id": id, "colors": PackedStringArray(["W", "G"]), "at": Vector3(1, 0, 2)}))
		await _wait(0.2)
	field.react(StageEvent.make("enter"))
	await _wait(3.0)
	print("%s%s: %d props, %d moments" % [tier, ", still" if still else "", props.size(), (lab.get(&"EVENTS") as Dictionary).size()])
	lab.queue_free()
	await process_frame

func _wait(seconds: float) -> void:
	for i in roundi(seconds * 60.0): await process_frame

func _check_mood() -> void:
	var mine := load(FOLDER + "/mood.tres") as Mood
	var stage := load("res://stage/moods/meridian.tres") as Mood
	for property in (Mood as Script).get_script_property_list():
		if property.usage & PROPERTY_USAGE_STORAGE: _expect(mine.get(property.name) == stage.get(property.name), "mood.tres equals stage/moods/meridian.tres in " + property.name)

func _check_size(folder: String) -> void:
	var bytes := _size(folder)
	print("%d bytes of models and textures" % bytes)
	_expect(bytes <= BUDGET, "asset budget")

func _size(folder: String) -> int:
	var sum := 0
	for file in DirAccess.get_files_at(folder): if file.get_extension() in BINARY: sum += FileAccess.get_file_as_bytes(folder.path_join(file)).size()
	for sub in DirAccess.get_directories_at(folder): sum += _size(folder.path_join(sub))
	return sum

func _expect(good: bool, what: String) -> void: if not good: _failed.append(what)
