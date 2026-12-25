# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node
## What the clips say besides the bones. The channels of a performance are tracks of these properties,
## 0 is rest for all of them. Face, light and particles read them after the clips are blended.

## Place of the body, for its shadow.
@export var x := 0.0
@export var y := 0.0
@export var z := 0.0
@export_group("Body")
## Head down.
@export var nod := 0.0
@export var sway := 0.0
## 1 perked, -1 drooping.
@export var ears := 0.0
@export var wag := 0.0
@export_group("Eyes")
## 0 open, 1 closed, negative wide.
@export var lid := 0.0
@export var low := 0.0
@export var anger := 0.0
@export var happy := 0.0
@export var pupil := 0.0
@export var eye_x := 0.0
@export var eye_y := 0.0
@export_group("Mouth")
@export var smile := 0.0
@export var open := 0.0
@export_group("Magic")
## Inner light: 0 normal, 1 blazing, -1 almost out.
@export var glow := 0.0
## Bloom of a flower, spread of wings.
@export var special := 0.0
## 1 melts the body into the ground.
@export var hide := 0.0
## 0..1 how far a performance takes over the gaze.
@export var hold := 0.0
