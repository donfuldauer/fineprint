# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name StageRig
extends Node3D
## Moves the camera: base pose, eased moves, pointer sway, idle breathing and shake.

## The view of the table in a 16:9 window.
@export var pose_position := Vector3(0, 14.2, 10.6): set = _set_position
@export var pose_target := Vector3(0, 0, 0.9): set = _set_target
@export_range(10, 90) var pose_fov := 36.0: set = _set_fov
## 0 disables sway and breathing.
@export_range(0, 1) var drift := 1.0
@export var camera: Camera3D

## Reduced motion: no sway, no breathing, no shake, and moves are cuts.
var still := false
## Where the pointer is, -1 to 1, up and right are positive.
var pointer := Vector2.ZERO
## Distance between the camera and what it looks at, at most, during the current move.
var reach := 17.2

var _from_position: Vector3
var _from_target: Vector3
var _from_fov := 36.0
var _to_position: Vector3
var _to_target: Vector3
var _to_fov := 36.0
var _progress := 1.0
var _duration := 1.0
var _trauma := 0.0
var _sway := Vector2.ZERO

func _ready() -> void:
	move(pose_position, pose_target, pose_fov, 0.0)
	advance(0.0, 0.0)

func move(to_position: Vector3, to_target: Vector3, to_fov: float, seconds: float) -> void:
	_from_position = pose_position
	_from_target = pose_target
	_from_fov = pose_fov
	_to_position = to_position
	_to_target = to_target
	_to_fov = to_fov
	reach = maxf(pose_position.distance_to(pose_target), to_position.distance_to(to_target))
	_duration = maxf(seconds, 0.001)
	_progress = 0.0 if seconds > 0.0 and not still else 1.0

func shake(amount: float) -> void:
	if not still: _trauma = minf(1.0, _trauma + amount)

func advance(delta: float, time: float) -> void:
	if camera == null: return
	_progress = minf(1.0, _progress + delta / _duration)
	var k := 4.0 * _progress ** 3 if _progress < 0.5 else 1.0 - (-2.0 * _progress + 2.0) ** 3 / 2.0
	pose_position = _from_position.lerp(_to_position, k)
	pose_target = _from_target.lerp(_to_target, k)
	pose_fov = lerpf(_from_fov, _to_fov, k)
	var amount := 0.0 if still else drift
	_sway = _sway.lerp(pointer * amount, 1.0 - exp(-3.0 * delta))
	var at := pose_position
	at.x += _sway.x * 0.35 + sin(time * 0.21) * 0.05 * amount
	at.y += _sway.y * 0.18 + sin(time * 0.17 + 1.0) * 0.05 * amount
	_look(at)
	_trauma = maxf(0.0, _trauma - delta * 1.5)
	var s := _trauma ** 2
	if s > 0.0:
		camera.position += Vector3(_wave(time * 9.0, 1.0) * s * 0.28, _wave(time * 9.0, 2.0) * s * 0.22, 0.0)
		camera.rotate_object_local(Vector3.BACK, _wave(time * 8.0, 3.0) * s * 0.028)

func _look(at: Vector3) -> void:
	camera.position = at
	camera.fov = pose_fov
	var way := pose_target - at
	if way.length_squared() < 1e-6: return
	# Looking straight down there is no up, so north is up.
	var up := Vector3.FORWARD if way.normalized().abs().y > 0.9999 else Vector3.UP
	camera.basis = Basis.looking_at(way, up)

func _wave(t: float, phase: float) -> float:
	return sin(t * 1.7 + phase * 12.9) * 0.5 + sin(t * 3.1 + phase * 4.7) * 0.3 + sin(t * 7.3 + phase) * 0.2

func _set_position(value: Vector3) -> void:
	pose_position = value
	_preview()

func _set_target(value: Vector3) -> void:
	pose_target = value
	_preview()

func _set_fov(value: float) -> void:
	pose_fov = value
	_preview()

func _preview() -> void:
	if Engine.is_editor_hint() and is_node_ready() and camera: _look(pose_position)
