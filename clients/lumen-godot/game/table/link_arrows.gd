# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name LinkArrows
extends Node
## Arrows between things on the table. Shows exactly the links it is told and follows both ends.

## func(id: String) -> Vector3, or Vector3.INF for something that isn't on the table.
var place_of: Callable
var vfx: Vfx
## Link as text to { node, from, to }.
var _arrows := {}

func _exit_tree() -> void: show_links([])

## Each link is { from, to, style }.
func show_links(links: Array[Dictionary]) -> void:
	var wanted := {}
	for link in links: wanted["%s %s %s" % [link.style, link.from, link.to]] = link
	for key: String in _arrows.keys():
		if key in wanted: continue
		if is_instance_valid(_arrows[key].node): _arrows[key].node.release()
		_arrows.erase(key)
	for key: String in wanted:
		if key in _arrows: continue
		var link: Dictionary = wanted[key]
		if not (place_of.call(link.from) as Vector3).is_finite() or not (place_of.call(link.to) as Vector3).is_finite(): continue
		_arrows[key] = {"node": vfx.arrow(link.style), "from": link.from, "to": link.to}
		_follow(_arrows[key])

func _process(_delta: float) -> void: for arrow: Dictionary in _arrows.values(): _follow(arrow)

func _follow(arrow: Dictionary) -> void:
	var from: Vector3 = place_of.call(arrow.from)
	var to: Vector3 = place_of.call(arrow.to)
	if from.is_finite() and to.is_finite(): arrow.node.set_ends(from, to)
