# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name WarmUp
extends Node3D
## Draws one of everything for a moment behind the loading screen. The renderer then has all its
## pipelines before play begins, and no card or effect stops the picture when it is first seen.

const MATERIALS := "res://ui/materials/"
const DONE := "user://warm.txt"

## For tests, which have no graphics card: everything counts as new until it is remembered.
static var always := false
## Lines of the file: version and graphics card, then the places that were played with them.
static var _known := PackedStringArray()

## Whether this version runs for the first time with this graphics card.
static func is_first() -> bool: return matters() and _read()[0] != _key()

## Whether this never got ready for this graphics card: the menu, or a job of Backstage.
static func is_new(place: String) -> bool: return matters() and (is_first() or place not in _read())

static func remember(place: String) -> void:
	if not matters() or not is_new(place): return
	_known = PackedStringArray([_key()]) if is_first() else _read()
	_known.append(place)
	if always: return
	var file := FileAccess.open(DONE, FileAccess.WRITE)
	if file != null: file.store_string("\n".join(_known))

## Software renderers are too slow for more than needed, and a headless run draws nothing.
static func matters() -> bool:
	return always or not (DisplayServer.get_name() == "headless" or RenderingServer.get_video_adapter_type() == RenderingDevice.DEVICE_TYPE_CPU)

static func _read() -> PackedStringArray:
	if _known.is_empty(): _known = ("" if always or not FileAccess.file_exists(DONE) else FileAccess.get_file_as_string(DONE)).split("\n")
	return _known

static func _key() -> String:
	return "|".join([ProjectSettings.get_setting("application/config/version"), Engine.get_version_info().string, RenderingServer.get_video_adapter_name(),
		RenderingServer.get_video_adapter_api_version(), RenderingServer.get_current_rendering_driver_name()])

## await. Until that many pictures are drawn.
static func pictures(count: int) -> void: for i in count: await PrintedTexture.drawn()

## await. Draws the materials of the interface behind `cover`.
static func interface(cover: Control, first: bool) -> void:
	for file in ResourceLoader.list_directory(MATERIALS):
		if file.get_extension() != "tres": continue
		var patch := ColorRect.new()
		patch.material = load(MATERIALS + file)
		patch.size = Vector2.ONE * 8.0
		patch.show_behind_parent = true
		cover.add_child(patch)
		if first: await pictures(1)

## await. `at` has to be before a camera. `unveil` is there when all this may take long.
func run(vfx: Vfx, pack: CardPack, sleeves: Array[UiChoice], at: Vector3, unveil: Unveil = null) -> void:
	global_position = at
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
	if unveil != null: unveil.take(self)
	await Cards.settle()
	if unveil != null: await unveil.reveal()
	await vfx.warm_up(global_position, unveil)
	for card: CardNode in get_children(): Cards.recycle(card)
	queue_free()

func _card() -> CardNode:
	var card := Cards.create()
	add_child(card)
	card.scale = Vector3.ONE * 0.2
	return card
