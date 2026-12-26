# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Companion
extends Node3D
## Base of the four companions. The root node of companions/<id>/<id>.tscn extends this. About 1.6
## tall, standing on y = 0, facing +Z in its own frame.

## hello, cheer, gasp, taunt, sad, think, win, lose.
func emote(_kind: String) -> void: pass
func poke(_point := Vector3.ZERO) -> void: pass
func look_toward(_target: Vector3) -> void: pass
func look_around() -> void: pass
func react(_event: StageEvent) -> void: pass
