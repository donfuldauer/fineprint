# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name UiChoice
extends Resource
## Something that the player can put on the table: a battlefield, a companion or a sleeve.

@export var id := ""
@export var name := ""
@export var note := ""
@export var picture: Texture2D
@export var icon := ""
@export var hue := Color("#8b8896")
