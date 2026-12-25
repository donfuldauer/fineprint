# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardActor
extends RefCounted
## A card with somewhere to be. It springs home unless a scripted move holds it.

var card: CardNode
var home := CardPose.new()
## Higher follows its home faster.
var stiffness := 11.0
var _timeline: Timeline
var _held := 0
## Meshes that cast no shadow at the moment.
var _dark: Array[MeshInstance3D] = []

func _init(card_: CardNode, timeline: Timeline) -> void:
	card = card_
	_timeline = timeline

var position: Vector3:
	get: return card.position

func set_home(pose: CardPose, jump := false) -> void:
	home = pose.copy()
	if jump: home.apply(card)

func current() -> CardPose: return CardPose.of(card)

## Cards in the hand float before the camera and must not darken the table.
func cast_shadows(on: bool) -> void:
	if on == _dark.is_empty(): return
	if on:
		for mesh in _dark: mesh.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_ON
		_dark.clear()
		return
	for mesh: MeshInstance3D in card.find_children("*", "MeshInstance3D", true, false):
		if mesh.cast_shadow == GeometryInstance3D.SHADOW_CASTING_SETTING_OFF: continue
		mesh.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
		_dark.append(mesh)

## await. Scripted move. `lift` raises the middle of the path.
func move(to: CardPose, seconds: float, curve := Timeline.ease_both, lift := 0.0) -> void:
	var from := current()
	_held += 1
	await _timeline.run(seconds, func(t: float) -> void:
		if not is_instance_valid(card): return
		var k: float = curve.call(t)
		var place := from.position.lerp(to.position, k)
		place.y += sin(clampf(k, 0.0, 1.0) * PI) * lift
		CardPose.new(place, from.rotation.slerp(to.rotation, clampf(k, 0.0, 1.0)), lerpf(from.scale, to.scale, k)).apply(card))
	_held -= 1

## await. Keeps the spring away while something else drives the card.
func hold(work: Callable) -> void:
	_held += 1
	await work.call()
	_held -= 1

func update(delta: float) -> void:
	if _held > 0: return
	var place := card.position
	var turn := card.quaternion
	var size := card.scale.x
	if place.is_equal_approx(home.position) and turn.is_equal_approx(home.rotation) and is_equal_approx(size, home.scale): return
	var k := 1.0 - exp(-stiffness * delta)
	CardPose.new(place.lerp(home.position, k), turn.slerp(home.rotation, k), lerpf(size, home.scale, k)).apply(card)
