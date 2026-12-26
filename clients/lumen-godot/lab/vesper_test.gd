# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Smoke test of Vesper Court: every prop, every moment, the vigil, low quality and reduced motion.
##   godot --headless --path . --fixed-fps 30 --script res://lab/vesper_test.gd
## Exits with 1 when an expectation fails or anything logs an error.

const LABELS: Dictionary[String, int] = {"Candles": 4, "Iron lantern": 2, "Passing bell": 1, "Gargoyle": 1, "Raven": 1, "Ash rose bush": 1}

class Listener extends Logger:
	var errors: PackedStringArray = []
	func _log_error(_function: String, file: String, line: int, code: String, rationale: String, _notify: bool, type: int, _backtrace: Array[ScriptBacktrace]) -> void:
		if type != ERROR_TYPE_WARNING: errors.append("%s:%d %s %s" % [file, line, code, rationale])

var _listener := Listener.new()
var _failed := 0

func _initialize() -> void:
	OS.add_logger(_listener)
	_run()
	# An error in the test itself would leave it waiting for ever.
	await create_timer(300.0).timeout
	print("FAILED the test ends")
	quit(1)

func _run() -> void:
	await process_frame
	var lab := (load("res://lab/vesper.tscn") as PackedScene).instantiate()
	root.add_child(lab)
	await _wait(0.5)
	_check_files(lab)
	await _check_props(lab)
	await _check_vigil(lab)
	for calm: bool in [false, true]:
		lab.stage.reduced_motion = calm
		lab.stage.set_quality("low" if calm else "high")
		for moment: String in lab.MOMENTS:
			lab.react(moment)
			await _wait(0.4)
		lab.field.react(StageEvent.make("gameover", {"result": 0}))
		lab.field.react(StageEvent.make("sweep", {}))
		await _wait(7.0)
	# The scene must also survive that it goes away in the middle of everything.
	lab.react("signature")
	for i: int in lab.props().size(): lab.poke(i)
	await _wait(0.2)
	lab.queue_free()
	await _wait(1.0)
	for error in _listener.errors: print("logged: ", error)
	_expect(_listener.errors.is_empty(), "nothing logs an error")
	print("Vesper Court: ", "ok" if _failed == 0 else "%d failed" % _failed)
	OS.remove_logger(_listener)
	quit(mini(_failed, 1))

func _check_files(lab: Node) -> void:
	var ours := load("res://battlefields/vesper/mood.tres") as Resource
	var stage := load("res://stage/moods/vesper.tres") as Resource
	for property in stage.get_property_list():
		if property["usage"] & PROPERTY_USAGE_SCRIPT_VARIABLE:
			_expect(_same(ours.get(property["name"]), stage.get(property["name"])), "mood equals the mood of the stage: %s" % property["name"])
	var labels: Dictionary[String, int] = {}
	for body: Node in lab.props():
		var label: String = body.get_meta(&"label")
		labels[label] = labels.get(label, 0) + 1
	_expect(labels == LABELS, "every prop can be clicked: %s" % labels)
	var bytes := 0
	for folder: String in ["models", "props", "textures", "materials", "shaders", "."]:
		var path := "res://battlefields/vesper/".path_join(folder)
		for file in DirAccess.get_files_at(path): bytes += FileAccess.get_file_as_bytes(path.path_join(file)).size()
	_expect(bytes > 0 and bytes <= 6_000_000, "at most 6,000,000 bytes: %d" % bytes)

func _check_props(lab: Node) -> void:
	for i: int in lab.props().size():
		lab.poke(i)
		await _wait(0.3)
		lab.poke(i)
		await _wait(0.8)
	var raven: Node3D = lab.field.get_node("Raven/Bird")
	var home := Vector3(10.36, 0.40, -3.02)
	await _wait(8.0)
	_expect(raven.position.distance_to(home) < 0.1, "the raven comes back")
	lab.field.get_node("Raven").fly()
	await _wait(2.0)
	_expect(raven.position.distance_to(home) > 3.0, "the raven flies")
	await _wait(10.0)

func _check_vigil(lab: Node) -> void:
	var candles: Candles = lab.field.get_node("Candles")
	for i in 4: lab.poke(i)
	await _wait(4.0)
	_expect(candles.vigil and is_equal_approx(lab.field.table.vigil, 1.0), "the dead keep vigil when all candles are out")
	for i in 4: lab.poke(i)
	await _wait(13.0)
	_expect(not candles.vigil and is_zero_approx(lab.field.table.vigil), "the vigil ends")
	_expect(candles.get_children().all(func(c: Node) -> bool: return not c is CandleCluster or not c.out), "all candles burn again")

func _wait(seconds: float) -> void:
	while seconds > 0.0:
		await process_frame
		seconds -= root.get_process_delta_time()

func _expect(holds: bool, what: String) -> void:
	if holds: return
	_failed += 1
	print("FAILED ", what)

static func _same(a: Variant, b: Variant) -> bool:
	if a is Resource and b is Resource and a != b:
		return a.get_class() == b.get_class() and a.resource_path.get_file() == b.resource_path.get_file()
	return a == b
