# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Plays one job of audio_check.json through the real board and mix, for audio_check.py. Run with
## --write-movie, which records the sound of every frame without waiting for the clock, and with
## --fixed-fps 20, because all times in the jobs are multiples of 50 ms.

const FPS := 20.0

var _board: LumenSoundBoard

func _initialize() -> void:
	var jobs := JSON.parse_string(FileAccess.get_file_as_string("res://tools/export/audio_check.json")) as Array
	var wanted := OS.get_cmdline_user_args()[0]
	var job := jobs.filter(func(j: Dictionary) -> bool: return j.path == wanted)[0] as Dictionary
	root.size = Vector2i(16, 16)
	_board = root.get_node(^"Sound") as LumenSoundBoard
	await process_frame
	_board.volumes({"master": 1.0, "music": 1.0, "effects": 1.0, "ambience": 0.0 if job.what == "reference" else 1.0})
	await _wait(1.0)
	await call(StringName("_" + job.what), job.args)
	quit()

func _wait(seconds: float) -> void:
	for i in roundi(seconds * FPS): await process_frame

## [scene, seconds]
func _ambience(args: Array) -> void:
	seed(1)
	_board.volumes({"music": 0.0})
	_board.scene(args[0])
	await _wait(args[1])

## [scene, intensity, seconds, [[time, intensity], ...]]
func _reference(args: Array) -> void:
	var player := LumenSoundBoard.SCENE_PLAYER.instantiate() as ScenePlayer
	player.music_in = 0.00001
	player.set(&"_fade", 1.0)
	root.add_child(player)
	player.start(load(LumenSoundBoard.SCENES % args[0]) as SoundScene, args[1])
	var now := 0.0
	for move: Array in args[3] if args.size() > 3 else []:
		await _wait(move[0] - now)
		now = move[0]
		player.intensity(move[1])
	await _wait(args[2] - now)

## [[[name, at, options], ...], scene, seconds]
func _effects(args: Array) -> void:
	var bank := load(LumenSoundBoard.SCENES % args[1]) as SoundScene
	_board.set(&"_bank", bank)
	for effect: SoundEffect in _board.effects.values(): _plain(effect.takes)
	for takes: AudioStreamRandomizer in bank.effects.values(): _plain(takes)
	var list := args[0] as Array
	var frame := 0
	for entry: Array in list:
		while frame < roundi(entry[1] * FPS):
			await process_frame
			frame += 1
		_board.sfx(entry[0], entry[2])
	await _wait(args[2] - frame / FPS)

## [levels in dB, seconds for each]
func _chain(args: Array) -> void:
	var tone := AudioStreamWAV.new()
	var data := PackedByteArray()
	data.resize(48000 * 4)
	for i in 48000: data.encode_float(i * 4, 0.5 * sin(TAU * 1000.0 * i / 48000.0))
	for i in 48000: data.encode_s16(i * 2, roundi(32767.0 * data.decode_float(i * 4)))
	data.resize(48000 * 2)
	tone.format = AudioStreamWAV.FORMAT_16_BITS
	tone.mix_rate = 48000
	tone.data = data
	tone.loop_mode = AudioStreamWAV.LOOP_FORWARD
	tone.loop_end = 48000
	var player := AudioStreamPlayer.new()
	player.stream = tone
	player.bus = &"Effects"
	root.add_child(player)
	player.play()
	for level: float in args[0]:
		player.volume_db = level + 6.0206
		await _wait(args[1])

func _plain(takes: AudioStreamRandomizer) -> void:
	if takes == null: return
	takes.random_pitch = 1.0
	takes.random_volume_offset_db = 0.0
	while takes.streams_count > 1: takes.remove_stream(1)
