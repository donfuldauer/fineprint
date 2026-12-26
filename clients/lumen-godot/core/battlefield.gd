# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Battlefield
extends Node3D
## Base of the four places. The root node of battlefields/<id>/<id>.tscn extends this.

## Colors, light and grade. The stage applies it.
@export var mood: Mood
## Only gets ready, far away from the game. Then it leaves alone what all places share.
var backstage := false

## The match announced something.
func react(_event: StageEvent) -> void: pass
## Something clickable is a CollisionObject3D on layer 3 with meta "label" (tooltip text) and a
## method poke(point: Vector3) on it or on its parent.
