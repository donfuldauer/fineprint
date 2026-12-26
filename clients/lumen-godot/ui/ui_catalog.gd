# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name UiCatalog
extends Resource
## What the menus offer besides cards and decks. Edit ui/catalog.tres when something is added.

@export var battlefields: Array[UiChoice] = []
@export var companions: Array[UiChoice] = []
@export var sleeves: Array[UiChoice] = []

static func find(list: Array[UiChoice], id: String) -> UiChoice:
	for c in list: if c.id == id: return c
	return null
