# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Turns the keys that recipes/pets2.ts wrote into companions/<id>/acting.res, an AnimationLibrary.
## This replaces changes made by hand in the editor, so run it only to start over from the web version.
##   godot --headless --path . --script res://tools/export/recipes/pets2_library.gd -- pip umbra

const SKELETON := "Model/Skeleton3D:"
const CHANNELS := "Acting:"
const KINDS: Dictionary[String, Animation.TrackType] = {
	"position": Animation.TYPE_POSITION_3D, "rotation": Animation.TYPE_ROTATION_3D, "scale": Animation.TYPE_SCALE_3D,
}

func _initialize() -> void:
	for id in OS.get_cmdline_user_args():
		var source: Dictionary = JSON.parse_string(FileAccess.get_file_as_string("res://.godot/pets2/%s.json" % id))
		var library := AnimationLibrary.new()
		library.add_animation(&"RESET", _neutral(source))
		for name: String in source["clips"]: library.add_animation(name, _clip(source["clips"][name]))
		var path := "res://companions/%s/acting.res" % id
		if ResourceSaver.save(library, path, ResourceSaver.FLAG_COMPRESS) != OK: return quit(1)
		print(path, "  ", library.get_animation_list().size(), " animations, ", FileAccess.get_file_as_bytes(path).size(), " bytes")
	quit()

## The pose without any acting. Everything blends as a difference to it.
func _neutral(source: Dictionary) -> Animation:
	var animation := Animation.new()
	animation.length = 0.001
	for bone: String in source["neutral"]:
		for kind in KINDS:
			var values: Array = source["neutral"][bone][kind]
			_bone(animation, bone, kind, [[0.0] + values])
	for channel: String in source["values"]: _channel(animation, channel, [[0.0, 0.0]])
	return animation

func _clip(source: Dictionary) -> Animation:
	var animation := Animation.new()
	animation.length = source["length"]
	# The performance is over here. What follows is springs that settle.
	animation.add_marker(&"end", source["seconds"])
	for bone: String in source["bones"]:
		for kind: String in source["bones"][bone]: _bone(animation, bone, kind, source["bones"][bone][kind])
	for channel: String in source["values"]: _channel(animation, channel, source["values"][channel])
	if source["cues"]:
		var track := animation.add_track(Animation.TYPE_METHOD)
		animation.track_set_path(track, ^".")
		for cue: Array in source["cues"]: animation.track_insert_key(track, cue[0], {"method": &"cue", "args": [cue[1]]})
	return animation

func _bone(animation: Animation, bone: String, kind: String, keys: Array) -> void:
	var track := animation.add_track(KINDS[kind])
	animation.track_set_path(track, NodePath(SKELETON + bone))
	for k: Array in keys:
		var value: Variant = Quaternion(k[1], k[2], k[3], k[4]) if kind == "rotation" else Vector3(k[1], k[2], k[3])
		animation.track_insert_key(track, k[0], value)

func _channel(animation: Animation, channel: String, keys: Array) -> void:
	var track := animation.add_track(Animation.TYPE_VALUE)
	animation.track_set_path(track, NodePath(CHANNELS + channel))
	for k: Array in keys: animation.track_insert_key(track, k[0], float(k[1]))
