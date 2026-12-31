# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Formats
extends Resource
## Names and descriptions of the formats that the engine offers. Edit game/data/formats.tres.

## Format id to [name, description].
@export var texts: Dictionary[String, PackedStringArray] = {}

func describe(id: String, least: int, most: int, size := 60) -> UiTypes.FormatInfo:
	var info := UiTypes.FormatInfo.new()
	var text: PackedStringArray = texts.get(id, PackedStringArray([CardPack.words(id), "Rules preset supplied by the engine."]))
	info.id = id
	info.name = text[0]
	info.blurb = text[1]
	info.min_players = least
	info.max_players = most
	info.size = size
	return info
