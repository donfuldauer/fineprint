# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxBell
extends VfxSweep
## A great translucent bell tolls three times. Each ring of sound burns to ash as it runs out.

const ASH := preload("res://vfx/puffs/sweeps/bell_ash.tscn")
const RING := preload("res://vfx/puffs/sweeps/bell_ring.tscn")
const TOLLS: PackedFloat32Array = [0.5, 0.98, 1.46]
const SIZE := 2.0
## Swings around the yoke, not around the lip.
const YOKE := Vector3(0.0, -1.7 * SIZE, 0.0)

var _gold := VfxMath.hdr(0xffd890, 1.9)
var _violet := VfxMath.hdr(0x6a3cb8, 1.1)
var _bell: VfxPiece
var _mouth: VfxPiece
var _ash: VfxPuff

func _init(on: VfxKit, center: Vector3) -> void:
	super(on, center, 1.75, 3.1)
	_bell = kit.own(self, &"bell")
	_mouth = kit.own(self, &"pillar")
	_bell.colors(_gold, _violet)
	_mouth.colors(_gold, _violet, 0.6)
	_mouth.params = Vector4(1.5, 0.75, 0.8, 0.0)
	span(0.0, 3.0, func(_k: float, _dt: float) -> void:
		kit.dim(0.55 * VfxMath.part(time, 0.0, 0.4) * (1.0 - VfxMath.part(time, 2.2, 3.0)), VfxMath.hdr(0x0a0412), Vector3(at.x, 2.4, at.z - 1.0), 0.85))
	cue(1.9, func() -> void: _ash = kit.stream(self, ASH, over(3.6)))
	span(0.0, 2.9, _swing)
	for i in 3: cue(TOLLS[i], _toll.bind(i))
func _swing(k: float, _dt: float) -> void:
	var come := VfxMath.out_cubic(VfxMath.part(time, 0.0, 0.45))
	var go := VfxMath.part(time, 2.0, 2.9)
	var angle := sin((time - 0.02) * PI / 0.48) * 0.36 * VfxMath.part(time, 0.1, 0.5) * (1.0 - VfxMath.part(time, 1.6, 2.6))
	var turn := Basis.from_euler(Vector3(0.12, 0.0, angle), EULER_ORDER_XYZ)
	var p := turn * YOKE + Vector3(at.x, 5.3 + 1.6 * (1.0 - come), at.z + 0.1)
	_bell.transform = Transform3D(turn * Basis.from_scale(Vector3.ONE * SIZE), p)
	_bell.params = Vector4(lerpf(1.1, -0.3, come) + 1.5 * VfxMath.in_cubic(go), 0.0, 0.0, 0.0)
	_bell.fade = come * (1.0 - VfxMath.part(time, 2.6, 2.9))
	_mouth.position = VfxMath.at_height(p, 0.03)
	_mouth.scale = Vector3(1.9, maxf(0.1, p.y), 1.0)
	_mouth.fade = 0.55 * come * (1.0 - go)
	if _ash: _ash.global_position = VfxMath.at_height(p, 3.6)
	if k == 1.0: _ash.halt()
func _toll(i: int) -> void:
	var radius := 7.5 + i * 2.2
	var last := i == 2
	if i != 1: kit.sfx("sweep", {"gain": 1.0 if last else 0.55, "pitch": 0.8 if last else 1.0})
	kit.shock(over(0.05), radius, _gold * (0.62 + i * 0.16), 1.05, 0.15, _violet)
	kit.shock(over(0.05), radius * 0.72, _violet * 0.9, 1.2, 0.3, _violet)
	kit.light(over(2.2), _gold, 40.0 if last else 20.0, 0.7)
	# Ash falls out where the ring has passed.
	kit.puff(RING, over(0.05), {"radius": radius - 0.7, "wave": Vector2(radius, 1.05), "count": pow(radius / 7.5, 1.8)})
	kit.shake(0.25 + i * 0.17)
	kit.flash(0.07 + i * 0.12, VfxMath.hdr(0xffe0a8))
