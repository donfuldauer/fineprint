# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxGrand
extends VfxEntrance
## The entrance of every hero without one of its own, in the colors of the card.

const RISE := preload("res://vfx/puffs/grand/rise.tscn")
const HIT := 1.45

var _hue: VfxHue
var _keys: PackedStringArray

func _init(on: VfxKit, card: VfxRest) -> void:
	super(on, card, 1.95, 2.8)
	var colors := colors_of(card)
	_hue = kit.hue_of(colors)
	_keys = colors.slice(0, 2) if colors else PackedStringArray(["C"])
	cue(0.0, func() -> void: kit.puff(RISE, low, {"hue": _hue, "layers": {"Threads": {"to": over(1.6) - low}}}))
	span(0.0, 1.4, func(_k: float, _dt: float) -> void:
		kit.dim(0.45 * VfxMath.part(time, 0.0, 0.3) * (1.0 - VfxMath.part(time, 1.1, 1.4)), Color.BLACK, at, 0.9))
	_light()
	span(0.0, 0.7, func(k: float, _dt: float) -> void:
		var e := VfxMath.in_out(k)
		rest.position = rest.from.lerp(over(at.y + 1.6), e)
		rest.grow(1.0 + 0.35 * e)
		rest.tip(0.5 * e, sin(k * PI) * 0.35))
	span(0.7, HIT - 0.13, func(k: float, _dt: float) -> void:
		rest.position = over(at.y + 1.6 + 0.45 * VfxMath.smooth(k))
		rest.heat(0.4 * k * k, _hue.core))
	land(HIT - 0.13, HIT, 1.9, 2.05, 0.5)
	cue(HIT, _strike)
func _light() -> void:
	var seal := kit.own(self, &"seal")
	var beam := kit.own(self, &"pillar")
	var rays := kit.own(self, &"rays_front")
	seal.colors(_hue.main, _hue.deep, 0.8)
	seal.params = Vector4(8.0, 0.0, 0.0, 0.0)
	seal.position = over(0.04)
	beam.colors(_hue.core, _hue.main, 0.7)
	beam.params = Vector4(1.0, 1.3, 0.7, 0.0)
	beam.position = over(0.03)
	beam.scale = Vector3(1.15, 7.0, 1.0)
	rays.colors(_hue.main, _hue.deep, 0.7)
	span(0.0, 2.4, func(_k: float, _dt: float) -> void:
		seal.progress = VfxMath.out_cubic(VfxMath.part(time, 0.0, 0.7))
		seal.fade = 1.0 - VfxMath.part(time, HIT + 0.2, 2.4)
		seal.grow(2.5 * (0.7 + 0.3 * VfxMath.out_back(VfxMath.part(time, 0.0, 0.6))) * (1.0 + 0.3 * VfxMath.out_cubic(VfxMath.part(time, HIT, 2.0))))
		beam.fade = 0.8 * VfxMath.part(time, 0.3, 0.9) * (1.0 - VfxMath.part(time, HIT, HIT + 0.5))
		if kit.camera: rays.basis = kit.camera.global_basis.orthonormalized()
		rays.position = Vector3(at.x, 1.5, at.z - 0.5)
		rays.grow(4.4)
		rays.fade = VfxMath.part(time, 0.4, 1.1) * (1.0 - VfxMath.part(time, HIT - 0.1, HIT + 0.3)))
func _strike() -> void:
	kit.sfx("signature.hit", kit.pan(at))
	VfxPassage.slam(kit, at, 1.25)
	for key in _keys: VfxPassage.flourish(kit, key, at, self, HIT, true)
	kit.shock(over(0.05), 5.4, _hue.main * 0.8, 0.8, 0.2, _hue.deep)
	kit.flare(over(0.5), _hue.core, _hue.main, 2.8, 0.4)
	kit.light(over(1.6), _hue.main, 38.0, 0.8)
	kit.flash(0.21, _hue.main)
