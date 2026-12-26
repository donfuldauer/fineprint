# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PlaceholderLane
extends Node
## Renders the small painting of a card that has no illustration, and its depth.

@onready var _picture: SubViewport = $Picture
@onready var _depth: SubViewport = $Depth
@onready var _picture_canvas: PlaceholderCanvas = $Picture/Canvas
@onready var _depth_canvas: PlaceholderCanvas = $Depth/Canvas

var _turn := 0
var _served := 0

func paint(face: CardFace) -> CardArt:
	var ticket := _turn
	_turn += 1
	while _served != ticket: await PrintedTexture.drawn()
	var painting := PlaceholderPainting.new(face)
	_picture_canvas.strokes = painting.picture
	_depth_canvas.strokes = painting.depth
	_picture.render_target_update_mode = SubViewport.UPDATE_ONCE
	_depth.render_target_update_mode = SubViewport.UPDATE_ONCE
	await PrintedTexture.drawn()
	var art := CardArt.new()
	art.picture = PrintedTexture.copy(_picture.get_texture(), true)
	art.depth = PrintedTexture.copy(_depth.get_texture())
	if DisplayServer.get_name() != "headless": art.uncut = _picture.get_texture().get_image()
	_picture_canvas.strokes = []
	_depth_canvas.strokes = []
	_served += 1
	return art
