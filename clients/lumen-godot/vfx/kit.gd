# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxKit
extends Node3D
## What every effect draws with: pooled shapes and particles, ribbons, stones, two lights, and the clock.

## Has both materials that particles are made of.
const SAMPLE: PackedScene = preload("res://vfx/puffs/arrival/flourish_b.tscn")

## Mana letters, C for colorless and M for several colors.
@export var hues: Dictionary[String, VfxHue] = {}
@export var pieces: Dictionary[StringName, PackedScene] = {}
## Materials that include surroundings.gdshaderinc.
@export var lit_materials: Array[ShaderMaterial] = []
## Used until a battlefield is found.
@export var default_mood: Mood

@export_group("Nodes")
@export var ribbons: VfxRibbons
@export var rocks: VfxRocks
@export var glows: Array[OmniLight3D] = []

var rand := RandomNumberGenerator.new()
## Multiplier for particle counts.
var density := 1.0
## Reduced motion was asked for.
var calm := false
var camera: Camera3D
var _stage: Stage
var _mood: Mood
var _field: Battlefield
var _next_look := 0
var _acts: Array[VfxAct] = []
var _free_pieces: Dictionary[StringName, Array] = {}
var _free_puffs: Dictionary[PackedScene, Array] = {}
var _puffs: Array[VfxPuff] = []
var _rests: Array[VfxRest] = []
var _lamps: Array[Lamp] = []
var _shade: VfxPiece
var _dark := 0.0
var _dark_tint := Color.BLACK
var _lit := true
var _awake := true

class Lamp:
	var node: OmniLight3D
	var power := 0.0
	var time := 1.0
	var seconds := 1.0
	var hold := 0.0
	func strength() -> float: return 0.0 if time >= seconds else power * (1.0 - time / seconds)

func _ready() -> void:
	rand.seed = 0x1f2e3d4c
	rocks.rand = rand
	for node in glows:
		var lamp := Lamp.new()
		lamp.node = node
		_lamps.append(lamp)
	# One of each up front, so that nothing compiles or loads in the middle of a strike.
	for kind in pieces: _put_back(_make(kind), kind)
	_shade = _take(&"dim")
	refresh()
func _exit_tree() -> void:
	for act in _acts.duplicate(): act.stop()
	_acts.clear()
## Reads quality and motion settings, the camera and the light of the battlefield.
func refresh() -> void:
	_stage = Stage.of(self)
	calm = _stage != null and _stage.reduced_motion
	density = (_stage.particles if _stage else 1.0) * (0.45 if calm else 1.0)
	camera = _stage.camera if _stage and _stage.camera else get_viewport().get_camera_3d()
	if not is_instance_valid(_field) and Time.get_ticks_msec() >= _next_look:
		_next_look = Time.get_ticks_msec() + 1000
		var fields := get_tree().root.find_children("*", "Battlefield", true, false).filter(func(field: Battlefield) -> bool: return not field.backstage)
		_field = fields[0] if fields else null
	_surround(_field.mood if is_instance_valid(_field) and _field.mood else default_mood)
func _surround(mood: Mood) -> void:
	if mood == _mood or mood == null: return
	_mood = mood
	for material in lit_materials:
		material.set_shader_parameter(&"key_direction", mood.key_position.normalized())
		material.set_shader_parameter(&"key_light", VfxMath.rgb(mood.key_color) * mood.key_intensity / PI)
		material.set_shader_parameter(&"sky_light", VfxMath.rgb(mood.fill_sky) * mood.fill_intensity / PI)
		material.set_shader_parameter(&"ground_light", VfxMath.rgb(mood.fill_ground) * mood.fill_intensity / PI)

## ---- acts

func run(act: VfxAct) -> void:
	_acts.append(act)
func play(act: VfxAct) -> void:
	run(act)
	await act.wait()
## Borrows a card. An effect that still holds it lets go.
func borrow(card: CardNode, at: Vector3) -> VfxRest:
	var rest := VfxRest.new(card, at)
	for other in _rests:
		if is_same(other.card, card): other.hand_over(rest)
	_rests = _rests.filter(func(other: VfxRest) -> bool: return other.alive())
	_rests.append(rest)
	return rest
func hue_of(colors: PackedStringArray) -> VfxHue:
	return hue(key_of(colors))
