# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Turns the acting.json of an export (see pets1.ts) into companions/<id>/acting/acting.res, a library
## with one animation for each performance: bones, face, and calls of `cue`. Keys that a straight line
## between their neighbours explains are left out.
##   godot --headless --path . --script res://tools/export/recipes/pets1_acting.gd -- ember /tmp/ember/acting.json

const SKELETON := "Model/Skeleton3D:"
## What nobody sees: radians, lengths, sizes and the channels of the face.
const NEAR := {"rotation": 0.008, "position": 0.001, "scale": 0.003, "face": 0.02}
## Values are multiples of this. Short numbers pack much smaller.
const GRAIN := 1.0 / 2048.0
## The last part of the swing after a performance is eased to rest.
const EASE := 24

func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var data: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(args[1]))
	var model := (load("res://companions/%s/models/%s.glb" % [args[0], args[0]]) as PackedScene).instantiate()
	var skeleton := model.get_node("Skeleton3D") as Skeleton3D
	var library := AnimationLibrary.new()
	library.add_animation(&"RESET", _rest(skeleton))
	var keys := 0
	for clip: Dictionary in data.clips:
		var animation := _animation(clip, float(data.rate), skeleton)
		library.add_animation(clip.name, animation)
		for i in animation.get_track_count(): keys += animation.track_get_key_count(i)
	var path := "res://companions/%s/acting/acting.res" % args[0]
	var old := ResourceLoader.get_resource_uid(path) if ResourceLoader.exists(path) else ResourceUID.create_id()
	print(error_string(ResourceSaver.save(library, path, ResourceSaver.FLAG_COMPRESS)), " ", path, ": ", data.clips.size(), " animations, ", keys, " keys, ", FileAccess.get_file_as_bytes(path).size(), " bytes")
	ResourceSaver.set_uid(path, old)
	model.free()
	quit()

func _animation(clip: Dictionary, rate: float, skeleton: Skeleton3D) -> Animation:
	var animation := Animation.new()
	var last := _settled(clip, int(clip.seconds * rate))
	animation.length = last / rate
	animation.step = 1.0 / rate
	animation.add_marker(&"end", minf(clip.seconds, animation.length))
	for bone: Dictionary in clip.bones:
		var rest := skeleton.get_bone_rest(skeleton.find_bone(bone.name)).origin
		var order := EULER_ORDER_YXZ if bone.order == "YXZ" else EULER_ORDER_XYZ
		var path: String = SKELETON + bone.name
		_track(animation, Animation.TYPE_ROTATION_3D, path, _frames(bone.rotation, last, clip, func(v: Vector3) -> Variant: return Basis.from_euler(v, order).get_rotation_quaternion()), Quaternion.IDENTITY, rate, NEAR.rotation)
		_track(animation, Animation.TYPE_POSITION_3D, path, _frames(bone.position, last, clip, func(v: Vector3) -> Variant: return v + rest), rest, rate, NEAR.position)
		_track(animation, Animation.TYPE_SCALE_3D, path, _frames(bone.scale, last, clip, func(v: Vector3) -> Variant: return v + Vector3.ONE), Vector3.ONE, rate, NEAR.scale)
	for channel: String in clip.face:
		if channel == "eyeY": continue
		var values: Array = []
		for i in last + 1:
			var v: float = _at(clip.face[channel], i)
			values.append(Vector2(v, _at(clip.face.eyeY, i)) if channel == "eyeX" else v)
		_track(animation, Animation.TYPE_VALUE, ".:" + ("eye" if channel == "eyeX" else channel), values, Vector2.ZERO if channel == "eyeX" else 0.0, rate, NEAR.face)
	if clip.cues:
		var track := animation.add_track(Animation.TYPE_METHOD)
		animation.track_set_path(track, ".")
		for cue: Array in clip.cues: animation.track_insert_key(track, cue[0], {"method": &"cue", "args": [cue[1]]})
	return animation

