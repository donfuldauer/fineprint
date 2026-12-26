# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxSweep
extends VfxAct
## Base of the effects that empty the whole table.

const CALM_ASH := preload("res://vfx/puffs/sweeps/calm_ash.tscn")
const CALM_HUES: Dictionary[String, String] = {"bell": "W", "storm": "U", "horizon": "B"}

var at: Vector3

## bell, storm, horizon. Anything else is a wall of light.
static func create(on: VfxKit, id: String, center: Vector3) -> VfxAct:
	if on.calm: return _still(on, id, center)
	match id:
		"bell": return VfxBell.new(on, center)
		"storm": return VfxStormNet.new(on, center)
		"horizon": return VfxHorizon.new(on, center)
	return VfxWall.new(on, center)
func _init(on: VfxKit, center: Vector3, ready_at: float, end: float) -> void:
	super(on, ready_at, end)
	at = center
func over(height: float) -> Vector3: return Vector3(at.x, height, at.z)
## Without motion: the table dims and one soft ring passes.
static func _still(on: VfxKit, id: String, center: Vector3) -> VfxAct:
	var act := VfxAct.new(on, 0.6, 1.3)
	var hue := on.hue(CALM_HUES.get(id, "W"))
	on.sfx("sweep")
	act.span(0.0, 1.3, func(k: float, _dt: float) -> void: on.dim(0.5 * VfxMath.bump(k, 0.35)))
	act.cue(0.1, func() -> void:
		on.shock(VfxMath.at_height(center, 0.05), 8.0, hue.main, 1.1, 0.3, hue.deep)
		on.puff(CALM_ASH, VfxMath.at_height(center, 0.2)))
	return act
