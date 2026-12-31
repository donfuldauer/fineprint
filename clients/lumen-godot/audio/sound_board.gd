# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name LumenSoundBoard
extends SoundBoard
## Music, ambience and effects of Lumen, as the autoload "Sound". Sounds are files, scenes and
## effects are resources, the mix is bus_layout.tres. This connects them.

const SCENES := "res://audio/scenes/%s.tres"
const MAX_VOICES := 26
const SCENE_PLAYER := preload("res://audio/scene_player.tscn")

@export var effects: Dictionary[StringName, SoundEffect]
## Pans go to the nearest lane. A little less than asked for, as a table is not a stadium.
@export_range(0.0, 1.0) var width := 0.85
@export_group("Ducking", "duck_")
@export var duck_attack := 0.035
@export var duck_release := 0.55

class Voice:
	var name: StringName
	var start: float
	var end: float
	var rank: int
	var playback: AudioStreamPlaybackPolyphonic
	var id: int

class Lane:
	var pan: float
	var player: AudioStreamPlayer

## Buses with a fader in the settings, by the name of the setting.
var _faders: Dictionary[StringName, StringName] = {&"master": &"Mix", &"music": &"Music", &"effects": &"Effects", &"ambience": &"Ambience"}
var _goal: Dictionary[StringName, float] = {&"master": 0.9, &"music": 0.8, &"effects": 0.9, &"ambience": 0.7}
var _now: Dictionary[StringName, float] = {}
var _lanes: Array[Lane] = []
var _voices: Array[Voice] = []
## Effects that wait for their delay: [due, name, options].
var _later: Array[Array] = []
var _clock := 0.0
var _duck := 1.0
var _duck_goal := 1.0
var _duck_until := 0.0
var _wanted := ""
var _loading := ""
## Files that a thread loads. Every one has to be collected, also when another scene is wanted by
## then: Godot keeps what nobody collects.
var _asked: Array[String] = []
var _intensity := 0.2
var _current: ScenePlayer
var _bank: SoundScene
var _paused := false
var _hidden := false
var _closed := false
## What the mixer still held when the board closed.
var _fading: Array[WeakRef] = []
## A headless run calls its window minimised.
var _has_window := DisplayServer.get_name() != "headless"

func _ready() -> void:
	for player: AudioStreamPlayer in $Lanes.get_children():
		var lane := Lane.new()
		lane.player = player
		lane.pan = pan_of(player.bus)
		_lanes.append(lane)
	for key in _goal: _now[key] = _law(_goal[key])
	_set_faders()

func scene(id: String) -> void:
	if id == _wanted or _closed: return
	if id != "" and not ResourceLoader.exists(SCENES % id):
		push_error("No sound for scene " + id)
		return
	_wanted = id
	if id == "":
		_loading = ""
		_leave()
		return
	# The old scene plays on until the new one is there.
	_loading = SCENES % id
	if _loading in _asked: return
	ResourceLoader.load_threaded_request(_loading)
	_asked.append(_loading)

func intensity(value: float) -> void:
	var x := clampf(value, 0.0, 1.0) if is_finite(value) else 0.0
	if absf(x - _intensity) < 0.005: return
	_intensity = x
	if _current: _current.intensity(x)

func sfx(id: String, options := {}) -> void:
	if _paused: return
	if not effects.has(id):
		push_warning("No sound effect " + id)
		return
	var delay: float = options.get("delay", 0.0)
	if delay > 0.0: _later.append([_clock + delay, StringName(id), options])
	else: _play(id, options)

func volumes(v: Dictionary) -> void:
	for key: StringName in _goal: _goal[key] = v.get(key, v.get(String(key), _goal[key]))

## Silence while nobody looks. Happens by itself when the window is minimised.
func pause(paused: bool) -> void:
	if paused == _paused or _closed: return
	_paused = paused
	for player in _scene_players(): player.pause(paused)
	for lane in _lanes: lane.player.stream_paused = paused

## Silence before the program ends. Nothing plays after it.
func close() -> void:
	pause(true)
	_closed = true
	_later.clear()
	_voices.clear()
	var players: Array[AudioStreamPlayer] = []
	for lane in _lanes: players.append(lane.player)
	for scene_player in _scene_players(): players.append_array(scene_player.players())
	for player in players: if player.has_stream_playback(): _fading.append(weakref(player.get_stream_playback()))
	_current = null
	for player in _scene_players(): player.free()
	for lane in _lanes: lane.player.stop()

## After `close`: the mixer has let go of every sound. It does so on its own thread, and what it still
## holds when the program ends is never freed.
func is_silent() -> bool: return _fading.all(func(sound: WeakRef) -> bool: return sound.get_ref() == null)

## Every threaded load has to be collected before the engine quits.
func _exit_tree() -> void:
	for file in _asked: ResourceLoader.load_threaded_get(file)
	_asked.clear()

func _notification(what: int) -> void:
	match what:
		NOTIFICATION_APPLICATION_PAUSED: pause(true)
		NOTIFICATION_APPLICATION_RESUMED: pause(false)

