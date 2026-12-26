# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name RarityGem
extends PrintPart
## A faceted gem in the rarity color. The pictures hold 53 units of the sheet, with their glow.

func show_face(face: CardFace, _status: CardStatus) -> void:
	var texture: Texture2D = load("res://cards/textures/gem_%s.png" % (face.rarity if face.rarity in CardPalette.shared().rarity else "common"))
	($Picture as TextureRect).texture = texture
