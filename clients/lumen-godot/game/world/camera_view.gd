# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CameraView
extends Resource
## A place for the camera that suits every shape of window.

@export var position := Vector3(0, 14.2, 10.6)
@export var target := Vector3(0, 0, 0.9)
@export var fov := 36.0

## The table. A narrow window steps back and widens the view, a tall one also gives up the margins.
func table(aspect: float, hand: bool) -> CameraView:
	var tall := TableLayout.is_tall(aspect)
	var k := sqrt(maxf(1.0, (0.94 if tall else 1.72) / aspect))
	var out := CameraView.new()
	out.target = target
	# A tall window has room to spare below, where the hand is.
	out.target.z += (k - 1.0) * 1.6 + ((0.9 if hand else -1.5) if tall else 0.0)
	out.position = out.target + (position - target) * k
	out.fov = rad_to_deg(2.0 * atan(tan(deg_to_rad(fov / 2.0)) * k))
	return out

## Behind the menus.
func menu(aspect: float) -> CameraView:
	var out: CameraView = duplicate()
	out.position = position * sqrt(maxf(1.0, 1.3 / aspect))
	if aspect < 1.0: out.target.x = 0.0
	return out