func hue(key: String) -> VfxHue:
	return hues.get(key, hues["C"])
func key_of(colors: PackedStringArray) -> String:
	return "C" if colors.is_empty() else "M" if colors.size() > 1 else colors[0]
func sfx(sound: String, options := {}) -> void:
	var board := get_node_or_null(^"/root/Sound") as SoundBoard
	if board: board.sfx(sound, options)
## Stereo position of a place on the table.
func pan(at: Vector3) -> Dictionary:
	return {"pan": clampf(at.x / 9.0, -1.0, 1.0)}
func shake(trauma: float) -> void:
	if _stage: _stage.shake(trauma)
func flash(amount: float, color: Color) -> void:
	if _stage: _stage.flash(amount, color)

## ---- pools

## A shape that is given back when the act ends. Invisible until `fade` is set.
func own(act: VfxAct, kind: StringName) -> VfxPiece:
	var piece := _take(kind)
	act.at_end(_put_back.bind(piece, kind))
	return piece
func _take(kind: StringName) -> VfxPiece:
	var pool: Array = _free_pieces.get_or_add(kind, [])
	var piece: VfxPiece = pool.pop_back() if pool else _make(kind)
	piece.reset(rand.randf())
	return piece
func _make(kind: StringName) -> VfxPiece:
	var piece := pieces[kind].instantiate() as VfxPiece
	piece.visible = false
	add_child(piece)
	return piece
func _put_back(piece: VfxPiece, kind: StringName) -> void:
	piece.visible = false
	_free_pieces.get_or_add(kind, []).append(piece)
## Plays a particle scene at a place. For options see VfxPuff.play. "to" is a place, not an offset.
func puff(scene: PackedScene, at: Vector3, options := {}) -> VfxPuff:
	var pool: Array = _free_puffs.get_or_add(scene, [])
	var one: VfxPuff
	if pool: one = pool.pop_back()
	else:
		one = scene.instantiate() as VfxPuff
		one.set_meta(&"scene", scene)
		add_child(one)
		one.setup()
	one.global_position = at
	if "to" in options: options["to"] -= at
	one.play(self, options)
	_puffs.append(one)
	return one
## Like `puff`, for a stream that ends with the act at the latest.
func stream(act: VfxAct, scene: PackedScene, at: Vector3, options := {}) -> VfxPuff:
	var one := puff(scene, at, options)
	act.at_end(one.halt)
	return one

## await. See Vfx.warm_up.
func warm_up(at: Vector3, unveil: Unveil = null) -> void:
	var shown := {}
	for kind in pieces:
		var piece := _take(kind)
		piece.position = at
		piece.fade = 0.01
		shown[kind] = piece
	if unveil != null:
		unveil.take(self)
		await unveil.reveal()
	var sample := puff(SAMPLE, at)
	# The first picture may be under way already.
	for i in 3: await get_tree().process_frame
	sample.cut()
	for kind: StringName in shown: _put_back(shown[kind], kind)

## ---- light

## A real light that jumps to `power`, holds, and falls.
func light(at: Vector3, color: Color, power: float, seconds: float, hold := 0.0) -> void:
	var lamp := _lamps[0]
	if _lamps.size() > 1 and _lamps[1].strength() < lamp.strength() and not (_stage and _stage.tier == "low"): lamp = _lamps[1]
	lamp.node.global_position = at
	lamp.node.light_color = VfxMath.pure(color).linear_to_srgb()
	lamp.power = power * (0.2 if calm else 0.42)
	lamp.seconds = seconds
	lamp.hold = hold
	lamp.time = 0.0
## Darkens the table for this frame, except around `focus`. Call every step while it should last.
func dim(amount: float, tint := Color.BLACK, focus := Vector3.ZERO, radius := 0.0) -> void:
	if amount <= _dark: return
	_dark = amount
	_dark_tint = tint
	_shade.global_position = focus
	_shade.params = Vector4(radius, 0.0, 0.0, 0.0)

## ---- shapes used by many effects

