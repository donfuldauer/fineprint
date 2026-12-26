# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PetPose
extends RefCounted
## What an animal does on top of its clips: breath, gaze, mood, a flinch. The names are those of the
## web version's acting. PetRig turns them into bones.

var x := 0.0
var z := 0.0
## Positive is short and wide, negative tall and thin.
var squash := 0.0
## Body: forward, to its left.
var lean := 0.0
var sway := 0.0
## Head: down, to its left shoulder, around.
var nod := 0.0
var tilt := 0.0
var turn := 0.0
## 1 perked, -1 drooping.
var ears := 0.0
var wag := 0.0
## 0 open, 1 closed.
var lid := 0.0
var anger := 0.0
## Inner light: 0 normal, 1 blazing, -1 almost out.
var glow := 0.0
var smile := 0.35
