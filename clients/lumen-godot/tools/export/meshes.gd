# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Saves meshes of an imported GLB as compressed .mesh files beside it, which take half of the space.
## Delete the GLB afterwards. For scenery that is one big mesh and for single quads.
##   godot --headless --path . --script res://tools/export/meshes.gd -- res://x/models/court.glb [Node ...]

func _initialize() -> void:
	var args := OS.get_cmdline_user_args()
	var scene := (load(args[0]) as PackedScene).instantiate()
	for node: MeshInstance3D in scene.find_children("*", "MeshInstance3D", true, false):
		if args.size() > 1 and not args.has(node.name): continue
		(node.mesh as ArrayMesh).shadow_mesh = null # A copy of all positions that saves little.
		var path := args[0].get_base_dir().path_join(node.name.to_snake_case() + ".mesh")
		if ResourceSaver.save(node.mesh, path, ResourceSaver.FLAG_COMPRESS) != OK: quit(1)
		print(path, "  ", FileAccess.get_file_as_bytes(path).size() / 1024, " KB")
	scene.free()
	quit()
