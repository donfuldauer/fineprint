# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardNode
extends Node3D
## One card in the scene. The origin is the card centre. In its own frame the card lies in the XY
## plane, 1.0 wide and 1.4 high, front facing +Z, top toward +Y. The game moves, rotates and scales
## this node. The card animates only what is inside it. cards/card.tscn implements this.

var face: CardFace
var status := CardStatus.new()

func set_face(_face: CardFace) -> void: pass
## "card" is the full printed card, "tile" the compact battlefield token (1.0 x 1.0).
func set_mode(_mode: String, _instant := false) -> void: pass
func set_sleeve(_sleeve: String) -> void: pass
func set_status(_status: CardStatus) -> void: pass
## Pointer position on the card, -1..1 each.
func set_pointer(_at: Vector2) -> void: pass
func clear_pointer() -> void: pass
## 0 solid .. 1 burned away. Colors are sRGB here and in set_flash, and may be brighter than white.
func set_dissolve(_amount: float, _color := Color.WHITE) -> void: pass
## 0..1 white-hot flash.
func set_flash(_amount: float, _color := Color.WHITE) -> void: pass
## Physics body of the current shape, on collision layer 2, with meta "card" = this node.
func hit_body() -> CollisionObject3D: return null
