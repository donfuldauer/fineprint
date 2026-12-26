# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Stage
extends Node3D
## Camera, light, post-processing and quality. stage/stage.tscn implements this. Every module finds
## it with Stage.of(node).

signal quality_changed

## low, medium, high, ultra.
var tier := "high"
## Pixels of the 3D picture from top to bottom. 0 leaves it to the quality, -1 takes all there are.
var picture_height := 0: set = _set_picture_height
## Multiplier for every particle count, 0.25 to 1.5.
var particles := 1.0
## Honor this everywhere: no shake, no strobing, shorter travel.
var reduced_motion := false
var camera: Camera3D

static func of(node: Node) -> Stage:
	return node.get_tree().get_first_node_in_group(&"stage") as Stage

## Seconds that scripted motion moves on in a frame. After a long frame the picture shows the next
## moment, not one that is far ahead. Tests may hurry.
static func step(delta: float) -> float: return minf(delta, 0.05 * maxf(1.0, Engine.time_scale))

## "auto" measures the frame rate and steps down.
func set_quality(_tier: String) -> void: pass
func apply_mood(_mood: Mood, _seconds := 0.0) -> void: pass
## 0..1. Trauma adds up and decays by itself.
func shake(_trauma: float) -> void: pass
## A brief exposure and chromatic pulse, 0..1.
func flash(_amount: float, _color := Color.WHITE) -> void: pass
## Glides the camera. Zero seconds jumps.
func fly(_position: Vector3, _target: Vector3, _fov: float, _seconds := 0.0) -> void: pass
func _set_picture_height(v: int) -> void: picture_height = v
