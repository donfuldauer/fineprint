# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxEntrance
extends VfxAct
## Base of the signature entrances. Beats: anticipation, spectacle, one hard accent, settle. The
## accent always lands on the card.

var rest: VfxRest
var at: Vector3
var low: Vector3

## An unknown id gets the grand entrance in the colors of the card.
static func create(on: VfxKit, id: String, card: VfxRest, mine: bool) -> VfxAct:
	if on.calm: return _still(on, card)
	match id:
		"titan": return VfxTitan.new(on, card)
		"spectral": return VfxSpectral.new(on, card, mine)
		"storm": return VfxStorm.new(on, card)
		"eclipse": return VfxEclipse.new(on, card)
	return VfxGrand.new(on, card)
func _init(on: VfxKit, card: VfxRest, ready_at: float, end: float) -> void:
	super(on, ready_at, end)
	rest = card
	at = card.at
	low = VfxMath.at_height(at, 0.1)
	cue(0.0, func() -> void: kit.sfx("signature.rise", kit.pan(at)))
	at_end(rest.settle)
static func colors_of(card: VfxRest) -> PackedStringArray:
	return card.card.face.colors if card.alive() and card.card.face else PackedStringArray()
## A place above the card.
func over(height: float) -> Vector3: return Vector3(at.x, height, at.z)
## The last fall: from `top` above the table to rest, with a squash that rings out.
func land(t0: float, hit: float, settled_at: float, top: float, lean: float, big := 0.35) -> void:
	span(t0, hit, func(k: float, _dt: float) -> void:
		var e := VfxMath.in_quart(k)
		rest.position = over(lerpf(at.y + top, at.y, e))
		rest.grow(1.0 + big * (1.0 - e))
		rest.tip(lean * (1.0 - e), 0.0))
	span(hit, settled_at, func(k: float, _dt: float) -> void:
		var ring := sin(k * PI * 3.0) * (1.0 - k) * (1.0 - k)
		rest.position = over(at.y + maxf(0.0, ring) * 0.16)
		rest.grow(1.0 - ring * 0.07)
		rest.tip(0.0, ring * 0.05)
		rest.heat(pow(1.0 - k, 3.0) * 0.9)
		if k == 1.0: rest.settle())
## Without motion: the card settles in place inside a slow seal of its colors.
static func _still(on: VfxKit, card: VfxRest) -> VfxAct:
	var act := VfxAct.new(on, 0.7, 1.7)
	var colors := colors_of(card)
	var hue := on.hue_of(colors)
	var seal := on.own(act, &"seal")
	seal.colors(hue.main, hue.deep, 0.7)
	seal.params = Vector4(8.0, 0.0, 0.0, 0.0)
	seal.position = VfxMath.at_height(card.at, 0.04)
	seal.grow(2.2)
	seal.progress = 1.0
	on.sfx("signature.hit", on.pan(card.at))
	act.span(0.0, 0.6, func(k: float, _dt: float) -> void:
		card.position = card.from.lerp(card.at, VfxMath.out_cubic(k))
		if k == 1.0: card.settle())
	act.span(0.0, 1.7, func(k: float, _dt: float) -> void: seal.fade = VfxMath.bump(k, 0.3))
	act.at_end(card.settle)
	VfxPassage.flourish(on, colors[0] if colors else "C", card.at, act, 0.1, true)
	return act
