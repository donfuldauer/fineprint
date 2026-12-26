# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Vfx
## The effects of the table. Put vfx.tscn at the origin of the scene. Colors in options are linear HDR.
## Effects take light from the Battlefield in the tree, and quality and motion settings from the Stage.

@export var kit: VfxKit
@export var number_scene: PackedScene
@export var arrow_scene: PackedScene
## damage, heal, buff, neutral.
@export var tones: Dictionary[String, VfxNumberTone] = {}
## target, attack, block, stack.
@export var arrows: Dictionary[String, VfxArrowLook] = {}

var _numbers: Array[VfxNumber] = []

func _ready() -> void:
	_numbers.append(_new_number())

func burst(kind: String, at: Vector3, options := {}) -> void:
	kit.refresh()
	VfxStrikes.burst(kit, kind, at, options)
func shockwave(at: Vector3, options := {}) -> void:
	kit.refresh()
	kit.shock(at, options.get("radius", 2.5), options.get("color", VfxMath.hdr(0xffe2b0, 1.2)), options.get("duration", 0.6))
func bolt(from: Vector3, to: Vector3, options := {}) -> void:
	kit.refresh()
	await kit.play(VfxStrikes.bolt(kit, from, to, PackedStringArray(options.get("colors", [])), options.get("power", 2.0)))
func impact(at: Vector3, direction: Vector3, power: float) -> void:
	kit.refresh()
	VfxStrikes.impact(kit, at, direction, power)
func mana(from: Vector3, to: Vector3, color: String) -> void:
	kit.refresh()
	VfxStrikes.mana(kit, from, to, color)
func arrive(card: CardNode, at: Vector3, colors: PackedStringArray, big: bool) -> void:
	kit.refresh()
	await kit.play(VfxPassage.arrive(kit, card, at, colors, big))
func destroy(card: CardNode, colors: PackedStringArray) -> void:
	kit.refresh()
	await kit.play(VfxPassage.destroy(kit, card, colors))
func banish(card: CardNode) -> void:
	kit.refresh()
	await kit.play(VfxPassage.banish(kit, card))
func signature(id: String, card: CardNode, at: Vector3, mine: bool) -> void:
	kit.refresh()
	await kit.play(VfxEntrance.create(kit, id, kit.borrow(card, at), mine))
func sweep(id: String, at: Vector3) -> void:
	kit.refresh()
	await kit.play(VfxSweep.create(kit, id, at))
func victory(result: int) -> void:
	kit.refresh()
	kit.run(VfxFinale.new(kit, result))

func arrow(style: String) -> Node3D:
	var one := arrow_scene.instantiate() as VfxArrow
	one.look = arrows.get(style, arrows["target"])
	add_child(one)
	return one
func number(at: Vector3, text: String, tone: String) -> void:
	kit.refresh()
	# Simultaneous numbers on one spot step aside.
	var near := 0
	var free: VfxNumber = null
	for one in _numbers:
		if one.time == INF: free = one
		elif one.time < 0.6 and one.from.distance_squared_to(at) < 0.8: near += 1
	if free == null:
		free = _new_number()
		_numbers.append(free)
	if near: at.x += (0.55 if near % 2 else -0.55) * ceilf(near / 2.0)
	free.show_text(at, text, tones.get(tone, tones["neutral"]), kit.rand.randf_range(-1.0, 1.0))
func _new_number() -> VfxNumber:
	var one := number_scene.instantiate() as VfxNumber
	add_child(one)
	return one
func warm_up(at: Vector3, unveil: Unveil = null) -> void:
	kit.refresh()
	number(at, "0", "neutral")
	var shown := arrows.keys().map(func(style: String) -> Node3D: return arrow(style))
	for one: Node3D in shown: one.set_ends(at, at + Vector3.ONE)
	if unveil != null: unveil.take(self)
	await kit.warm_up(at, unveil)
	for one: Node3D in shown: one.queue_free()
	# Nothing of it may show when the loading screen fades.
	for one in _numbers: one.time = 1000.0
func _process(dt: float) -> void:
	dt = Stage.step(dt)
	for one in _numbers:
		if one.time == INF: continue
		if not one.tick(dt, kit.calm): one.time = INF
