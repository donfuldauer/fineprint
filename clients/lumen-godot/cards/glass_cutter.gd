# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name GlassCutter
extends RefCounted
## Cuts a picture into panes of stained glass that follow its shapes, and measures the distance to the
## nearest joint, so that the shader can lay lead of any width. It takes about a second and runs on a
## worker thread. Only placeholder paintings need it: cards/tools/export.mjs has cut all others.

const W := 144
const H := 202
const PANE := 12.5
## Smaller pieces join the pane beside them.
const SLIVER := 33

## Color of each pane, and in alpha the distance to the joint.
static func cut(picture: Image) -> Image:
	var small := picture.duplicate() as Image
	small.convert(Image.FORMAT_RGB8)
	small.resize(W, H, Image.INTERPOLATE_TRILINEAR)
	var px := small.get_data()
	var sites: Array[PackedFloat32Array] = []
	var label := _grow(px, sites)
	for i in 2: label = _smooth(label)
	_join_slivers(label)
	var far := _distance(label)
	var out := PackedByteArray()
	out.resize(W * H * 4)
	for i in W * H:
		var s := sites[label[i]]
		out[i * 4] = int(s[2])
		out[i * 4 + 1] = int(s[3])
		out[i * 4 + 2] = int(s[4])
		out[i * 4 + 3] = clampi(int((far[i] * 2 - 0.45) * 24), 0, 255)
	return Image.create_from_data(W, H, false, Image.FORMAT_RGBA8, out)

## Superpixels: panes compete for pixels by color and distance. A site is x, y, r, g, b.
static func _grow(px: PackedByteArray, sites: Array[PackedFloat32Array]) -> PackedInt32Array:
	var odd := false
	var y := PANE / 2
	while y < H:
		var x := PANE if odd else PANE / 2
		while x < W + PANE / 2:
			# The jitter is that of the web version, which works at twice the size.
			var at := Vector2(clampf(x + sin(x * 25.8 + y * 8.2) * 3, 0, W - 1), clampf(y + sin(x * 7.4 + y * 18.6) * 3, 0, H - 1))
			var q := (int(at.y) * W + int(at.x)) * 3
			sites.append(PackedFloat32Array([at.x, at.y, px[q], px[q + 1], px[q + 2]]))
			x += PANE
		y += PANE * 0.88
		odd = not odd
	var label := PackedInt32Array()
	label.resize(W * H)
	var best := PackedFloat32Array()
	best.resize(W * H)
	for turn in 5:
		best.fill(1e12)
		for id in sites.size():
			var s := sites[id]
			var sx := s[0]
			var sy := s[1]
			var r := s[2]
			var g := s[3]
			var b := s[4]
			var x0 := maxi(0, int(sx - PANE * 1.5))
			var x1 := mini(W, ceili(sx + PANE * 1.5))
			for j in range(maxi(0, int(sy - PANE * 1.5)), mini(H, ceili(sy + PANE * 1.5))):
				var i := j * W + x0
				var q := i * 3
				var dy := (j - sy) * (j - sy) * 30.0
				for x in range(x0, x1):
					var dr := px[q] - r
					var dg := px[q + 1] - g
					var db := px[q + 2] - b
					var d := dr * dr + dg * dg * 1.6 + db * db * 0.8 + (x - sx) * (x - sx) * 30.0 + dy
					if d < best[i]:
						best[i] = d
						label[i] = id
					i += 1
					q += 3
		var sums: Array[PackedFloat32Array] = []
		var counts := PackedInt32Array()
		counts.resize(sites.size())
		for id in sites.size(): sums.append(PackedFloat32Array([0, 0, 0, 0, 0]))
		for i in W * H:
			var s := sums[label[i]]
			s[0] += i % W
			s[1] += i / W
			s[2] += px[i * 3]
			s[3] += px[i * 3 + 1]
			s[4] += px[i * 3 + 2]
			sums[label[i]] = s
			counts[label[i]] += 1
		for id in sites.size(): if counts[id]: for k in 5: sites[id][k] = sums[id][k] / counts[id]
	return label

## A majority vote rounds ragged joints.
static func _smooth(from: PackedInt32Array) -> PackedInt32Array:
	var label := from.duplicate()
	var around := PackedInt32Array([-W - 1, -W, -W + 1, -1, 1, W - 1, W, W + 1])
	for y in range(1, H - 1): for x in range(1, W - 1):
		var i := y * W + x
		var own := from[i]
		if own == from[i - 1] and own == from[i + 1] and own == from[i - W] and own == from[i + W]: continue
		var same := 0
		var other := own
		var votes := 0
		for o in around:
			var beside := from[i + o]
			if beside == own: same += 1
			elif beside == other: votes += 1
			elif votes == 0:
				other = beside
				votes = 1
			else: votes -= 1
		if same < 4 and other != own: label[i] = other
	return label

static func _join_slivers(label: PackedInt32Array) -> void:
	var seen := PackedByteArray()
	seen.resize(W * H)
	for start in W * H:
		if seen[start]: continue
		var own := label[start]
		var beside := own
		var part := PackedInt32Array([start])
		seen[start] = 1
		var at := 0
		while at < part.size():
			var i := part[at]
			at += 1
			for j: int in [i - 1 if i % W else -1, i + 1 if i % W < W - 1 else -1, i - W, i + W]:
				if j < 0 or j >= W * H: continue
				if label[j] != own: beside = label[j]
				elif not seen[j]:
					seen[j] = 1
					part.append(j)
		if part.size() < SLIVER: for i in part: label[i] = beside

static func _distance(label: PackedInt32Array) -> PackedFloat32Array:
	var far := PackedFloat32Array()
	far.resize(W * H)
	for i in W * H: far[i] = 0.0 if (i % W < W - 1 and label[i] != label[i + 1]) or (i + W < W * H and label[i] != label[i + W]) else 99.0
	for y in range(1, H): for x in range(1, W - 1):
		var i := y * W + x
		far[i] = minf(far[i], minf(minf(far[i - 1], far[i - W]) + 1, minf(far[i - W - 1], far[i - W + 1]) + 1.414))
	for y in range(H - 2, -1, -1): for x in range(W - 2, 0, -1):
		var i := y * W + x
		far[i] = minf(far[i], minf(minf(far[i + 1], far[i + W]) + 1, minf(far[i + W + 1], far[i + W - 1]) + 1.414))
	# A little blur turns pixel steps into drawn curves.
	var soft := far.duplicate()
	for y in range(1, H - 1): for x in range(1, W - 1):
		var i := y * W + x
		soft[i] = (far[i] * 4 + (far[i - 1] + far[i + 1] + far[i - W] + far[i + W]) * 2 + far[i - W - 1] + far[i - W + 1] + far[i + W - 1] + far[i + W + 1]) / 16
	return soft
