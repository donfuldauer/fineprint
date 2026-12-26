# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardFace
extends Resource
## Everything needed to paint a card. Built by the game from a view and the pack.

## cardDefId, or a stable key for a face-down card.
@export var id := ""
@export var name := ""
## Braced cost such as "{2}{G}". Empty for lands and tokens.
@export var cost := ""
## "W", "U", "B", "R", "G".
@export var colors := PackedStringArray()
## Upper-case engine types: CREATURE, LAND, INSTANT, ...
@export var types := PackedStringArray()
@export var type_line := ""
@export_multiline var text := ""
@export_multiline var flavor := ""
@export var has_stats := false
@export var power := 0
@export var toughness := 0
## Printed values, so that a changed number can be tinted.
@export var base_power := 0
@export var base_toughness := 0
## -1: none.
@export var loyalty := -1
@export_enum("common", "uncommon", "rare", "mythic") var rarity := "common"
## Slug of an illustration in shared/art.
@export var art := ""
@export_enum("standard", "borderless", "comic", "glass", "retro") var style := "standard"
@export var foil := false
## Color that a land stands for, or "".
@export var land_color := ""
@export var token := false
