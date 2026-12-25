# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## All six card backs. id=one&sleeve=tidal shows one large, id=table shows them as decks.

@onready var table: CardsTable = $Table

var _swaying: Array[CardNode] = []
var _time := 0.0

func _ready() -> void:
	if get_tree().current_scene == self: shot_setup({})

func shot_setup(options: Dictionary) -> void:
	var cards := CardFactory.of(self)
	var id: String = options.get("id", "all")
	(table.get_node(^"Floor") as MeshInstance3D).material_override.albedo_color = Color("#343a48")
	var list := CardFactory.SLEEVES.filter(func(s: Dictionary) -> bool: return id != "one" or s.id == options.get("sleeve", "ember"))
	var screen := get_viewport().get_visible_rect().size
	for i in list.size():
		if id == "table":
			for n in 5:
				var c := cards.create()
				table.add_child(c)
				c.set_sleeve(list[i].id)
				c.position = Vector3(-4 + i * 1.6, 0.04 + n * 0.045, 0.6 + (n % 2) * 0.012)
				c.rotation = Vector3(-PI / 2, 0, (n - 2) * 0.012)
			continue
		var c := cards.create()
		table.hang(c, screen / 2 + Vector2(0 if id == "one" else (i - 2.5) * screen.x * 0.163, 0), screen.y * 0.66 if id == "one" else screen.x * 0.155)
		c.set_sleeve(list[i].id)
		_swaying.append(c)
	await cards.settle()
	_time = 0

func _process(delta: float) -> void:
	_time += delta
	for i in _swaying.size(): _swaying[i].rotation = Vector3(sin(_time * 0.7 + i) * 0.16, sin(_time * 0.9 + i) * 0.3, 0)
