# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Handle
extends Node3D
## A moving part of a prop that holds the clickable body. It passes the click on to the prop.

func poke(point: Vector3) -> void:
	var node := get_parent()
	while node and not node is Prop: node = node.get_parent()
	if node: (node as Prop).poke(point)
