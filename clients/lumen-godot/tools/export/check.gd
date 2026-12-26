# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Loads GLB files the way the importer does and prints what is in them.
##   godot --headless --path . --script res://tools/export/check.gd -- /path/a.glb /path/b.glb

func _initialize() -> void:
	var bad := false
	for path in OS.get_cmdline_user_args():
		var document := GLTFDocument.new()
		var state := GLTFState.new()
		if document.append_from_file(path, state) != OK:
			printerr("cannot read ", path)
			bad = true
			continue
		var scene := document.generate_scene(state)
		print(path)
		bad = not _describe(scene, 1) or bad
		scene.free()
	quit(1 if bad else 0)

func _describe(node: Node, depth: int) -> bool:
	var line := "  ".repeat(depth) + "%s (%s)" % [node.name, node.get_class()]
	var good := true
	if node is Skeleton3D: line += "  %d bones" % (node as Skeleton3D).get_bone_count()
	var mesh: Mesh
	if node is ImporterMeshInstance3D: mesh = (node as ImporterMeshInstance3D).mesh.get_mesh()
	elif node is MeshInstance3D: mesh = (node as MeshInstance3D).mesh
	if mesh != null:
		var triangles := 0
		for i in mesh.get_surface_count():
			var arrays := mesh.surface_get_arrays(i)
			var vertices: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
			var index: Variant = arrays[Mesh.ARRAY_INDEX]
			@warning_ignore("integer_division")
			triangles += (vertices.size() if index == null else (index as PackedInt32Array).size()) / 3
			var channels := PackedStringArray()
			for pair: Array in [[Mesh.ARRAY_NORMAL, "NORMAL"], [Mesh.ARRAY_COLOR, "COLOR"], [Mesh.ARRAY_TEX_UV, "UV"], [Mesh.ARRAY_TEX_UV2, "UV2"], [Mesh.ARRAY_CUSTOM0, "CUSTOM0"], [Mesh.ARRAY_CUSTOM1, "CUSTOM1"], [Mesh.ARRAY_CUSTOM2, "CUSTOM2"], [Mesh.ARRAY_BONES, "BONES"]]:
				if arrays[pair[0]] != null: channels.append(pair[1])
			line += "  [%s] %s" % [mesh.surface_get_material(i).resource_name if mesh.surface_get_material(i) else "", " ".join(channels)]
		line += "  %d triangles, %s" % [triangles, mesh.get_aabb()]
		good = triangles > 0 and mesh.get_aabb().is_finite()
		if not good: line += "  BROKEN"
	print(line)
	for child in node.get_children(): good = _describe(child, depth + 1) and good
	return good
