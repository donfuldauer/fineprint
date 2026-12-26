# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PetPuff
extends Node3D
## One moment of sparks, smoke or a sign: its children are the layers (spray.gdshader). It starts at a
## bone, or where it stands if there is none. While it is still flying, a copy fires instead.

@export var bone: StringName
## In the frame of the bone.
@export var offset := Vector3.ZERO
## Layers start in the frame of the bone. Otherwise only the place is taken from it.
@export var turns_along := false

var _free_at := 0.0
var _copies: Array[PetPuff] = []

func fire(rig: PetRig, clock: float) -> void:
	for puff: PetPuff in [self] + _copies:
		if puff._free_at <= clock: return puff._launch(rig, clock)
	var copy := duplicate() as PetPuff
	add_sibling(copy)
	_copies.append(copy)
	copy._launch(rig, clock)

func _launch(rig: PetRig, clock: float) -> void:
	if bone:
		var at := rig.spot(bone, offset)
		if not turns_along: at.basis = (get_parent() as Node3D).global_basis
		global_transform = at
	for layer: GPUParticles3D in get_children():
		layer.restart()
		_free_at = maxf(_free_at, clock + layer.lifetime)
