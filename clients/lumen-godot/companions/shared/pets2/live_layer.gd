# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SkeletonModifier3D
## Movement that no clip can know: breath, gaze, flinches, mood, and what swings along with them. It is
## added to the pose of the clips. Each animal extends this and says what its body does.

const Whip := preload("res://companions/shared/pets2/whip.gd")
const Acting := preload("res://companions/shared/pets2/acting.gd")

@export var acting: Acting

## Live channels, in the units of the clips. The actor writes them each frame.
var shift := Vector2.ZERO
## Positive is short and wide.
var squash := 0.0
var lean := 0.0
var sway := 0.0
var nod := 0.0
var tilt := 0.0
var turn := 0.0
var ears := 0.0
var wag := 0.0
var clock := 0.0
## Reduced motion: jumps are low, and nothing whirls round.
var still := false

## How fast the live channels move, for everything that lags behind.
var _turning := 0.0
var _swaying := 0.0
var _sliding := 0.0
var _last := Vector3.ZERO
var _bones: Dictionary[StringName, int] = {}

func _process_modification_with_delta(delta: float) -> void:
	if delta <= 0.0 or not is_inside_tree(): return
	delta = minf(delta, 0.05)
	var now := Vector3(turn, sway, shift.x)
	var rate := ((now - _last) / delta).clampf(-8.0, 8.0)
	var  k := 1.0 - exp(-30.0 * delta)
	_last = now
	_turning = lerpf(_turning, rate.x, k)
	_swaying = lerpf(_swaying, rate.y, k)
	_sliding = lerpf(_sliding, rate.z, k)
	_move(get_skeleton(), delta)

func _move(_skeleton: Skeleton3D, _delta: float) -> void: pass

func _bone(id: StringName) -> int:
	if not _bones.has(id): _bones[id] = get_skeleton().find_bone(id)
	return _bones[id]

## Adds angles in the order in which the clips were made with them.
func _rotate(id: StringName, by: Vector3, order := EULER_ORDER_XYZ) -> void:
	var skeleton := get_skeleton()
	var  bone := _bone(id)
	var angles := Basis(skeleton.get_bone_pose_rotation(bone)).get_euler(order) + by
	skeleton.set_bone_pose_rotation(bone, Basis.from_euler(angles, order).get_rotation_quaternion())

func _shift(id: StringName, by: Vector3) -> void:
	get_skeleton().set_bone_pose_position(_bone(id), get_skeleton().get_bone_pose_position(_bone(id)) + by)

func _grow(id: StringName, by: Vector3) -> void:
	get_skeleton().set_bone_pose_scale(_bone(id), get_skeleton().get_bone_pose_scale(_bone(id)) + by)

## The table camera looks down: a deep bow would hide the face. Clips have this already.
func _bow() -> float: return _soft(acting.nod + nod) - _soft(acting.nod)
func _soft(angle: float) -> float: return angle * 0.62 if angle > 0.0 else angle
