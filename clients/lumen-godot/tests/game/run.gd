# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Runs a test of the game without a window, faster than real time:
##   godot --headless --path . --fixed-fps 60 --script res://tests/game/run.gd -- computers
## tests/game/run.sh runs them all.

func _initialize() -> void:
	# Loaded late, because the game needs its autoloads.
	var script: GDScript = load("res://tests/game/%s.gd" % OS.get_cmdline_user_args()[0])
	if script == null or not script.can_instantiate(): return quit(1)
	var test: Node = script.new()
	root.add_child(test)
	await process_frame
	var code: int = await test.call(&"run")
	test.queue_free()
	await process_frame
	quit(code)
