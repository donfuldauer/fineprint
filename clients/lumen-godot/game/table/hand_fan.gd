# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name HandFan
extends Node
## The fan of cards before the camera: where each one is, and which one is under the pointer.

## Between the camera and the resting cards.
@export var distance := 9.0
## How much closer the raised card comes.
@export var approach := 1.1
## Size of the raised card compared with the others.
@export var raised_size := 1.5
## Share of the width of the window that the raised card stays in.
@export var clear := 0.51
@export_group("Card size")
@export var wide_size := 1.18
## Fingers need more room.
@export var touch_size := 1.32
@export var tall_size := 1.4

## Set on devices that are used by touch.
var touch := false

## One pose for each card. `focus` is the raised card, or -1.
func poses(camera: Camera3D, count: int, focus: int) -> Array[CardPose]:
	var view := camera.get_viewport().get_visible_rect().size
	var aspect := view.x / view.y
	var half_height := distance * tan(deg_to_rad(camera.fov) / 2.0)
	var tall := TableLayout.is_tall(aspect)
	var size := tall_size if tall else touch_size if touch else wide_size
	var room := minf(half_height * aspect * (1.42 if tall else 0.86), 6.8)
	var step := minf(size * 0.86, room / (count - 1)) if count > 1 else 0.0
	var frame := camera.global_transform
	var facing := frame.basis.get_rotation_quaternion()
	var out: Array[CardPose] = []
	for i in count:
		var k := i - (count - 1) / 2.0
		var spread := k / ((count - 1) / 2.0) if count > 1 else 0.0
		var x := k * step
		if focus >= 0 and i != focus: x += signf(i - focus) * step * 0.34 * maxf(0.0, 1.6 - absi(i - focus) * 0.5)
		if i == focus:
			# Moving toward the camera must not push the raised card off to the side.
			var near := distance - approach - i * 0.05
			var side := x * near / distance
			# The panels in both corners would cover its text.
			var most := half_height * near / distance * aspect * clear - size * raised_size * 0.5
			if not tall and most > 0.0: side = clampf(side, -most, most)
			# The window shows less there. The whole card stays in it, down to its last line.
			var place := Vector3(side, -half_height * near / distance + size * raised_size * 0.725, -near)
			out.append(CardPose.new(frame * place, facing, size * raised_size))
			continue
		var y := -half_height + (0.6 if tall else 0.44) * size - spread * spread * 0.16 * minf(1.0, count / 5.0)
		var spin := -spread * 0.09 * minf(1.0, count / 4.0)
		out.append(CardPose.new(frame * Vector3(x, y, -distance + i * 0.05), facing * Quaternion(Vector3.BACK, spin), size))
	return out

## Index of the card under a point of the viewport, or -1.
func hit(camera: Camera3D, count: int, focus: int, at: Vector2) -> int:
	if count == 0: return -1
	if focus >= 0 and focus < count:
		var raised := poses(camera, count, focus)[focus]
		if _offset(camera, raised, at) < 0.82 and at.y > _top(camera, raised): return focus
	var best := -1
	var nearest := INF
	var resting := poses(camera, count, -1)
	for i in count:
		var pose := resting[i]
		if _offset(camera, pose, at) >= 1.02 or at.y <= _top(camera, pose): continue
		var away := absf(at.x - camera.unproject_position(pose.position).x)
		if away >= nearest: continue
		nearest = away
		best = i
	return best

## Distance to the middle of a card, where 1 is its edge.
func _offset(camera: Camera3D, pose: CardPose, at: Vector2) -> float:
	var middle := camera.unproject_position(pose.position).x
	var edge := camera.unproject_position(pose.position + pose.rotation * Vector3(0.5 * pose.scale, 0, 0)).x
	return absf(at.x - middle) / maxf(0.001, absf(edge - middle))
func _top(camera: Camera3D, pose: CardPose) -> float:
	return camera.unproject_position(pose.position + pose.rotation * Vector3(0, 0.7 * pose.scale, 0)).y
