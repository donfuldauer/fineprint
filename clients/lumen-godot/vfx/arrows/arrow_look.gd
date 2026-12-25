# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxArrowLook
extends Resource
## One of the arrow styles. Colors are linear HDR.

@export var color_a := Color.WHITE
@export var color_b := Color.WHITE
## Figure on the shaft and in the reticle.
@export_enum("Target", "Attack", "Block", "Stack") var pattern := 0
@export var width := 0.36
## Height of the curve for each unit of distance.
@export var lift := 0.24
@export var reticle := 0.95
