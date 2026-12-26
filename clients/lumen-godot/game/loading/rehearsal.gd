# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Rehearsal
extends SubViewport
## Looks at the scene once more, unseen and small, with the edges of the next lower quality. Pipelines
## depend on nothing else that changes when "auto" lowers the quality during a match. Without this the
## picture then stops for seconds on some graphics cards.

## Null when nothing would be different. `away` moves it from the game.
static func of(stage: Stage, view: CameraView, away := Vector3.ZERO) -> Rehearsal:
	var lower: String = stage.lower()
	if not stage.adaptive or lower == "" or stage.tiers[lower].msaa == stage.tiers[stage.tier].msaa: return null
	return _new(view, away, stage.tiers[lower].msaa)

## With the current quality, for things that the camera of the game doesn't see.
static func beside(stage: Stage, view: CameraView, away: Vector3) -> Rehearsal: return _new(view, away, stage.tiers[stage.tier].msaa)

static func _new(view: CameraView, away: Vector3, edges: Viewport.MSAA) -> Rehearsal:
	var out := Rehearsal.new()
	out.size = Vector2i(320, 180)
	out.msaa_3d = edges
	out.render_target_update_mode = SubViewport.UPDATE_ALWAYS
	var eye := Camera3D.new()
	eye.look_at_from_position(view.position + away, view.target + away)
	eye.fov = view.fov
	out.add_child(eye)
	return out
