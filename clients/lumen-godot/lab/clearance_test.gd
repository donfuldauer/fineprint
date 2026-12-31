# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Nothing of a battlefield may cover a place where cards lie: every pile and row of every seat, in
## wide and tall windows, with two to four players.
##   godot --headless --path . --fixed-fps 60 --script res://lab/clearance_test.gd
## Exits with 1 and names what covers which zone.

const PLACES: Array[String] = ["meridian", "neon", "vesper", "ziggurat"]
const ZONES: Array[String] = ["library", "graveyard", "exile", "command"]
## Lower than any card lies.
const LEVEL := 0.065
## Higher things hang over the table and do not touch cards.
const CEILING := 1.0
## Part of the raised edge that every table has, to prove that the measure finds it.
const EDGE := Rect2(8.6, 1.0, 0.8, 1.6)

var _failed := 0

func _initialize() -> void:
	await process_frame
	var zones := _zones()
	_check_apart(zones)
	for place in PLACES: await _check_place(place, zones)
	print("Clearance: ", "ok" if _failed == 0 else "%d failed" % _failed)
	quit(mini(_failed, 1))

func _fail(what: String) -> void:
	_failed += 1
	print("FAILED ", what)

## Name to the rectangle on the table, x and z.
func _zones() -> Dictionary[String, Rect2]:
	var out: Dictionary[String, Rect2] = {}
	for tall: bool in [false, true]:
		for count in [2, 3, 4]:
			var players: Array[Dictionary] = []
			for i: int in count: players.append({"playerId": "PLAYER_%d" % (i + 1)})
			var view := TableView.new({"viewerId": "PLAYER_1", "players": players, "turnInfo": {}, "zones": {
				"battlefield": [], "stack": [], "command": [], "exile": [], "graveyards": {}, "hands": {}}})
			var shape: TableShape = load("res://game/table/tall.tres" if tall else "res://game/table/wide.tres")
			var layout := TableLayout.new(view, "PLAYER_1", tall, shape)
			for p in players:
				var name := "%s, %d players, %s: " % ["tall" if tall else "wide", count, p.playerId]
				for zone in ZONES:
					var pose := layout.pile(p.playerId, zone)
					var size := Vector2(1.0, 1.4) * pose.scale
					out[name + zone] = Rect2(Vector2(pose.position.x, pose.position.z) - size / 2.0, size)
				var a := layout.area(p.playerId)
				var rows := {"creatures": shape.creatures if a.near else shape.far_creatures, "others": shape.others if a.near else shape.far_others}
				for row: String in rows: out[name + row] = Rect2(a.x - a.half, rows[row] - 0.5 * a.scale, a.half * 2.0, a.scale)
	return out

func _check_apart(zones: Dictionary[String, Rect2]) -> void:
	var names := zones.keys()
	for i in names.size():
		for k in range(i + 1, names.size()):
			if names[i].get_slice(" players", 0) == names[k].get_slice(" players", 0) and zones[names[i]].intersects(zones[names[k]]):
				_fail("%s lies on %s" % [names[i], names[k]])

func _check_place(place: String, zones: Dictionary[String, Rect2]) -> void:
	var lab := (load("res://lab/battlefield.tscn") as PackedScene).instantiate()
	lab.id = place
	root.add_child(lab)
	for frame in 30: await process_frame
	var all := EDGE
	for zone: String in zones: all = all.merge(zones[zone])
	var covered: Dictionary[String, float] = {}
	var edge := -INF
	for node: Node in lab.field.find_children("*", "GeometryInstance3D", true, false):
		for part: Array in _parts(node):
			var faces := _low_faces(part[0], part[1], all)
			edge = maxf(edge, _top_over(faces, EDGE))
			for zone: String in zones:
				var top := _top_over(faces, zones[zone])
				if top > LEVEL:
					var name := "%s, %s: covered by %s" % [place, zone, lab.field.get_path_to(node)]
					covered[name] = maxf(top, covered.get(name, 0.0))
	for name in covered: _fail("%s, up to %.2f" % [name, covered[name]])
	if edge <= LEVEL: _fail("%s has no raised edge at %s" % [place, EDGE])
	lab.queue_free()
	await process_frame

## [mesh, transform] of everything solid that a node draws.
func _parts(node: Node) -> Array[Array]:
	var out: Array[Array] = []
	if not (node as Node3D).is_visible_in_tree() or _is_light(node): return out
	if node is MeshInstance3D and node.mesh: out.append([node.mesh, node.global_transform])
	elif node is MultiMeshInstance3D and node.multimesh and node.multimesh.mesh:
		# Without a screen only the whole buffer can be read, not one instance.
		var many: MultiMesh = node.multimesh
		var b := many.buffer
		var stride := 12 + 4 * int(many.use_colors) + 4 * int(many.use_custom_data)
		# Falling petals get their places later, and pass over the cards.
		if b.size() == many.instance_count * stride:
			for i in range(0, b.size(), stride):
				var basis := Basis(Vector3(b[i], b[i + 4], b[i + 8]), Vector3(b[i + 1], b[i + 5], b[i + 9]), Vector3(b[i + 2], b[i + 6], b[i + 10]))
				out.append([many.mesh, node.global_transform * Transform3D(basis, Vector3(b[i + 3], b[i + 7], b[i + 11]))])
	return out

## Halos and shafts of light only brighten what is behind them.
func _is_light(node: GeometryInstance3D) -> bool:
	var mesh: Mesh = node.mesh if node is MeshInstance3D else node.multimesh.mesh if node is MultiMeshInstance3D and node.multimesh else null
	var material := node.material_override
	if not material and node is MeshInstance3D and mesh and mesh.get_surface_count(): material = node.get_active_material(0)
	elif not material and mesh and mesh.get_surface_count(): material = mesh.surface_get_material(0)
	if material is BaseMaterial3D: return material.blend_mode == BaseMaterial3D.BLEND_MODE_ADD
	return material is ShaderMaterial and material.shader and "blend_add" in material.shader.code

## Triangles that reach above the cards somewhere near them.
func _low_faces(mesh: Mesh, at: Transform3D, all: Rect2) -> PackedVector3Array:
	var out := PackedVector3Array()
	var box := at * mesh.get_aabb()
	if box.end.y <= LEVEL or box.position.y >= CEILING or not all.intersects(_flat(box.position, box.end)): return out
	var points := at * mesh.get_faces()
	for i in range(0, points.size(), 3):
		var low := points[i].min(points[i + 1]).min(points[i + 2])
		var high := points[i].max(points[i + 1]).max(points[i + 2])
		if high.y > LEVEL and low.y < CEILING and all.intersects(_flat(low, high), true): out.append_array(points.slice(i, i + 3))
	return out

func _flat(low: Vector3, high: Vector3) -> Rect2: return Rect2(low.x, low.z, high.x - low.x, high.z - low.z)

## The highest point of the triangles inside a rectangle.
func _top_over(faces: PackedVector3Array, zone: Rect2) -> float:
	var top := -INF
	for i in range(0, faces.size(), 3):
		if maxf(faces[i].y, maxf(faces[i + 1].y, faces[i + 2].y)) <= top: continue
		var piece := faces.slice(i, i + 3)
		for side: Plane in [Plane(Vector3.RIGHT, zone.end.x), Plane(Vector3.LEFT, -zone.position.x), Plane(Vector3.BACK, zone.end.y), Plane(Vector3.FORWARD, -zone.position.y)]:
			piece = Geometry3D.clip_polygon(piece, side)
			if piece.is_empty(): break
		for point in piece: top = maxf(top, point.y)
	return top
