# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PrintLane
extends SubViewport
## A press that prints one face at a time. The factory keeps a few of them.

var busy := false

## await. The finished layer with mipmaps, premultiplied and in display space.
func print_face(face: CardFace, status: CardStatus) -> Texture2D:
	busy = true
	var name_of_sheet := "Tile" if has_node(^"Tile") else face.style.capitalize()
	var sheet: PrintSheet = get_node_or_null(name_of_sheet)
	if sheet == null: sheet = get_child(0)
	for other: PrintSheet in get_children(): other.visible = other == sheet
	sheet.show_face(face, status)
	render_target_update_mode = SubViewport.UPDATE_ONCE
	await RenderingServer.frame_post_draw
	var printed := PrintedTexture.copy(get_texture())
	busy = false
	return printed
