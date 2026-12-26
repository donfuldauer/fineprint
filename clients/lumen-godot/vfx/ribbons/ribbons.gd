# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxRibbons
extends MeshInstance3D
## Camera-facing lines, rebuilt every frame from whatever the running effects draw. Call `line` during
## an update and it exists for that frame. One draw call.

const LIMIT := 5000
const FORMAT := Mesh.ARRAY_CUSTOM_RGBA_FLOAT << Mesh.ARRAY_FORMAT_CUSTOM0_SHIFT \
	| Mesh.ARRAY_CUSTOM_RGBA_FLOAT << Mesh.ARRAY_FORMAT_CUSTOM1_SHIFT \
	| Mesh.ARRAY_CUSTOM_RGBA_FLOAT << Mesh.ARRAY_FORMAT_CUSTOM2_SHIFT

var _mesh := ArrayMesh.new()
var _spots := PackedVector3Array()
var _tangents := PackedVector3Array()
var _strip := PackedFloat32Array()
var _colors := PackedFloat32Array()
var _tints := PackedFloat32Array()
var _index := PackedInt32Array()
var _rand := RandomNumberGenerator.new()

func _ready() -> void:
	mesh = _mesh
	_mesh.custom_aabb = custom_aabb
func begin() -> void:
	for list: Variant in [_spots, _tangents, _strip, _colors, _tints, _index]: list.clear()
func finish() -> void:
	if visible: _mesh.clear_surfaces()
	visible = _index.size() > 0
	if not visible: return
	var arrays := []
	arrays.resize(Mesh.ARRAY_MAX)
	arrays[Mesh.ARRAY_VERTEX] = _spots
	arrays[Mesh.ARRAY_NORMAL] = _tangents
	arrays[Mesh.ARRAY_CUSTOM0] = _strip
	arrays[Mesh.ARRAY_CUSTOM1] = _colors
	arrays[Mesh.ARRAY_CUSTOM2] = _tints
	arrays[Mesh.ARRAY_INDEX] = _index
	_mesh.add_surface_from_arrays(Mesh.PRIMITIVE_TRIANGLES, arrays, [], {}, FORMAT)
func line(points: PackedVector3Array, brush: VfxBrush) -> void:
	var n := points.size()
	var first := _spots.size()
	if n < 2 or first / 2 + n > LIMIT: return
	var kind := brush.style + 0.02 + fposmod(brush.seed, 1.0) * 0.95
	var root := brush.start_alpha if brush.start_alpha >= 0.0 else brush.alpha
	var c := brush.color
	var t := brush.tint
	var along := 0.0
	var round_tip := n > 4 and brush.style != VfxBrush.Style.GLYPH
	for i in n:
		var p := points[i]
		var u := i / float(n - 1)
		var w := lerpf(brush.width, brush.end, u)
		if i: along += p.distance_to(points[i - 1])
		if round_tip and u > 0.86: w *= sqrt(1.0 - pow((u - 0.86) / 0.14, 2.0))
		w = maxf(w, 0.0001)
		var tangent := (points[mini(n - 1, i + 1)] - points[maxi(0, i - 1)]).normalized()
		var a := brush.alpha * lerpf(root, 1.0, minf(u * 2.0, 1.0))
		_spots.append(p)
		_spots.append(p)
		_tangents.append(tangent)
		_tangents.append(tangent)
		_strip.append_array([-1.0, u, along, w, 1.0, u, along, w])
		_colors.append_array([c.r, c.g, c.b, a, c.r, c.g, c.b, a])
		_tints.append_array([t.r, t.g, t.b, kind, t.r, t.g, t.b, kind])
		if i:
			var v := first + i * 2
			_index.append_array([v - 2, v - 1, v, v, v - 1, v + 1])
## A branching discharge. The shape depends only on `shape`, so holding it holds the bolt.
func lightning(from: Vector3, to: Vector3, brush: VfxBrush, shape: float, forks := 2, jag := 0.16) -> void:
	_rand.seed = int(shape * 7919.0) + 17
	var long := from.distance_to(to)
	var n := clampi(roundi(long * 4.0), 6, 40)
	var wild := jag * sqrt(long) * 0.72
	var points := PackedVector3Array()
	var off := Vector3.ZERO
	for i in n + 1:
		var k := i / float(n)
		var hold := pow(maxf(sin(PI * k), 0.0), 0.6)
		off = off * 0.6 + Vector3(_rand.randf_range(-1.0, 1.0), _rand.randf_range(-0.6, 0.6), _rand.randf_range(-1.0, 1.0)) * wild
		points.append(from.lerp(to, k) + off * hold)
	line(points, brush)
	var twigs: Array[Array] = []
	for b in forks:
		var at := points[int(_rand.randf_range(0.15, 0.8) * n)]
		var end := at.lerp(to, _rand.randf_range(0.25, 0.5))
		end += Vector3(_rand.randf_range(-1.0, 1.0), 0.0, _rand.randf_range(-1.0, 1.0)) * long * 0.22
		twigs.append([at, end, _rand.randf() * 9.0])
	for twig in twigs:
		var thin := VfxBrush.new(brush.style, brush.color, brush.width * 0.5, 0.005, brush.tint).faded(brush.alpha * 0.6)
		lightning(twig[0], twig[1], thin, twig[2], 0, jag)
