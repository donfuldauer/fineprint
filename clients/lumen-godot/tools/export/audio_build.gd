# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Makes the sound resources from the files and audio_catalogue.json that audio.mjs wrote:
##   godot --headless --path . --script tools/export/audio_build.gd
## Overwrites audio/effects/*.tres and audio/scenes/*.tres, and with them any change made in the
## editor. Only needed after a new export.

const HOME := "res://audio/"

func _initialize() -> void:
	var all := JSON.parse_string(FileAccess.get_file_as_string("res://tools/export/audio_catalogue.json")) as Dictionary
	for folder: String in ["effects", "scenes"]: DirAccess.make_dir_recursive_absolute(HOME + folder)
	for e: Dictionary in all.effects:
		var effect := SoundEffect.new()
		if not e.get("tonal", false): effect.takes = _takes(e, "")
		effect.rank = int(e.get("rank", 1))
		effect.body = e.body
		if e.has("duck"):
			effect.duck = e.duck[0]
			effect.duck_hold = e.duck[1]
		_save(effect, "effects/%s.tres" % _file(e))
	for s: Dictionary in all.scenes: _save(_scene(s, all), "scenes/%s.tres" % s.id)
	quit()

func _scene(s: Dictionary, all: Dictionary) -> SoundScene:
	var scene := SoundScene.new()
	scene.music = AudioStreamSynchronized.new()
	scene.music.stream_count = s.layers.size()
	for i: int in s.layers.size():
		var layer: Dictionary = s.layers[i]
		scene.music.set_sync_stream(i, _load("music/%s/%s.ogg" % [s.id, layer.name]))
		scene.ranges.append(Vector2(layer.on[0], layer.on[1]) if layer.on else Vector2.ZERO)
	scene.bed = _load("ambience/%s_bed.ogg" % s.id)
	scene.bed_gain = s.bed
	for k: Dictionary in s.specks:
		var speck := AmbienceSpeck.new()
		speck.resource_name = k.name
		speck.every = k.every
		speck.gain = k.gain
		speck.hall = k.hall
		if k.name in ["tolling", "ping"]: speck.pitch = Vector2.ONE
		var count: int = all.specks.filter(func(x: Dictionary) -> bool: return x.name == k.name)[0].takes
		for take in range(1, count + 1):
			speck.takes.append(_load("ambience/%s_%d.ogg" % [k.name, take]))
			speck.echoes.append(_load("ambience/%s_%d_hall.ogg" % [k.name, take]))
		scene.specks.append(speck)
	for e: Dictionary in all.effects:
		if e.get("tonal", false): scene.effects[StringName(e.name)] = _takes(e, s.id + "/")
	return scene

## Every play is another take, up to 1 dB louder or softer and slightly out of tune.
func _takes(e: Dictionary, folder: String) -> AudioStreamRandomizer:
	var takes := AudioStreamRandomizer.new()
	takes.playback_mode = AudioStreamRandomizer.PLAYBACK_RANDOM_NO_REPEATS
	takes.random_volume_offset_db = 1.0
	takes.random_pitch_semitones = e.get("loose", 5.0 if e.get("tonal", false) else 70.0) / 100.0
	for take in int(e.takes): takes.add_stream(-1, _load("effects/%s%s_%d.ogg" % [folder, _file(e), take + 1]))
	return takes

func _file(e: Dictionary) -> String:
	return (e.name as String).to_lower().replace(".", "_")

func _load(path: String) -> AudioStream:
	var stream := load(HOME + path) as AudioStream
	if stream == null: push_error("Missing " + path)
	return stream

func _save(resource: Resource, path: String) -> void:
	var error := ResourceSaver.save(resource, HOME + path)
	if error: push_error("Cannot save %s: %s" % [path, error_string(error)])
