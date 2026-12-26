# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Vfx
extends Node3D
## Effects. vfx/vfx.tscn implements this. Functions marked "await" return when play can go on.

## Kinds: spark ember petal shard smoke dust holy toxic frost arcane blood leaf coin confetti.
## Options: count, power, color, direction.
func burst(_kind: String, _at: Vector3, _options := {}) -> void: pass
## Expanding ground ring. Options: radius, color, duration.
func shockwave(_at: Vector3, _options := {}) -> void: pass
## await. Projectile or beam that resolves when it hits. Options: colors, power.
func bolt(_from: Vector3, _to: Vector3, _options := {}) -> void: pass
## Sparks, dust and light of a combat hit. Does not move the cards.
func impact(_at: Vector3, _direction: Vector3, _power: float) -> void: pass
## Floating number such as "-3". Tones: damage, heal, buff, neutral.
func number(_at: Vector3, _text: String, _tone: String) -> void: pass
## Styles: target, attack, block, stack. Returns a node with set_ends(from, to) and release().
func arrow(_style: String) -> Node3D: return null
## await. Ordinary arrival in the card's colors.
func arrive(_card: CardNode, _at: Vector3, _colors: PackedStringArray, _big: bool) -> void: pass
## await. Full signature sequence. The card starts wherever it is and ends at rest at `at` with the
## orientation and scale it had when called.
func signature(_id: String, _card: CardNode, _at: Vector3, _mine: bool) -> void: pass
## await. Destruction of the whole board, before the cards leave.
func sweep(_id: String, _at: Vector3) -> void: pass
## await. Death of one permanent: drives set_dissolve and particles.
func destroy(_card: CardNode, _colors: PackedStringArray) -> void: pass
## await. The card is exiled.
func banish(_card: CardNode) -> void: pass
## Mana streams from a source to a card. Colors: W U B R G C.
func mana(_from: Vector3, _to: Vector3, _color: String) -> void: pass
## 1 won, -1 lost, 0 neither.
func victory(_result: int) -> void: pass
## await. Draws one of everything for a moment behind the loading screen, so that no shader compiles
## when an effect is first seen. `at` has to be in the picture.
func warm_up(_at: Vector3, _unveil: Unveil = null) -> void: pass
