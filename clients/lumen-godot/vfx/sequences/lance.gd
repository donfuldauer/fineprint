# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxLance
extends VfxAct
## The white bolt. It charges, then crosses in a blink and leaves a line of light.

const CHARGE := preload("res://vfx/puffs/strikes/lance_charge.tscn")
const TRAIL := preload("res://vfx/puffs/strikes/trail_w.tscn")
const START := 0.14
const HIT := 0.36

func _init(on: VfxKit, a: Vector3, b: Vector3, power: float) -> void:
	super(on, HIT, 0.72)
	var hue := kit.hue("W")
	var big := 0.8 + clampf(power / 7.0, 0.0, 1.0) * 0.7
	var far := a.distance_to(b)
	var ribbons := kit.ribbons
	var body := VfxBrush.new(VfxBrush.Style.ENERGY, hue.main, 0.05, 0.34 * big).rooted()
	var core := VfxBrush.new(VfxBrush.Style.ENERGY, hue.core, 0.02, 0.13 * big)
	kit.puff(CHARGE, a, {"hue": hue, "to": a})
	kit.flare(a, hue.core, hue.main, 0.9 * big, 0.3)
	var wake: Array[VfxPuff] = []
	cue(START, func() -> void: wake.append(kit.stream(self, TRAIL, a, {"hue": hue})))
	span(START, HIT, func(k: float, _dt: float) -> void:
		var e := VfxMath.in_cubic(k)
		var end := a.lerp(b, minf(e * 1.05, 1.0))
		var start := end - a.direction_to(b) * minf(3.4, far * 0.6) * minf(1.0, e * 3.0)
		if start.distance_to(end) > a.distance_to(end): start = a
		var middle := start.lerp(end, 0.55)
		ribbons.line([start, middle, end], body)
		ribbons.line([middle, end], core)
		wake[0].global_position = end)
	cue(HIT, func() -> void:
		wake[0].halt()
		VfxStrikes.strike(kit, b, "W", power))
	span(HIT, 0.72, func(k: float, _dt: float) -> void:
		ribbons.line([a, a.lerp(b, 0.5), b], VfxBrush.new(VfxBrush.Style.ENERGY, hue.main, 0.12 * (1.0 - k), 0.22 * big * (1.0 - k)).faded((1.0 - k) * 0.6)))
