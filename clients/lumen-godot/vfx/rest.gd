# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxRest
extends RefCounted
## Where a card stood when an effect borrowed it. All card movement of the effects goes through here,
## so a card that is freed half-way does no harm and one that stays ends exactly in place.

var card: CardNode
## Where it ends.
var at: Vector3
## Where it was.
var from: Vector3
## World position, a factor on the resting scale, and a tilt on top of the resting turn.
var position: Vector3: set = _set_position
var size := Vector3.ONE: set = _set_size
var _lean := Basis.IDENTITY
var _basis: Basis
var _over := false

func _init(borrowed: CardNode, to: Vector3) -> void:
	card = borrowed
	at = to
	from = card.global_position
	_basis = card.basis
	position = from
func alive() -> bool:
	return not _over and is_instance_valid(card) and card.is_inside_tree()
func grow(factor: float) -> void:
	size = Vector3.ONE * factor
## Tips the card around the table axes.
func tip(x: float, z: float) -> void:
	var a := Vector2(x, z).length()
	_lean = Basis(Vector3(x / a, 0.0, z / a), a) if a > 1e-5 else Basis.IDENTITY
	_turn()
## Warms a card without washing out its picture.
func heat(amount: float, color := Color.WHITE) -> void:
	if alive(): card.set_flash(clampf(amount * 0.26, 0.0, 1.0), VfxMath.pure(color).linear_to_srgb())
func dissolve(amount: float, color := Color.WHITE) -> void:
	if alive(): card.set_dissolve(amount, color.linear_to_srgb())
## Puts the card back exactly, whatever happened in between. Only once: by the time an afterglow
## ends, the game may use the card again.
func settle(visible := true) -> void:
	if alive():
		card.global_position = at
		card.basis = _basis
		card.set_flash(0.0)
		card.set_dissolve(0.0 if visible else 1.0)
	_over = true
## Another effect takes the card over. It inherits the true rest pose.
func hand_over(next: VfxRest) -> void:
	if alive(): next._basis = _basis
	_over = true
func _set_position(p: Vector3) -> void:
	position = p
	if alive(): card.global_position = p
func _set_size(factor: Vector3) -> void:
	size = factor
	_turn()
func _turn() -> void:
	if alive(): card.basis = _lean * _basis * Basis.from_scale(size)