## Every bone and channel as it is without a clip, for the editor and for fades.
func _rest(skeleton: Skeleton3D) -> Animation:
	var animation := Animation.new()
	animation.length = 0.001
	for name: String in ["lid", "low", "anger", "happy", "pupil", "eye", "smile", "open", "glow", "special", "hold"]:
		var track := animation.add_track(Animation.TYPE_VALUE)
		animation.track_set_path(track, ".:" + name)
		animation.track_insert_key(track, 0.0, Vector2.ZERO if name == "eye" else 0.0)
	for i in skeleton.get_bone_count():
		var rest := skeleton.get_bone_rest(i)
		var values := {Animation.TYPE_POSITION_3D: rest.origin, Animation.TYPE_ROTATION_3D: rest.basis.get_rotation_quaternion(), Animation.TYPE_SCALE_3D: rest.basis.get_scale()}
		for type: int in values:
			var track := animation.add_track(type)
			animation.track_set_path(track, SKELETON + skeleton.get_bone_name(i))
			animation.track_insert_key(track, 0.0, values[type])
	return animation

## The frame at which nothing swings any more, at least `from`.
func _settled(clip: Dictionary, from: int) -> int:
	var last := from
	for bone: Dictionary in clip.bones:
		for part: String in ["rotation", "position", "scale"]:
			var values: Array = bone[part]
			var i := values.size() / 3 - 1
			while i > last and absf(values[i * 3]) + absf(values[i * 3 + 1]) + absf(values[i * 3 + 2]) < 0.012: i -= 1
			last = maxi(last, i)
	return mini(last + 1, (clip.bones[0].rotation as Array).size() / 3 - 1)

func _at(values: Array, i: int) -> float: return values[i] if i < values.size() else 0.0

func _frames(flat: Array, last: int, clip: Dictionary, make: Callable) -> Array:
	var out: Array = []
	# A full turn is the same as none, and must not be unwound while the springs settle.
	var full := Vector3.ZERO
	var tail := (flat.size() / 3 - 1) * 3
	for k in 3: full[k] = roundf(flat[tail + k] / TAU) * TAU
	for i in last + 1:
		var v := Vector3(flat[i * 3], flat[i * 3 + 1], flat[i * 3 + 2])
		var left := clampf(float(last - i) / EASE, 0.0, 1.0)
		if i > clip.seconds * 60.0 - EASE: v = full + (v - full) * smoothstep(0.0, 1.0, left)
		out.append(make.call(v))
	return out

func _track(animation: Animation, type: Animation.TrackType, path: String, values: Array, rest: Variant, rate: float, near: float) -> void:
	if values.all(func(v: Variant) -> bool: return _far(v, rest) <= near * 0.5): return
	var track := animation.add_track(type)
	animation.track_set_path(track, path)
	var keep := PackedInt32Array([0, values.size() - 1])
	_split(values, 0, values.size() - 1, near, keep)
	keep.sort()
	for i in keep: animation.track_insert_key(track, i / rate, _short(values[i]))

func _short(v: Variant) -> Variant:
	if v is Quaternion: return Quaternion(snappedf(v.x, GRAIN), snappedf(v.y, GRAIN), snappedf(v.z, GRAIN), snappedf(v.w, GRAIN))
	return snapped(v, Vector3.ONE * GRAIN if v is Vector3 else (Vector2.ONE * GRAIN if v is Vector2 else GRAIN))

## Keeps the frame that is furthest from a straight line, and looks at both halves again.
func _split(values: Array, a: int, b: int, near: float, keep: PackedInt32Array) -> void:
	var worst := near
	var at := -1
	# Rotations between two keys take the short way, so keys of a spin are never far apart.
	var spin: bool = values[a] is Quaternion and b - a > 8 and range(a, b).any(func(i: int) -> bool: return _far(values[i], values[i + 1]) > 0.25)
	for i in range(a + 1, b):
		var k := float(i - a) / (b - a)
		var line: Variant = (values[a] as Quaternion).slerp(values[b], k) if values[a] is Quaternion else lerp(values[a], values[b], k)
		var error := _far(values[i], line)
		if error > worst:
			worst = error
			at = i
	if at < 0 and spin: at = (a + b) / 2
	if at < 0: return
	keep.append(at)
	_split(values, a, at, near, keep)
	_split(values, at, b, near, keep)

func _far(a: Variant, b: Variant) -> float:
	if a is Quaternion: return (a as Quaternion).angle_to(b)
	if a is Vector3: return (a as Vector3).distance_to(b)
	if a is Vector2: return (a as Vector2).distance_to(b)
	return absf(a - b)
