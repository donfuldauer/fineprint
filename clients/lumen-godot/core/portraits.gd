# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Portraits
extends RefCounted
## The faces that players can wear. They belong to Lumen, whatever cards are loaded. Both versions read
## clients/lumen/src/portraits.json.

const LIST := "res://shared/data/portraits.json"

static var _names: Dictionary[String, String] = {}

## Id to name. In the order of the picker.
static func names() -> Dictionary[String, String]:
	if _names.is_empty(): for p: Dictionary in JSON.parse_string(FileAccess.get_file_as_string(LIST)): _names[p.id] = p.name
	return _names

static func has(id: String) -> bool: return id in names()
## Slug of its picture.
static func art(id: String) -> String: return "face_" + id if has(id) else ""

## The first of these faces that nobody at the table wears yet, else any free one.
static func pick_free(wishes: PackedStringArray, taken: PackedStringArray) -> String:
	for id in wishes: if has(id) and id not in taken: return id
	for id: String in names(): if id not in taken: return id
	return names().keys()[0]
