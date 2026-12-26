# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PetStream
extends GPUParticles3D
## Specks that an animal sheds all the time (spray.gdshader), from points on its bones.
## Its process material has to be local to the scene, since it knows the bones.

@export var bones: Array[StringName] = []
## In the frame of each bone.
@export var offset := Vector3.ZERO
@export_group("Per second")
@export var usual := 13.0
## More with the inner light above 0.
@export var blazing := 34.0
## The inner light also scales the whole stream by this share.
@export var scaled := 0.5

func follow(rig: PetRig, glow: float) -> void:
	var spots := PackedVector3Array()
	for bone in bones: spots.append(global_transform.affine_inverse() * rig.spot(bone, offset).origin)
	var look := process_material as ShaderMaterial
	look.set_shader_parameter(&"spots", spots)
	look.set_shader_parameter(&"spot_count", spots.size())
	var rate := (usual + maxf(0.0, glow) * blazing) * (1.0 + glow * scaled)
	look.set_shader_parameter(&"share", clampf(rate * lifetime / amount, 0.0, 1.0))
