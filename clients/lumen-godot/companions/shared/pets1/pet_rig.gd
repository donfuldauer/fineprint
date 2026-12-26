# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PetRig
extends SkeletonModifier3D
## Adds the live pose of an animal to whatever its AnimationPlayer plays: Euler angles, places and
## sizes are summed, bone by bone. An animal's own rig overrides _advance for springs and clockwork,
## and _shape to move its bones.

## Bones that particles and signs start from.
@export var watched: Array[StringName] = []

var live := PetPose.new()
var clock := 0.0
## Reduced motion: smaller jumps, no spins.
var still := false
## How fast the live pose moves, for ears, tails and everything that lags behind.
var rate_x := 0.0
var rate_turn := 0.0
var rate_sway := 0.0

var _last := Vector3.ZERO
var _bones: Dictionary[StringName, int] = {}
var _places: Dictionary[StringName, Transform3D] = {}

## Called once per frame, before the skeleton is posed.
func advance(delta: float, time: float) -> void:
	clock = time
	if delta <= 0.0: return
	var k := 1.0 - exp(-30.0 * delta)
	rate_x = lerpf(rate_x, clampf((live.x - _last.x) / delta, -8.0, 8.0), k)
	rate_turn = lerpf(rate_turn, clampf((live.turn - _last.y) / delta, -8.0, 8.0), k)
	rate_sway = lerpf(rate_sway, clampf((live.sway - _last.z) / delta, -8.0, 8.0), k)
	_last = Vector3(live.x, live.turn, live.sway)
	_advance(delta)

## A point of a bone in world space, as it was drawn last.
func spot(bone: StringName, offset := Vector3.ZERO) -> Transform3D:
	var skeleton := get_skeleton()
	var at: Transform3D = _places.get(bone, skeleton.get_bone_global_pose(_bone(bone)))
	return skeleton.global_transform * at.orthonormalized().translated_local(at.basis.get_scale() * offset)

## A moment of a clip that belongs to the rig, for example a bell that is struck.
func strike(_cue: StringName) -> void: pass
func _advance(_delta: float) -> void: pass
func _shape() -> void: pass

func _process_modification_with_delta(_delta: float) -> void:
	var skeleton := get_skeleton()
	if skeleton == null: return
	_shape()
	if still:
		var root := _bone(&"root")
		skeleton.set_bone_pose_position(root, skeleton.get_bone_pose_position(root) * Vector3(0.3, 0.25, 1.0))
		skeleton.set_bone_pose_rotation(root, Quaternion.IDENTITY)
	for bone in watched: _places[bone] = skeleton.get_bone_global_pose(_bone(bone))

func _bone(bone: StringName) -> int:
	if not _bones.has(bone): _bones[bone] = get_skeleton().find_bone(bone)
	return _bones[bone]
func _turn(bone: StringName, x: float, y: float, z: float, order := EULER_ORDER_XYZ) -> void:
	var skeleton := get_skeleton()
	var i := _bone(bone)
	var angles := Basis(skeleton.get_bone_pose_rotation(i)).get_euler(order) + Vector3(x, y, z)
	skeleton.set_bone_pose_rotation(i, Basis.from_euler(angles, order).get_rotation_quaternion())
func _shift(bone: StringName, x: float, y: float, z: float) -> void:
	var skeleton := get_skeleton()
	var i := _bone(bone)
	skeleton.set_bone_pose_position(i, skeleton.get_bone_pose_position(i) + Vector3(x, y, z))
func _swell(bone: StringName, x: float, y: float, z: float) -> void:
	var skeleton := get_skeleton()
	var i := _bone(bone)
	skeleton.set_bone_pose_scale(i, skeleton.get_bone_pose_scale(i) + Vector3(x, y, z))
