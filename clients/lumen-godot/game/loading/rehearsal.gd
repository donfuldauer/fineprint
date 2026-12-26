# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Rehearsal
extends SubViewport
## Looks at the scene once more, unseen and small, with the edges of the next lower quality. Pipelines
## depend on nothing else that changes when "auto" lowers the quality during a match. Without this the
## picture then stops for seconds on some graphics cards.

## Null when nothing would be different.
static func of(stage: Stage, view: CameraView) -> Rehearsal:
	var lower: String = stage.lower()
	if not stage.adaptive or lower == "" or stage.tiers[lower].msaa == stage.tiers[stage.tier].msaa: return null
	var out := Rehearsal.new()
	out.size = Vector2i(320, 180)
	out.msaa_3d = stage.tiers[lower].msaa
	out.render_target_update_mode = SubViewport.UPDATE_ALWAYS
	var eye := Camera3D.new()
	eye.look_at_from_position(view.position, view.target)
	eye.fov = view.fov
	out.add_child(eye)
	return out
