# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonVent
extends Prop
## A steam vent with a rattling lid. Touched, it blows the lid open.

const BLAST := 0.9

var _hinge := Spring.new(0.12, 210.0, 6.0)
var _blast := 0.0
@onready var _lid: Node3D = $Lid
@onready var _steam: GPUParticles3D = $Steam

func poke(_point: Vector3) -> void:
	place.sfx("prop.water", global_position, {"pan": -0.6, "pitch": 0.6})
	place.sfx("prop.stone", global_position, {"pan": -0.6, "pitch": 1.5, "gain": 0.5})
	_blast = BLAST
	_hinge.v += 26.0
	(place as Neon).power.value[NeonPower.VENT] = 4.0
	($Sparks as Burst).fire()
	($Blast as Burst).fire()

func _process(delta: float) -> void:
	var t := place.time
	_blast = maxf(0.0, _blast - delta)
	_steam.emitting = _blast <= 0.0
	_hinge.target = 1.5 if _blast > 0.0 else 0.12 + 0.05 * maxf(0.0, sin(t * 7.3) * sin(t * 1.9))
	if _hinge.step(delta) < 0.0:
		if _hinge.v < -2.5: place.sfx("prop.stone", global_position, {"pan": -0.6, "pitch": 1.8, "gain": 0.35})
		_hinge.x = 0.0
		_hinge.v *= -0.35
	_lid.rotation.z = minf(_hinge.x, 2.2)
