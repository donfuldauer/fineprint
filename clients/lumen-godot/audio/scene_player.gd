# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name ScenePlayer
extends Node
## Plays the music and ambience of one SoundScene. The board makes one for each scene that is
## heard, so that they can cross. Frees itself after stop().

## Time constants in seconds. A change has covered 63 % of its way after one of them.
@export_group("Fades")
@export var music_in := 0.6
@export var ambience_in := 1.2
@export var out := 1.0
@export var layer_glide := 1.1
@export var swell_glide := 1.6
## Seconds after stop() at which nothing is left to hear.
@export var gone_after := 5.4

const SILENT := 0.0001

## Level of the music under a loud effect. Set by the board.
var duck := 1.0:
	set(value):
		duck = value
		_mix()

var _scene: SoundScene
var _intensity := 0.0
var _levels: PackedFloat32Array
var _swell := 0.0
var _fade := 0.0
var _place := 0.0
var _started := 0.0
var _stopping := false
@onready var _music: AudioStreamPlayer = $Music
@onready var _bed: AudioStreamPlayer = $Bed
@onready var _sides: Array[Node] = $Specks.get_children()

func start(scene: SoundScene, intensity: float) -> void:
	_scene = scene
	_intensity = intensity
	_swell = _swell_goal()
	for i in scene.ranges.size(): _levels.append(scene.level(i, intensity))
	_music.stream = scene.music
	_bed.stream = scene.bed
	_mix()
	_music.play()
	_bed.play(randf() * scene.bed.get_length() * 0.9)
	for side: AudioStreamPlayer in _sides: side.play()
	for speck in scene.specks:
		var timer := Timer.new()
		timer.one_shot = true
		timer.timeout.connect(_on_speck.bind(speck, timer))
		add_child(timer)
		timer.start(randf_range(0.3, speck.every))

func intensity(value: float) -> void:
	_intensity = value
	set_process(true)

func stop() -> void:
	_stopping = true
	set_process(true)
	get_tree().create_timer(gone_after).timeout.connect(queue_free)

func players() -> Array[AudioStreamPlayer]:
	var all: Array[AudioStreamPlayer] = [_music, _bed]
	all.append_array(_sides)
	return all

func pause(paused: bool) -> void:
	for player in players(): player.stream_paused = paused
	process_mode = PROCESS_MODE_DISABLED if paused else PROCESS_MODE_INHERIT

## The whole orchestra leans in a little: about 3 dB from calm to climax.
func _swell_goal() -> float:
	return 0.84 + 0.32 * _intensity

func _process(delta: float) -> void:
	var goal := 0.0 if _stopping else 1.0
	_fade = _glide(_fade, goal, delta, out if _stopping else music_in)
	_place = _glide(_place, goal, delta, out if _stopping else ambience_in)
	_swell = _glide(_swell, _swell_goal(), delta, swell_glide)
	var rest := absf(_fade - goal) + absf(_place - goal) + absf(_swell - _swell_goal())
	for i in _levels.size():
		var wanted := _scene.level(i, _intensity)
		_levels[i] = _glide(_levels[i], wanted, delta, layer_glide)
		rest += absf(_levels[i] - wanted)
	_mix()
	if rest == 0.0: set_process(false)

func _mix() -> void:
	if _scene == null: return
	for i in _levels.size(): _scene.music.set_sync_stream_volume(i, linear_to_db(maxf(_levels[i], SILENT)))
	_music.volume_linear = maxf(_fade * _swell * duck, SILENT)
	_bed.volume_linear = maxf(_place * _scene.bed_gain, SILENT)
	for side: AudioStreamPlayer in _sides: side.volume_linear = maxf(_place, SILENT)

func _on_speck(speck: AmbienceSpeck, timer: Timer) -> void:
	timer.start(-log(1.0 - randf() * 0.95) * speck.every + 0.1)
	if _stopping: return
	var take := randi() % speck.takes.size()
	var near := randf_range(0.3, 1.0)
	var pitch := randf_range(speck.pitch.x, speck.pitch.y)
	_play(_sides.pick_random(), speck.takes[take], speck.gain * near, pitch)
	_play(_sides[0], speck.echoes[take], speck.gain * speck.hall * sqrt(near), pitch)

func _play(side: AudioStreamPlayer, stream: AudioStream, gain: float, pitch: float) -> void:
	var playback := side.get_stream_playback() as AudioStreamPlaybackPolyphonic
	if playback: playback.play_stream(stream, 0.0, linear_to_db(gain), pitch)

static func _glide(from: float, to: float, delta: float, tau: float) -> float:
	var next := lerpf(from, to, 1.0 - exp(-delta / tau))
	return to if absf(next - to) < 0.0005 else next