func shock(at: Vector3, radius: float, color: Color, seconds := 0.6, thick := 0.24, tail := color) -> void:
	var act := VfxAct.new(self, 0.0, seconds)
	var ring := own(act, &"shock")
	ring.colors(color, tail, 0.62)
	ring.params = Vector4(thick * 0.62, 0.0, 0.0, 0.0)
	ring.position = VfxMath.at_height(at, maxf(0.04, at.y))
	act.span(0.0, seconds, func(k: float, _dt: float) -> void:
		ring.progress = k
		ring.fade = 0.5 if calm else 1.0
		ring.grow(0.15 + radius * VfxMath.out_expo(k)))
	run(act)
func flare(at: Vector3, core: Color, main: Color, size: float, seconds := 0.35) -> void:
	var act := VfxAct.new(self, 0.0, seconds)
	var star := own(act, &"flare")
	star.colors(core, main)
	star.params = Vector4(64.0, 0.0, 0.0, rand.randf_range(0.0, 6.0))
	star.position = at
	act.span(0.0, seconds, func(k: float, _dt: float) -> void:
		star.progress = k
		star.fade = 0.4 if calm else 1.0
		star.grow(size * (0.6 + 0.4 * VfxMath.out_cubic(k))))
	run(act)
## Pool of light under something, swelling and fading.
func pool(at: Vector3, main: Color, deep: Color, radius: float, seconds: float, strength := 0.8) -> void:
	var act := VfxAct.new(self, 0.0, seconds)
	var glow := own(act, &"glow")
	glow.colors(main, deep, strength)
	glow.position = VfxMath.at_height(at, 0.03)
	act.span(0.0, seconds, func(k: float, _dt: float) -> void:
		glow.fade = minf(k * 6.0, 1.0) * pow(1.0 - k, 1.4)
		glow.grow(radius * (0.5 + 0.5 * VfxMath.out_expo(k))))
	run(act)
## Fractured table that glows, cools and heals.
func crack_open(at: Vector3, radius: float, a: Color, b: Color, seconds: float, heat := 1.0, open := 0.12) -> void:
	var act := VfxAct.new(self, 0.0, seconds)
	var crack := own(act, &"crack")
	crack.colors(a, b)
	crack.position = VfxMath.at_height(at, 0.026)
	crack.rotation.y = rand.randf_range(0.0, 6.0)
	crack.scale = Vector3.ONE * radius
	act.span(0.0, seconds, func(k: float, _dt: float) -> void:
		crack.progress = VfxMath.out_cubic(minf(act.time / open, 1.0))
		crack.params = Vector4(heat * (1.0 - VfxMath.part(k, 0.25, 0.95)), 0.0, 0.0, 0.0)
		crack.fade = 1.0 - VfxMath.part(k, 0.6, 1.0))
	run(act)

## ---- clock

func _process(dt: float) -> void:
	dt = Stage.step(dt)
	var busy := _acts or _puffs or _lit or rocks.visible
	# One more round after the last effect clears the ribbons.
	if not busy and not _awake: return
	_awake = busy
	_dark = 0.0
	ribbons.begin()
	for act in _acts.duplicate(): act.step(dt)
	_acts = _acts.filter(func(act: VfxAct) -> bool: return not act.dead)
	ribbons.finish()
	for one in _puffs.duplicate():
		if one.tick(dt): continue
		one.rest()
		_puffs.erase(one)
		_free_puffs[one.get_meta(&"scene")].append(one)
	rocks.update(dt)
	_glow(dt)
	_shade.fade = _dark
	if _dark > 0.0: _shade.colors(_dark_tint)
func _glow(dt: float) -> void:
	var best := 0.0
	var at := Vector3.ZERO
	var color := Vector3.ZERO
	for lamp in _lamps:
		lamp.time += dt
		var f := minf(lamp.time / 0.05, 1.0)
		if lamp.time >= lamp.hold: f = pow(clampf(1.0 - (lamp.time - lamp.hold) / maxf(0.01, lamp.seconds - lamp.hold), 0.0, 1.0), 2.0)
		var power := lamp.power * f
		lamp.node.light_energy = power / PI
		lamp.node.visible = power > 0.0
		if power > best:
			best = power
			at = lamp.node.global_position
			color = VfxMath.rgb(lamp.node.light_color.srgb_to_linear()) * minf(power * 0.22, 5.0)
	# Smoke and petals take the light of the strongest effect.
	if best > 0.0 or _lit:
		for material in lit_materials:
			material.set_shader_parameter(&"glow_position", at)
			material.set_shader_parameter(&"glow_light", color)
	_lit = best > 0.0