func _process(delta: float) -> void:
	var hidden := get_window().mode == Window.MODE_MINIMIZED and _has_window
	if hidden != _hidden:
		_hidden = hidden
		pause(hidden)
	if _paused: return
	_clock += delta
	for file: String in _asked.duplicate(): _poll(file)
	for i in range(_later.size() - 1, -1, -1):
		if _later[i][0] > _clock: continue
		var due := _later.pop_at(i) as Array
		_play(due[1], due[2])
	_glide_duck(delta)
	_glide_faders(delta)

func _poll(file: String) -> void:
	if ResourceLoader.load_threaded_get_status(file) == ResourceLoader.THREAD_LOAD_IN_PROGRESS: return
	_asked.erase(file)
	var loaded := ResourceLoader.load_threaded_get(file) as SoundScene
	if loaded == null: push_error("Cannot load " + file)
	if file != _loading: return
	_loading = ""
	if loaded != null: _enter(loaded)

func _enter(next: SoundScene) -> void:
	_leave()
	_bank = next
	_current = SCENE_PLAYER.instantiate() as ScenePlayer
	$Scenes.add_child(_current)
	_current.duck = _duck
	_current.start(next, _intensity)

func _leave() -> void:
	if _current: _current.stop()
	_current = null

func _scene_players() -> Array[ScenePlayer]:
	var all: Array[ScenePlayer] = []
	all.assign($Scenes.get_children())
	return all

func _play(id: StringName, options: Dictionary) -> void:
	var effect := effects[id]
	var stream := effect.takes
	if stream == null:
		if _bank == null: _bank = load(SCENES % "menu") as SoundScene
		stream = _bank.effects[id]
	_voices = _voices.filter(func(v: Voice) -> bool: return v.end > _clock)
	# Crowd control: copies in the same instant get quieter, and a full stage lets the oldest go.
	var twins := 0
	var crowd := 0
	for v in _voices:
		if v.name == id and _clock - v.start < 0.09: twins += 1
		if _clock - v.start < 0.25: crowd += 1
	if twins >= 4: return
	if _voices.size() >= MAX_VOICES and not _make_room(effect.rank): return
	var gain: float = options.get("gain", 1.0)
	var pitch := clampf(options.get("pitch", 1.0), 0.25, 4.0)
	var level := clampf(gain * pow(0.72, twins) / (1.0 + 0.05 * crowd), 0.0, 2.0)
	var pan: float = options.get("pan", 0.0)
	var lane := _nearest(clampf(pan, -1.0, 1.0) * width)
	if not lane.player.playing: lane.player.play()
	var voice := Voice.new()
	voice.playback = lane.player.get_stream_playback() as AudioStreamPlaybackPolyphonic
	voice.id = voice.playback.play_stream(stream, 0.0, linear_to_db(maxf(level, 0.0001)), pitch)
	if voice.id == AudioStreamPlaybackPolyphonic.INVALID_ID: return
	voice.name = id
	voice.start = _clock
	voice.end = _clock + effect.body / pitch
	voice.rank = effect.rank
	_voices.append(voice)
	if effect.duck < 1.0: _press(1.0 - (1.0 - effect.duck) * minf(1.0, gain), effect.duck_hold)

func _make_room(rank: int) -> bool:
	var victim := _voices[0]
	for v in _voices:
		if v.rank < victim.rank or (v.rank == victim.rank and v.start < victim.start): victim = v
	if victim.rank > rank: return false
	victim.playback.stop_stream(victim.id)
	_voices.erase(victim)
	return true

func _nearest(pan: float) -> Lane:
	var best := _lanes[0]
	for lane in _lanes:
		if absf(lane.pan - pan) < absf(best.pan - pan): best = lane
	return best

## A small hit inside a big moment must not bring the music back early.
func _press(level: float, hold: float) -> void:
	var inside := _clock < _duck_until
	_duck_goal = minf(level, _duck_goal) if inside else level
	_duck_until = maxf(_clock + hold, _duck_until) if inside else _clock + hold

func _glide_duck(delta: float) -> void:
	var held := _clock < _duck_until
	if not held and _duck == 1.0: return
	var goal := _duck_goal if held else 1.0
	_duck = lerpf(_duck, goal, 1.0 - exp(-delta / (duck_attack if held else duck_release)))
	if not held and _duck > 0.999: _duck = 1.0
	for player in _scene_players(): player.duck = _duck

func _glide_faders(delta: float) -> void:
	var moved := false
	for key in _goal:
		var goal := _law(_goal[key])
		if _now[key] == goal: continue
		_now[key] = lerpf(_now[key], goal, 1.0 - exp(-delta / 0.06))
		if absf(_now[key] - goal) < 0.0005: _now[key] = goal
		moved = true
	if moved: _set_faders()

func _set_faders() -> void:
	for key in _faders:
		AudioServer.set_bus_volume_linear(AudioServer.get_bus_index(_faders[key]), maxf(_now[key], 0.00001))

## Squared, so that the middle of a slider sounds like half.
static func _law(x: float) -> float:
	return clampf(x, 0.0, 1.0) ** 2 if is_finite(x) else 1.0

## Equal-power position (-1..1) of a bus, from the panner on it.
static func pan_of(bus: StringName) -> float:
	var index := AudioServer.get_bus_index(bus)
	for i in AudioServer.get_bus_effect_count(index):
		var panner := AudioServer.get_bus_effect(index, i) as AudioEffectPanner
		if panner: return atan(panner.pan) * 4.0 / PI
	return 0.0
