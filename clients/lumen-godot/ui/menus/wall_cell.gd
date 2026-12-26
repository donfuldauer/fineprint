# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name WallCell
extends UiButton
## A card in the gallery. It is painted when it comes near the visible part of the wall.

var face: CardFace
var _picture: CardPicture

func fill(card: CardFace) -> WallCell:
	face = card
	theme_type_variation = &"Flat"
	named(card.name + ", " + card.type_line)
	return self

func _fit() -> void: custom_minimum_size.y = roundf(size.x * 1.4)
func _notification(what: int) -> void:
	if what == NOTIFICATION_RESIZED: _fit()

func wake() -> void:
	if _picture: return
	_picture = CardPicture.new(face)
	_picture.set_anchors_preset(PRESET_FULL_RECT)
	add_child(_picture)
	_picture.follow_pointer(self, 11.0)

func show_card(card: CardFace) -> void:
	var same := card.style == face.style and card.foil == face.foil
	face = card
	if _picture and not same: _picture.show_face(card)
