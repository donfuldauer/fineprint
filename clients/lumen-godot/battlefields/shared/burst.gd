# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Burst
extends GPUParticles3D
## A one-shot spray of particles. Its look is the process material (shared/particles/burst.gdshader)
## and the mesh. A burst that is still flying is left alone: another copy fires instead.

var _spares: Array[Burst] = []
var _flying := false

func _init() -> void:
	one_shot = true
	explosiveness = 1.0
	emitting = false
	fixed_fps = 0
	interpolate = false
	cast_shadow = SHADOW_CASTING_SETTING_OFF
	finished.connect(func() -> void: _flying = false)

## Fires at a point in world space, or where the node stands.
func fire(at := Vector3.INF) -> void:
	if at == Vector3.INF: at = global_position
	for burst: Burst in [self] + _spares:
		if not burst._flying: return burst._launch(at)
	var spare := duplicate() as Burst
	add_sibling(spare)
	_spares.append(spare)
	spare._launch(at)

func _launch(at: Vector3) -> void:
	_flying = true
	global_position = at
	restart()
