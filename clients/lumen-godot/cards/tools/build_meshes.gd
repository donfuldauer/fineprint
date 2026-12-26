# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Makes cards/meshes/card.res and token.res, the bevelled bodies of a card and of a token:
##   godot --headless --path . --script res://cards/tools/build_meshes.gd

const HALF := Vector2(0.5, 0.7)
const RADIUS := 0.055
const CHAMFER := 0.15
const BEVEL := 0.015
const THICK := 0.021

var _points := PackedVector3Array()
var _normals := PackedVector3Array()
var _index := PackedInt32Array()

func _init() -> void:
	for token: bool in [false, true]:
		_points.clear()
		_normals.clear()
		_index.clear()
		_body(token)
		var arrays := []
		arrays.resize(Mesh.ARRAY_MAX)
		arrays[Mesh.ARRAY_VERTEX] = _points
		arrays[Mesh.ARRAY_NORMAL] = _normals
		arrays[Mesh.ARRAY_INDEX] = _index
		var mesh := ArrayMesh.new()
		mesh.add_surface_from_arrays(Mesh.PRIMITIVE_TRIANGLES, arrays)
		# The shader moves the corners and thickens the tile.
		mesh.custom_aabb = AABB(Vector3(-0.51, -0.71, -0.05), Vector3(1.02, 1.42, 0.1))
		ResourceSaver.save(mesh, "res://cards/meshes/%s.res" % ("token" if token else "card"))
	quit()

## Outline at a given inset, counter-clockwise.
func _outline(token: bool, inset: float) -> PackedVector2Array:
	var w := HALF.x - inset
	var h := HALF.y - inset
	var out := PackedVector2Array()
	if token:
		var c := CHAMFER - inset * (2 - sqrt(2.0))
		var d := sqrt(0.5)
		# Each cut corner keeps two softened points so that the rim catches light.
		for p: Array in [
			[w, h - c, 0, -1, -d, d], [w - c, h, d, -d, -1, 0], [-w + c, h, 1, 0, -d, -d], [-w, h - c, d, d, 0, -1],
			[-w, -h + c, 0, 1, d, -d], [-w + c, -h, -d, d, 1, 0], [w - c, -h, -1, 0, d, d], [w, -h + c, -d, -d, 0, 1],
		]:
			out.append(Vector2(p[0] + p[2] * 0.018, p[1] + p[3] * 0.018))
			out.append(Vector2(p[0] + p[4] * 0.018, p[1] + p[5] * 0.018))
		return out
	var r := RADIUS - inset
	for corner in 4:
		var centre := Vector2((w - r) * (1 if corner in [0, 3] else -1), (h - r) * (1 if corner < 2 else -1))
		for i in 7: out.append(centre + Vector2.from_angle((corner + i / 6.0) * PI / 2) * r)
	return out

func _ring(token: bool, inset: float, z: float, out: float, up: float) -> Vector2i:
	var at := _points.size()
	var points := _outline(token, inset)
	var n := points.size()
	for i in n:
		var along := (points[(i + 1) % n] - points[(i + n - 1) % n]).normalized()
		_points.append(Vector3(points[i].x, points[i].y, z))
		_normals.append(Vector3(along.y * out, -along.x * out, up).normalized())
	return Vector2i(at, n)

func _cap(token: bool, z: float, up: float) -> void:
	var ring := _ring(token, BEVEL, z, 0, up)
	var centre := _points.size()
	_points.append(Vector3(0, 0, z))
	_normals.append(Vector3(0, 0, up))
	for i in ring.y:
		var j := (i + 1) % ring.y
		_index.append_array([centre, ring.x + (j if up > 0 else i), ring.x + (i if up > 0 else j)])

func _wall(a: Vector2i, b: Vector2i) -> void:
	for i in a.y:
		var j := (i + 1) % a.y
		_index.append_array([a.x + i, b.x + j, b.x + i, a.x + i, a.x + j, b.x + j])

func _body(token: bool) -> void:
	_cap(token, THICK, 1)
	var rings: Array[Vector2i] = [
		_ring(token, BEVEL, THICK, 0.5, 0.866), _ring(token, BEVEL * 0.28, THICK - BEVEL * 0.3, 0.7071, 0.7071),
		_ring(token, 0, THICK - BEVEL, 1, 0.12), _ring(token, 0, -THICK + BEVEL, 1, -0.12), _ring(token, BEVEL, -THICK, 0.5, -0.866),
	]
	for i in 4: _wall(rings[i], rings[i + 1])
	_cap(token, -THICK, -1)
