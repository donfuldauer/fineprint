# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Turns the instanced nodes of an imported GLB (EXT_mesh_gpu_instancing, which Godot doesn't read)
## into MultiMesh resources beside it. The tint of an instance, or another instanced attribute, goes
## into its custom data, so that the color of a vertex stays free. A second attribute after a comma goes
## into its color.
##   xvfb-run -a godot --path . --script res://tools/export/instances.gd -- res://x/models/foliage.glb [node=_ATTRIBUTE[,_ATTRIBUTE] ...]

func _initialize() -> void:
	if DisplayServer.get_name() == "headless":
		push_error("Headless Godot forgets the data of instances. Use xvfb-run without --headless.")
		return quit(1)
	var args := OS.get_cmdline_user_args()
	var wanted := {}
	for pair in args.slice(1): wanted[pair.get_slice("=", 0)] = pair.get_slice("=", 1)
	var state := GLTFState.new()
	GLTFDocument.new().append_from_file(args[0], state)
	var scene := (load(args[0]) as PackedScene).instantiate()
	for node: Dictionary in state.json["nodes"]:
		var extension: Dictionary = node.get("extensions", {}).get("EXT_mesh_gpu_instancing", {})
		if extension.is_empty(): continue
		var attributes: Dictionary = extension["attributes"]
		var names := str(wanted.get(node["name"], "_COLOR_0")).split(",")
		var custom := names[0]
		var second := names[1] if names.size() > 1 else ""
		var instance := scene.find_child(node["name"], true, false) as MeshInstance3D
		var many := MultiMesh.new()
		many.transform_format = MultiMesh.TRANSFORM_3D
		many.use_custom_data = attributes.has(custom)
		many.use_colors = attributes.has(second)
		many.mesh = instance.mesh
		var at := _floats(state, attributes.get("TRANSLATION", -1))
		var turn := _floats(state, attributes.get("ROTATION", -1))
		var size := _floats(state, attributes.get("SCALE", -1))
		var extra := _floats(state, attributes.get(custom, -1))
		var tint := _floats(state, attributes.get(second, -1))
		var count := int(state.json["accessors"][attributes.values()[0]]["count"])
		@warning_ignore("integer_division")
		var width := extra.size() / count
		many.instance_count = count
		for i in count:
			var place := Transform3D()
			if not turn.is_empty(): place.basis = Basis(Quaternion(turn[i * 4], turn[i * 4 + 1], turn[i * 4 + 2], turn[i * 4 + 3]).normalized())
			if not size.is_empty(): place.basis = place.basis.scaled_local(Vector3(size[i * 3], size[i * 3 + 1], size[i * 3 + 2]))
			if not at.is_empty(): place.origin = Vector3(at[i * 3], at[i * 3 + 1], at[i * 3 + 2])
			many.set_instance_transform(i, place)
			if many.use_custom_data:
				var c := Color.WHITE
				for k in width: c[k] = extra[i * width + k]
				many.set_instance_custom_data(i, c)
			if many.use_colors: many.set_instance_color(i, Color(tint[i * 4], tint[i * 4 + 1], tint[i * 4 + 2], tint[i * 4 + 3]))
		var path := args[0].get_base_dir().path_join((node["name"] as String).to_snake_case() + ".multimesh")
		if ResourceSaver.save(many, path) != OK: quit(1)
		print(path, "  ", count, " instances")
	scene.free()
	quit()

func _floats(state: GLTFState, accessor: int) -> PackedFloat32Array:
	if accessor < 0: return PackedFloat32Array()
	var a: Dictionary = state.json["accessors"][accessor]
	var view: Dictionary = state.json["bufferViews"][a["bufferView"]]
	var width := {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}[a["type"]] as int
	var from := int(view.get("byteOffset", 0)) + int(a.get("byteOffset", 0))
	return state.buffers[view["buffer"]].slice(from, from + int(a["count"]) * width * 4).to_float32_array()
