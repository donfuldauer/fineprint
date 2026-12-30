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
	if not stage.adaptive or lower == "": return null
	var next: StageTier = stage.tiers[lower]
	var now: StageTier = stage.tiers[stage.tier]
	if next.msaa == now.msaa and next.smoothing == now.smoothing: return null
	return _new(view, away, next)

## With the current quality, for things that the camera of the game doesn't see.
static func beside(stage: Stage, view: CameraView, away: Vector3) -> Rehearsal: return _new(view, away, stage.tiers[stage.tier])

static func _new(view: CameraView, away: Vector3, level: StageTier) -> Rehearsal:
	var out := Rehearsal.new()
	out.size = Vector2i(320, 180)
	out.msaa_3d = level.msaa
	out.screen_space_aa = level.smoothing
	out.render_target_update_mode = SubViewport.UPDATE_ALWAYS
	var eye := Camera3D.new()
	eye.look_at_from_position(view.position + away, view.target + away)
	eye.fov = view.fov
	out.add_child(eye)
	return out
