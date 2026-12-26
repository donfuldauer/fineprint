# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name WarmUp
extends Node3D
## Draws one of everything for a moment behind the loading screen. The renderer then has all its
## pipelines before play begins, and no card or effect stops the picture when it is first seen.

const MATERIALS := "res://ui/materials/"

## await. `at` has to be in the picture. `cover` hides the materials of the interface.
func run(vfx: Vfx, pack: CardPack, sleeves: Array[UiChoice], at: Vector3, cover: Control) -> void:
	position = at
	for file in ResourceLoader.list_directory(MATERIALS):
		if file.get_extension() != "tres": continue
		var patch := ColorRect.new()
		patch.material = load(MATERIALS + file)
		patch.size = Vector2.ONE * 8.0
		patch.show_behind_parent = true
		cover.add_child(patch)
	for sleeve: UiChoice in sleeves: _card().set_sleeve(sleeve.id)
	var status := CardStatus.new()
	status.halo = "playable"
	status.badge = 1
	var styles := {}
	for id: String in pack.cards:
		var face := pack.printed(id)
		CardFactory.relief(face)
		if face.style in styles: continue
		styles[face.style] = true
		for mode: String in ["card", "tile"]:
			var card := _card()
			card.set_face(face)
			card.set_status(status)
			card.set_mode(mode, true)
	await Cards.settle()
	await vfx.warm_up(global_position)
	for card: CardNode in get_children(): Cards.recycle(card)
	queue_free()

func _card() -> CardNode:
	var card := Cards.create()
	add_child(card)
	card.scale = Vector3.ONE * 0.2
	return card
