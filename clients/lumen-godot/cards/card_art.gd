# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardArt
extends RefCounted
## An illustration and what the shaders need of it.

var picture: Texture2D
## White is near.
var depth: Texture2D
## Stained glass: color of each pane and distance to the lead. For pictures that are not cut yet, the
## generic pattern, which holds the centre of each pane instead of its color.
var cells: Texture2D
var generic_cells := false

## The painting that is still to be cut into glass, when a card in that style asks for it.
var uncut: Image

var _cutting := false

## Pictures that are being cut at the moment.
static var in_work := 0

signal cut

## await. Real panes instead of the generic pattern. Needs a second the first time.
func cut_glass() -> void:
	if uncut == null: return
	if _cutting:
		await cut
		return
	_cutting = true
	in_work += 1
	var result: Array[Image] = []
	var picture := uncut
	var task := WorkerThreadPool.add_task(func() -> void: result.append(GlassCutter.cut(picture)), false, "Cut glass")
	while not WorkerThreadPool.is_task_completed(task): await (Engine.get_main_loop() as SceneTree).process_frame
	WorkerThreadPool.wait_for_task_completion(task)
	result[0].generate_mipmaps()
	cells = ImageTexture.create_from_image(result[0])
	generic_cells = false
	uncut = null
	in_work -= 1
	cut.emit()
