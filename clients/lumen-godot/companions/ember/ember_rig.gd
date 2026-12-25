# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name EmberRig
extends PetRig
## Ember's live layer: ears, a tail of seven links and a crest that lag behind, and a wag that never stops.

const TAIL := 7

var _ears := [PetSpring.whip(2, 170.0, 9.0), PetSpring.whip(2, 170.0, 9.0)]
var _tail := PetSpring.whip(TAIL, 70.0, 7.0)
var _lift := PetSpring.whip(TAIL, 60.0, 8.0)
var _crest := PetSpring.new(90.0, 6.0)
var _crest_back := PetSpring.new(90.0, 6.0)

func _advance(delta: float) -> void:
	for i in 2:
		var s := 1.0 - 2.0 * i
		# Now and then an ear twitches.
		var flick := maxf(0.0, sin(clock * 0.9 + i * 2.1) - 0.985) * 40.0 * sin(clock * 38.0)
		PetSpring.step_whip(_ears[i], -live.ears * 0.42 + flick * 0.3 + s * rate_turn * 0.05 + s * rate_sway * 0.12, delta)
	var wag := sin(clock * (3.0 + live.wag * 8.0)) * (0.07 + live.wag * 0.17)
	PetSpring.step_whip(_tail, wag - rate_turn * 0.02 - live.sway * 0.4 - rate_x * 0.25, delta)
	PetSpring.step_whip(_lift, sin(clock * 1.7) * 0.04, delta)
	_crest.step(rate_turn * -0.05 + live.sway - rate_x * 0.2 + sin(clock * 3.1) * 0.05, delta)
	_crest_back.step(-0.05, delta)

func _shape() -> void:
	var p := live
	_shift(&"root", p.x, 0.0, p.z)
	_swell(&"root", p.squash * 0.5, -p.squash, p.squash * 0.5)
	_turn(&"hips", p.lean * 0.35, 0.0, -p.sway * 0.5)
	_turn(&"chest", p.lean * 0.65, p.turn * 0.12, -p.sway * 0.6)
	# A deep bow must not push the chin into the ruff.
	_turn(&"head", p.nod - p.lean * 0.55, p.turn * 0.88, -p.tilt + p.sway * 0.4, EULER_ORDER_YXZ)
	_shift(&"head", 0.0, -p.nod * (0.03 if p.nod < 0.0 else 0.05), maxf(0.0, p.nod) * 0.1)
	for i in 2:
		var s := 1.0 - 2.0 * i
		var side := "R" if i else "L"
		var links: Array[PetSpring] = _ears[i]
		var e := links[0].x
		_turn(StringName("ear" + side), -e * 0.5 if e > 0.0 else e * 0.25, s * maxf(0.0, e) * 0.5, -s * (e * 1.25 if e > 0.0 else e * 0.32))
		_turn(StringName("tip" + side), -links[1].x * 0.3, 0.0, -s * links[1].x * 0.8)
	for i in TAIL:
		var bone := StringName("tail%d" % i)
		_turn(bone, _lift[i].x * (0.25 if i else 0.5), -_tail[i].x * 0.4, -_tail[i].x * 0.55)
		var g := p.glow * (0.02 if i < 2 else 0.05) + sin(clock * 5.0 - i) * 0.015
		_swell(bone, g, g, g)
	for bone: StringName in [&"crest0", &"crest1"]: _turn(bone, -_crest_back.x * 0.4, 0.0, _crest.x * 0.6)
	var k := p.glow * 0.45
	_swell(&"crest0", k * 0.5, k, k * 0.5)
