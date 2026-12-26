# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
extends EditorScenePostImport
## Gives the models of Ember and Tock what their shaders paint with. Godot bends a skinned mesh
## before the shader sees it, so the rest pose goes along: CUSTOM1 is the place and CUSTOM2 the
## normal of a vertex at rest. TANGENT is a direction that rest_pose.gdshaderinc can work out again.
## Set as import script of the .glb files.

func _post_import(scene: Node) -> Object:
	for node: MeshInstance3D in scene.find_children("*", "MeshInstance3D"): node.mesh = _dressed(node.mesh as ArrayMesh)
	return scene

func _dressed(mesh: ArrayMesh) -> ArrayMesh:
	var result := ArrayMesh.new()
	result.resource_name = mesh.resource_name
	for i in mesh.get_surface_count():
		var arrays := mesh.surface_get_arrays(i)
		var places: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
		var normals: PackedVector3Array = arrays[Mesh.ARRAY_NORMAL]
		var place := PackedFloat32Array()
		var normal := PackedFloat32Array()
		var tangents := PackedFloat32Array()
		for k in places.size():
			place.append_array([places[k].x, places[k].y, places[k].z])
			normal.append_array([normals[k].x, normals[k].y, normals[k].z])
			var side := _side(normals[k])
			tangents.append_array([side.x, side.y, side.z, 1.0])
		arrays[Mesh.ARRAY_CUSTOM1] = place
		arrays[Mesh.ARRAY_CUSTOM2] = normal
		arrays[Mesh.ARRAY_TANGENT] = tangents
		var flags := Mesh.ARRAY_CUSTOM_RGB_FLOAT << Mesh.ARRAY_FORMAT_CUSTOM1_SHIFT | Mesh.ARRAY_CUSTOM_RGB_FLOAT << Mesh.ARRAY_FORMAT_CUSTOM2_SHIFT
		if arrays[Mesh.ARRAY_CUSTOM0]:
			flags |= mesh.surface_get_format(i) & (Mesh.ARRAY_FORMAT_CUSTOM_MASK << Mesh.ARRAY_FORMAT_CUSTOM0_SHIFT)
		result.add_surface_from_arrays(Mesh.PRIMITIVE_TRIANGLES, arrays, [], {}, flags)
		result.surface_set_material(i, mesh.surface_get_material(i))
		result.surface_set_name(i, mesh.surface_get_name(i))
	return result

## Any direction across the normal. The shader has the same line.
static func _side(n: Vector3) -> Vector3:
	return n.cross(Vector3.RIGHT if absf(n.y) > 0.7 else Vector3.UP).normalized()
