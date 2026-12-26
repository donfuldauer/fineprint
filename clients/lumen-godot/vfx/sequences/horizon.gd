# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxHorizon
extends VfxSweep
## A black hole opens over the center and drinks the table.

const PULL := preload("res://vfx/puffs/sweeps/horizon_pull.tscn")
const LAST := preload("res://vfx/puffs/sweeps/horizon_end.tscn")
const END := 2.35

var _eye: Vector3
var _pale := VfxMath.hdr(0xffdcb0, 2.1)
var _violet := VfxMath.hdr(0x7a50ff, 1.6)

func _init(on: VfxKit, center: Vector3) -> void:
	super(on, center, 1.45, 3.0)
	_eye = Vector3(at.x, 1.7, at.z + 0.7)
	cue(0.0, _draw_in)
	span(0.0, 3.0, func(_k: float, _dt: float) -> void:
		kit.dim(0.72 * VfxMath.smooth(VfxMath.part(time, 0.0, 0.6)) * (1.0 - VfxMath.part(time, END, 2.95)), VfxMath.hdr(0x03020c), _eye, 0.95))
	_grow_hole()
	for t: float in [0.4, 0.8, 1.2, 1.6]: cue(t, func() -> void: kit.shake(0.17))
	cue(END, _close)
func _draw_in() -> void:
	kit.sfx("sweep", {"pitch": 0.7})
	for ring: Vector2 in [Vector2(4.0, 0.2), Vector2(7.0, 0.5), Vector2(10.0, 0.8)]:
		kit.puff(PULL, over(0.25), {"radius": ring.x, "to": _eye, "delay": Vector2(ring.y * 0.4, ring.y + 0.7), "layers": {"Wisps": {"delay": Vector2(ring.y * 0.3, ring.y + 0.5)}}})
	kit.light(_eye, _violet, 26.0, 2.3, 1.9)
func _grow_hole() -> void:
	var hole := kit.own(self, &"hole")
	var rays := kit.own(self, &"rays_front")
	var well := kit.own(self, &"glow")
	hole.colors(_pale, _violet)
	hole.position = _eye
	rays.colors(_violet, VfxMath.hdr(0x241470), 0.7)
	well.colors(_violet, VfxMath.hdr(0x1c1060), 0.7)
	well.position = over(0.03)
	span(0.05, END, func(_k: float, _dt: float) -> void:
		var grow := VfxMath.out_back(VfxMath.part(time, 0.05, 0.95), 0.8)
		var fall := VfxMath.in_quart(VfxMath.part(time, END - 0.42, END))
		hole.grow(8.6 * grow * (1.0 - fall))
		hole.params = Vector4(0.5 + 0.2 * sin(time), 1.25, 1.0, -0.22)
		hole.progress = 0.5 + 0.7 * VfxMath.part(time, 0.4, 1.3) + fall
		hole.fade = VfxMath.part(time, 0.05, 0.25)
		if kit.camera: rays.basis = kit.camera.global_basis.orthonormalized()
		rays.position = _eye + Vector3.DOWN * 0.1
		rays.grow(10.0 * grow * (1.0 - fall))
		rays.fade = 0.7 * VfxMath.part(time, 0.2, 0.8)
		well.grow(6.0 * grow)
		well.fade = VfxMath.part(time, 0.2, 0.8) * (1.0 - fall))
func _close() -> void:
	kit.flare(_eye, _pale, _violet, 4.4, 0.45)
	kit.shock(over(0.06), 9.0, VfxMath.hdr(0xa890ff, 1.2), 0.8, 0.14, _violet)
	kit.light(_eye, _violet, 40.0, 0.6)
	kit.puff(LAST, _eye)
	kit.shake(0.5)
	kit.flash(0.24, _violet)
