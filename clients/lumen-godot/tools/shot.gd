# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Photographs a scene. The clock is stepped at 60 Hz, so pictures are repeatable. Use tools/shot.sh.
## The option live=1 draws every frame, which particles on the graphics card need.
## The scene may have a method shot_setup(options: Dictionary), which may be a coroutine.

func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var options := {}
	for pair in args[3].split("&", false) if args.size() > 3 else PackedStringArray():
		options[pair.get_slice("=", 0)] = pair.get_slice("=", 1)
	var packed := load(args[0]) as PackedScene
	if packed == null:
		push_error("No scene " + args[0])
		return quit(1)
	var scene := packed.instantiate()
	root.add_child(scene)
	await process_frame
	if scene.has_method(&"shot_setup"): await scene.call(&"shot_setup", options)
	var times := args[2].split(",")
	var frame := 0
	for i in times.size():
		var wanted := roundi(times[i].to_float() * 60.0)
		while frame < wanted:
			# Software rendering is slow, and only the last frames matter.
			RenderingServer.render_loop_enabled = options.has("live") or wanted - frame <= 3
			await process_frame
			frame += 1
		RenderingServer.render_loop_enabled = true
		await RenderingServer.frame_post_draw
		var path := args[1] if times.size() == 1 else args[1].replace(".png", "-%d.png" % i)
		root.get_texture().get_image().save_png(path)
		print("wrote ", path)
	quit()
