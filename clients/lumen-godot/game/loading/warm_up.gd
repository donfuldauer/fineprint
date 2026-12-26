# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name WarmUp
extends Node3D
## Draws one of everything for a moment behind the loading screen. The renderer then has all its
## pipelines before play begins, and no card or effect stops the picture when it is first seen.

const MATERIALS := "res://ui/materials/"
const DONE := "user://warm.txt"

## Whether this version runs for the first time with this graphics card. Software renderers are too
## slow to look at everything, and a headless run draws nothing.
static func is_first() -> bool:
	if DisplayServer.get_name() == "headless" or RenderingServer.get_video_adapter_type() == RenderingDevice.DEVICE_TYPE_CPU: return false
	return FileAccess.get_file_as_string(DONE) != _key() if FileAccess.file_exists(DONE) else true

static func remember() -> void:
	var file := FileAccess.open(DONE, FileAccess.WRITE)
	if file != null: file.store_string(_key())

static func _key() -> String:
	return "\n".join([ProjectSettings.get_setting("application/config/version"), Engine.get_version_info().string, RenderingServer.get_video_adapter_name(),
		RenderingServer.get_video_adapter_api_version(), RenderingServer.get_current_rendering_driver_name()])

## await. Until that many pictures are drawn.
static func pictures(count: int) -> void: for i in count: await PrintedTexture.drawn()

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
