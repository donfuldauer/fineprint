# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardPose
extends RefCounted
## Where a card is, how it is turned, and its size.

var position: Vector3
var rotation: Quaternion
var scale: float

func _init(at := Vector3.ZERO, turned := flat(), size := 1.0) -> void:
	position = at
	rotation = turned
	scale = size

static func of(node: Node3D) -> CardPose: return CardPose.new(node.position, node.quaternion, node.scale.x)
func copy() -> CardPose: return CardPose.new(position, rotation, scale)
func apply(node: Node3D) -> void:
	node.transform = Transform3D(Basis(rotation).scaled_local(Vector3.ONE * scale), position)

func at(place: Vector3) -> CardPose: return CardPose.new(place, rotation, scale)
func turned(to: Quaternion) -> CardPose: return CardPose.new(position, to, scale)
func sized(to: float) -> CardPose: return CardPose.new(position, rotation, to)

## Face up on the table, top away from the local player, spun by some radians.
static func flat(spin := 0.0) -> Quaternion: return Quaternion.from_euler(Vector3(-PI / 2.0, spin, 0.0))
## Face down on the table.
static func hidden() -> Quaternion: return Quaternion.from_euler(Vector3(PI / 2.0, 0.0, PI))
## Stands up toward the camera.
static func standing(yaw := 0.0) -> Quaternion: return Quaternion(Vector3.RIGHT, -0.93) * Quaternion(Vector3.UP, -yaw)
