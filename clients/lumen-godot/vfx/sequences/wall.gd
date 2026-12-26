# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxWall
extends VfxSweep
## A sheet of light crosses the table from the near edge to the far one.

const FRONT := preload("res://vfx/puffs/sweeps/wall_front.tscn")

var _pulse := 0.0

func _init(on: VfxKit, center: Vector3) -> void:
	super(on, center, 0.95, 1.8)
	var curtain := kit.own(self, &"curtain")
	var foot := kit.own(self, &"glow")
	var main := VfxMath.hdr(0xffb24a, 1.5)
	curtain.colors(VfxMath.hdr(0xffefc4, 2.0), main, 0.7)
	curtain.rotation.x = -0.32
	curtain.scale = Vector3(11.5, 1.95, 1.0)
	foot.colors(main, VfxMath.hdr(0xb04a18), 0.4)
	foot.scale = Vector3(13.0, 1.0, 2.2)
	kit.sfx("sweep")
	kit.shake(0.3)
	span(0.0, 1.8, func(_k: float, _dt: float) -> void: kit.dim(0.38 * VfxMath.part(time, 0.0, 0.2) * (1.0 - VfxMath.part(time, 0.9, 1.7))))
	var sparks := kit.stream(self, FRONT, Vector3(at.x, 0.1, 7.2))
	span(0.0, 1.05, func(k: float, dt: float) -> void:
		var z := lerpf(7.2, -7.6, lerpf(k, VfxMath.in_out(k), 0.35))
		var leave := 1.0 - VfxMath.part(k, 0.85, 1.0)
		curtain.position = Vector3(at.x, 1.9, z)
		curtain.fade = minf(k * 8.0, 1.0) * leave
		foot.position = Vector3(at.x, 0.03, z)
		foot.fade = 0.9 * leave
		sparks.global_position = Vector3(at.x, 0.1, z)
		_pulse += dt
		if _pulse > 0.1:
			_pulse = 0.0
			kit.light(Vector3(at.x, 1.6, z), main, 16.0, 0.3)
		if k == 1.0: sparks.halt())
