# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Draws app/splash.png, which Godot shows until the loading screen is there: the same picture without
## what moves. Needs a display:  godot --path . --resolution 2560x1440 --script res://tools/splash.gd

func _init() -> void: _draw.call_deferred()

func _draw() -> void:
	root.content_scale_factor = 2.0
	var screen: LoadingScreen = load("res://game/loading/loading.tscn").instantiate()
	root.add_child(screen)
	for part: CanvasItem in [screen.get_node(^"%Ring"), screen.get_node(^"%Step")]: part.modulate.a = 0.0
	for i in 5: await RenderingServer.frame_post_draw
	var picture := root.get_texture().get_image()
	picture.convert(Image.FORMAT_RGB8)
	picture.save_png("res://app/splash.png")
	quit()
