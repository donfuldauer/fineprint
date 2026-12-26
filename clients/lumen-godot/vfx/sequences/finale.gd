# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxFinale
extends VfxAct
## The end of a match. 1 won, -1 lost, 0 neither.

const PILLAR := preload("res://vfx/puffs/finale/pillar.tscn")
const VOLLEY := preload("res://vfx/puffs/finale/volley.tscn")
const RAIN := preload("res://vfx/puffs/finale/victory_rain.tscn")
const GLINTS := preload("res://vfx/puffs/finale/victory_glints.tscn")
const ASH := preload("res://vfx/puffs/finale/defeat_ash.tscn")
const GROUND := preload("res://vfx/puffs/finale/defeat_ground.tscn")
const DRAWN := preload("res://vfx/puffs/finale/draw_glints.tscn")
const LONG := 7.5

func _init(on: VfxKit, result: int) -> void:
	super(on, 0.0, LONG)
	if result > 0: _won()
	elif result < 0: _lost()
	else: cue(0.0, func() -> void:
		var hue := kit.hue("C")
		kit.shock(Vector3(0.0, 0.05, 1.0), 9.0, hue.main * 0.6, 1.4, 0.2, hue.deep)
		kit.puff(DRAWN, Vector3(0.0, 0.3, 0.0)))
func _won() -> void:
	var gold := kit.hue("W")
	var seal := kit.own(self, &"seal")
	var rays := kit.own(self, &"rays_front")
	seal.colors(gold.main, gold.deep, 0.5)
	seal.params = Vector4(12.0, 0.0055, 0.0, 0.0)
	seal.position = Vector3(0.0, 0.04, 1.0)
	rays.colors(gold.main, VfxMath.hdr(0xff8a2a), 0.65)
	span(0.0, LONG, func(_k: float, _dt: float) -> void:
		var out := 1.0 - VfxMath.part(time, LONG - 1.6, LONG)
		seal.progress = VfxMath.out_cubic(VfxMath.part(time, 0.1, 1.2))
		seal.fade = out * 0.9
		seal.grow(5.6 * (0.75 + 0.25 * VfxMath.out_back(VfxMath.part(time, 0.1, 0.9))))
		if kit.camera: rays.basis = kit.camera.global_basis.orthonormalized()
		rays.position = Vector3(0.0, 0.6, -3.6)
		rays.grow(12.0)
		rays.fade = VfxMath.part(time, 0.2, 1.0) * out * 0.5)
	for i in 10: _pillar(i, gold)
	cue(0.05, func() -> void:
		kit.shock(Vector3(0.0, 0.06, 1.0), 11.0, gold.main * 0.8, 1.1, 0.14, gold.deep)
		kit.light(Vector3(0.0, 3.0, 0.0), gold.main, 40.0, 1.8, 0.3)
		kit.flash(0.24, VfxMath.hdr(0xffe6b0))
		kit.shake(0.35))
	for shot: Vector3 in [Vector3(-8.4, 0.35, 4.4), Vector3(8.4, 0.5, 4.4), Vector3(-8.4, 1.35, -3.0), Vector3(8.4, 1.5, -3.0), Vector3(-8.4, 2.6, 4.4), Vector3(8.4, 2.75, 4.4)]:
		cue(shot.y, _volley.bind(shot.x, shot.z, gold))
	cue(0.4, func() -> void:
		kit.puff(RAIN, Vector3(0.0, 8.0, -0.5))
		kit.puff(GLINTS, Vector3(0.0, 0.2, 0.0), {"hue": gold}))
## Radiant pillars rise in pairs from the back to the front.
func _pillar(i: int, gold: VfxHue) -> void:
	var beam := kit.own(self, &"pillar")
	var row := i >> 1
	var t0 := 0.12 + row * 0.13
	beam.colors(gold.core, gold.main if row % 2 else kit.hue("M").main, 0.42)
	beam.params = Vector4(1.0, 1.35, 0.6, 0.0)
	beam.position = Vector3((1.0 if i % 2 else -1.0) * (7.6 + row % 2 * 1.5), 0.02, -6.0 + row * 2.4)
	span(t0, LONG, func(_k: float, _dt: float) -> void:
		beam.fade = VfxMath.part(time, t0, t0 + 0.3) * (0.75 + 0.25 * sin(time * 2.0 + i)) * (1.0 - VfxMath.part(time, LONG - 1.8, LONG - 0.2))
		beam.scale = Vector3(maxf(0.95 * VfxMath.out_back(VfxMath.part(time, t0, t0 + 0.5)), 0.001), 10.0, 1.0))
	cue(t0, func() -> void:
		kit.shock(VfxMath.at_height(beam.position, 0.05), 2.0, gold.main * 0.6, 0.6)
		kit.puff(PILLAR, beam.position, {"hue": gold}))
func _volley(x: float, z: float, gold: VfxHue) -> void:
	kit.puff(VOLLEY, Vector3(x, 0.3, z), {"direction": Vector3(-signf(x) * 0.55, 1.0, -0.1), "push": 0.43 if kit.calm else 1.0})
	kit.flare(Vector3(x, 0.6, z), gold.core, gold.main, 1.6, 0.3)
	kit.light(Vector3(x, 1.4, z), gold.main, 18.0, 0.4)
func _lost() -> void:
	span(0.0, LONG, func(_k: float, _dt: float) -> void:
		var amount := 0.68 * VfxMath.smooth(VfxMath.part(time, 0.0, 2.0)) * (1.0 - VfxMath.part(time, LONG - 1.6, LONG))
		kit.dim(amount, VfxMath.hdr(0x05060c), Vector3(0.0, 0.0, 1.0), 0.0 if kit.calm else 1.15))
	cue(0.0, func() -> void:
		kit.shock(Vector3(0.0, 0.05, 1.5), 8.0, VfxMath.hdr(0x8a96b8, 0.5), 1.6, 0.3, VfxMath.hdr(0x2a3350))
		kit.puff(ASH, Vector3(0.0, 7.0, 0.0))
		kit.puff(GROUND, Vector3(0.0, 0.2, 0.0)))
