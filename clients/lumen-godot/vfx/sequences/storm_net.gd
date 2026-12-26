# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxStormNet
extends VfxSweep
## Lightning runs from node to node until the whole table is one net.

const NODES := preload("res://vfx/puffs/sweeps/storm_nodes.tscn")
const COLUMNS := 6
const ROWS := 4

var _cyan := VfxMath.hdr(0x35e0ff, 2.0)
var _pink := VfxMath.hdr(0xff2e9a, 2.0)
var _white := VfxMath.hdr(0xe4f8ff, 3.4)
var _red := VfxMath.hdr(0xff5a2a, 2.0)
## Place, and in w the moment when the net reaches it.
var _nodes := PackedVector4Array()
var _links: Array[Link] = []

class Link:
	var a: Vector3
	var b: Vector3
	var start: float
	var shape: float
	var brush: VfxBrush
	var core: VfxBrush

func _init(on: VfxKit, center: Vector3) -> void:
	super(on, center, 1.25, 2.0)
	_lay_net()
	span(0.0, 1.9, func(_k: float, _dt: float) -> void:
		kit.dim(0.55 * VfxMath.part(time, 0.0, 0.2) * (1.0 - VfxMath.part(time, 1.2, 1.9)), VfxMath.hdr(0x030614)))
	var glow := VfxBrush.new(VfxBrush.Style.ENERGY, _cyan, 0.6)
	var core := VfxBrush.new(VfxBrush.Style.ENERGY, _white, 0.24)
	span(0.0, 0.42, func(k: float, _dt: float) -> void:
		var shape := 2.0 + int(time * 28.0) * 0.41
		var sky := Vector3(at.x + 1.5, 12.0, at.z - 3.0)
		kit.ribbons.lightning(sky, over(0.1), glow.faded(1.0 - k * k), shape, 4)
		kit.ribbons.lightning(sky, over(0.1), core.faded(1.0 - k * k), shape, 0))
	cue(0.0, _light_nodes)
	cue(0.05, func() -> void:
		kit.sfx("sweep")
		kit.light(over(2.5), _cyan, 30.0, 0.9, 0.2)
		kit.flare(over(0.6), _white, _cyan, 3.6, 0.35)
		kit.shock(over(0.05), 9.5, _cyan * 0.7, 0.95, 0.14, VfxMath.hdr(0x2a4cff, 1.2))
		kit.crack_open(at, 2.6, _white, _cyan, 1.5, 1.0)
		kit.shake(0.6)
		kit.flash(0.27, VfxMath.hdr(0xb8f0ff)))
	span(0.18, 1.5, _draw_net)
	cue(0.55, func() -> void: kit.shake(0.4))
func _lay_net() -> void:
	var rand := kit.rand
	for z in ROWS: for x in COLUMNS:
		var p := Vector3((x / (COLUMNS - 1.0) - 0.5) * 14.0 + rand.randf_range(-0.45, 0.45), 0.32, (z / (ROWS - 1.0) - 0.5) * 8.4 + 0.2 + rand.randf_range(-0.4, 0.4))
		var i := _nodes.size()
		_nodes.append(Vector4(p.x, p.y, p.z, 0.22 + Vector2(p.x - at.x, p.z - at.z).length() / 8.5 * 0.5))
		if x: _link(i - 1, i)
		if z: _link(i - COLUMNS, i)
		if x and z and rand.randf() < 0.4: _link(i - COLUMNS - 1, i)
func _link(i: int, j: int) -> void:
	var link := Link.new()
	var a := _nodes[i]
	var b := _nodes[j]
	link.a = Vector3(a.x, a.y, a.z)
	link.b = Vector3(b.x, b.y, b.z)
	link.start = maxf(a.w, b.w) - 0.04
	link.shape = kit.rand.randf()
	link.brush = VfxBrush.new(VfxBrush.Style.ENERGY, _pink if link.shape < 0.32 else _red if link.shape < 0.42 else _cyan, 0.12)
	link.core = VfxBrush.new(VfxBrush.Style.ENERGY, _white, 0.022)
	_links.append(link)
func _light_nodes() -> void:
	var spots: Array[PackedVector4Array] = [PackedVector4Array(), PackedVector4Array()]
	for node in _nodes: spots[int(kit.rand.randf() < 0.3)].append(node)
	for i in 2:
		if spots[i]: kit.puff(NODES, Vector3.ZERO, {"hue": VfxHue.make(_white, _pink if i else _cyan), "count": spots[i].size(), "spot_count": spots[i].size(), "spots": spots[i]})
func _draw_net(_k: float, _dt: float) -> void:
	var tick := int(time * 22.0)
	var fade := 1.0 - VfxMath.part(time, 1.0, 1.5)
	for i in _links.size():
		var link := _links[i]
		if time < link.start or (tick * 13 + i * 7) % 5 == 0: continue
		var fresh := 1.0 + 1.6 * (1.0 - VfxMath.part(time, link.start, link.start + 0.16))
		var shape := link.shape * 9.0 + tick * 0.31
		link.brush.width = 0.12 * fresh
		link.brush.end = link.brush.width
		link.core.width = 0.022 * fresh
		link.core.end = link.core.width
		kit.ribbons.lightning(link.a, link.b, link.brush.faded(fade * 0.5), shape, 2 if fresh > 1.5 else 0, 0.17)
		kit.ribbons.lightning(link.a, link.b, link.core.faded(fade * 0.4), shape, 0, 0.17)
