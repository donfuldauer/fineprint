# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name Drift
extends GPUParticles3D
## An endless layer of motes, petals or haze. The process material uses shared/particles/drift.gdshader,
## which works out every place from the clock. The quality tier decides how many there are.

## Particles at the high tier.
@export var count := 32:
	set(value):
		count = value
		_apply()

func _init() -> void:
	lifetime = 60.0
	explosiveness = 1.0
	fixed_fps = 0
	interpolate = false
	cast_shadow = SHADOW_CASTING_SETTING_OFF

func _ready() -> void:
	if not Engine.is_editor_hint():
		var stage := Stage.of(self)
		if stage: stage.quality_changed.connect(_apply)
	_apply()

func _apply() -> void:
	var stage := Stage.of(self) if is_inside_tree() and not Engine.is_editor_hint() else null
	amount = maxi(4, roundi(count * (stage.particles if stage else 1.0)))
