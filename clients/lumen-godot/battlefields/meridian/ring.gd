# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MeridianRing
extends Node3D
## The broken ring: giant crystals, and shards that orbit between them. The shaders move everything.

const SHARDS := 130
## The low tier has fewer.
const SHARDS_LOW := 60

var _turned := 0.0
@onready var _orbit: MultiMeshInstance3D = $Orbit
@onready var _look: ShaderMaterial = _orbit.material_override

func _ready() -> void:
	var stage := Stage.of(self)
	if stage: stage.quality_changed.connect(_fit)
	_fit()

## `align` pulls every shard upright into one clean circle, 0..1.
func travel(seconds: float, align: float) -> void:
	_turned += seconds
	_look.set_shader_parameter(&"turned", _turned)
	_look.set_shader_parameter(&"align", align)

func _fit() -> void:
	var stage := Stage.of(self)
	var count := SHARDS_LOW if stage and stage.tier == "low" else SHARDS
	_orbit.multimesh.visible_instance_count = count
	_look.set_shader_parameter(&"shown", count)
