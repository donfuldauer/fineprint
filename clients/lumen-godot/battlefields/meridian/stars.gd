# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MeshInstance3D
## Stars at many depths. The low tier shows fewer.

const COUNT := 1300
const COUNT_LOW := 500

func _ready() -> void:
	var stage := Stage.of(self)
	if stage: stage.quality_changed.connect(_fit)
	_fit()

func _fit() -> void:
	var stage := Stage.of(self)
	(get_active_material(0) as ShaderMaterial).set_shader_parameter(&"shown", COUNT_LOW if stage and stage.tier == "low" else COUNT)
