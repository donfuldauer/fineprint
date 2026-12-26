# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PlaceholderPainting
extends RefCounted
## A finished little painting for a card without an illustration: layered scenery in the card's colors
## with a subject for its type. The same card always gets the same picture. Depth is painted alongside.

const W := 512.0
const H := 717.0
const SKY := {
	"W": ["#5f86b5", "#e9c68e", "#fff0c9", "#fff3cf", "#c9b494", "#3d3140", "#ffe9a8"],
	"U": ["#081a3c", "#1d5f9e", "#7fd0ea", "#d5f6ff", "#2f6f9f", "#06142c", "#8fe6ff"],
	"B": ["#120a20", "#4a2561", "#c06a8f", "#f5c9d8", "#533264", "#0b0612", "#d49bff"],
	"R": ["#25080f", "#a5301a", "#ffb04d", "#ffe2a0", "#7e2a1f", "#160609", "#ffb24a"],
	"G": ["#0c2a26", "#3e8453", "#e8f0a0", "#fbffd2", "#3f7a53", "#07170f", "#dcff8f"],
	"C": ["#1b222e", "#66788c", "#dfe6ea", "#ffffff", "#69788a", "#12161d", "#cfe6ff"],
	"M": ["#1e1236", "#9a5a3c", "#ffe1a0", "#fff2c8", "#80604c", "#150e18", "#ffd980"],
}
const Stroke := PlaceholderCanvas.Stroke

var picture: Array[Stroke] = []
var depth: Array[Stroke] = []

var _face: CardFace
var _hue := ""
var _sky: Array[Color] = []
var _light: Color
var _far: Color
var _near: Color
var _spark: Color
var _flip := 1.0
var _hash := 0

static var _halo: Texture2D
static var _soft: Texture2D

func _init(face: CardFace) -> void:
	_face = face
	_seed(face.art + "|" + face.name)
	var hues := CardPalette.hues(face)
	_hue = hues[0]
	var one: Array = SKY[hues[0]].map(func(c: String) -> Color: return Color(c))
	var two: Array = SKY[hues[-1]].map(func(c: String) -> Color: return Color(c))
	var mixed := hues.size() > 1
	_sky = [one[0], one[1].lerp(two[1], 0.55) if mixed else one[1], two[2]]
	_light = one[3].lerp(two[3], 0.5)
	_far = one[4].lerp(two[4], 0.5)
	_near = one[5].lerp(two[5], 0.5)
	_spark = two[6]
	if _halo == null:
		_halo = _falloff([1.0, 0.35, 0.0], [0.0, 0.35, 1.0])
		_soft = _falloff([1.0, 0.0], [0.0, 1.0])
	_paint_sky()
	_paint_land()
	_paint_subject()
	_paint_front()

# --- random numbers, the same as in the web version

func _seed(text: String) -> void:
	_hash = (1779033703 ^ text.length()) & 0xffffffff
	for i in text.length():
		_hash = ((_hash ^ text.unicode_at(i)) * 3432918353) & 0xffffffff
		_hash = ((_hash << 13) | (_hash >> 19)) & 0xffffffff

func _random() -> float:
	_hash = ((_hash ^ (_hash >> 16)) * 2246822507) & 0xffffffff
	_hash = ((_hash ^ (_hash >> 13)) * 3266489909) & 0xffffffff
	_hash ^= _hash >> 16
	return _hash / 4294967296.0

func _pick(low: float, high: float) -> float:
	return low + (high - low) * _random()

# --- brushes

static func _falloff(values: Array[float], stops: Array[float]) -> Texture2D:
	var image := Image.create_empty(128, 128, false, Image.FORMAT_RGBA8)
	for y in 128: for x in 128:
		var r := Vector2(x - 63.5, y - 63.5).length() / 64
		var v := 0.0
		for i in stops.size() - 1:
			if r >= stops[i] and r < stops[i + 1]: v = remap(r, stops[i], stops[i + 1], values[i], values[i + 1])
		image.set_pixel(x, y, Color(v, v, v, v))
	return ImageTexture.create_from_image(image)

static func _wash(color: Color, alpha: float) -> Color:
	return Color(color.r * alpha, color.g * alpha, color.b * alpha, alpha)

## Colors from one place to another.
class Ramp:
	var from: Vector2
	var to: Vector2
	var texture: Texture2D
	func _init(a: Vector2, b: Vector2, stops: Array[Color], places: Array[float] = []) -> void:
		from = a
		to = b
		var gradient := Gradient.new()
		gradient.colors = PackedColorArray(stops)
		if places.is_empty(): for i in stops.size(): places.append(float(i) / (stops.size() - 1))
		gradient.offsets = PackedFloat32Array(places)
		var image := Image.create_empty(128, 1, false, Image.FORMAT_RGBA8)
		for x in 128:
			var c := gradient.sample(x / 127.0)
			image.set_pixel(x, 0, Color(c.r * c.a, c.g * c.a, c.b * c.a, c.a))
		texture = ImageTexture.create_from_image(image)
	func uvs(points: PackedVector2Array) -> PackedVector2Array:
		var out := PackedVector2Array()
		var along := to - from
		for p in points: out.append(Vector2(0.5 / 128 + (p - from).dot(along) / along.length_squared() * 127 / 128, 0.5))
		return out

func _down(y0: float, y1: float, stops: Array[Color]) -> Ramp:
	return Ramp.new(Vector2(0, y0), Vector2(0, y1), stops)

func _add(on: Array[Stroke], points: PackedVector2Array, fill: Variant, uvs := PackedVector2Array(), texture: Texture2D = null) -> void:
	# An outline that crosses itself is cut into simple ones.
	var parts: Array[PackedVector2Array] = [points]
	if Geometry2D.triangulate_polygon(points).is_empty() and uvs.is_empty(): parts = Geometry2D.offset_polygon(points, 0.05)
	for part in parts:
		if part.size() < 3: continue
		var s := Stroke.new()
		s.points = part
		if fill is Ramp:
			s.texture = (fill as Ramp).texture
			s.uvs = (fill as Ramp).uvs(part)
		else:
			s.color = fill
			s.uvs = uvs
			s.texture = texture
		on.append(s)

func _layer(paths: Array[PackedVector2Array], fill: Variant, z: float, see := 1.0) -> void:
	for p in paths:
		_add(picture, p, fill)
		_add(depth, p, _wash(Color(z, z, z), see))

## Adds light around a point.
func _glow(at: Vector2, r: float, color: Color, k := 1.0) -> void:
	_add(picture, _box(at - Vector2(r, r), Vector2(r, r) * 2), Color(color.r * k, color.g * k, color.b * k, 0), [Vector2.ZERO, Vector2.RIGHT, Vector2.ONE, Vector2.DOWN], _halo)

func _line(points: PackedVector2Array, width: float, color: Color) -> void:
	for part in _band(points, width): _add(picture, part, color)

## Outline of a thick line. A line that comes back to its start is made of two halves.
static func _band(points: PackedVector2Array, width: float) -> Array[PackedVector2Array]:
	var parts := Geometry2D.offset_polyline(points, width / 2, Geometry2D.JOIN_ROUND, Geometry2D.END_BUTT)
	if not parts.any(Geometry2D.is_polygon_clockwise): return parts
	var half := points.size() / 2
	return Geometry2D.offset_polyline(points.slice(0, half + 1), width / 2) + Geometry2D.offset_polyline(points.slice(half), width / 2)

static func _box(at: Vector2, size: Vector2) -> PackedVector2Array:
	return [at, at + Vector2(size.x, 0), at + size, at + Vector2(0, size.y)]

func _ellipse(at: Vector2, r: Vector2, lean := 0.0) -> PackedVector2Array:
	var out := PackedVector2Array()
	for i in 40: out.append(at + (Vector2.from_angle(i * TAU / 40) * r).rotated(lean))
	return out

## Reads an SVG path of M, L, C, Q, H and Z in absolute numbers. One outline per M.
func _path(text: String) -> Array[PackedVector2Array]:
	var out: Array[PackedVector2Array] = []
	var now := PackedVector2Array()
	for m in RegEx.create_from_string("([MLCQHZ])([^MLCQHZ]*)").search_all(text):
		var n := m.get_string(2).strip_edges().replace(",", " ").split_floats(" ", false)
		var p := PackedVector2Array()
		for i in range(0, n.size() - 1, 2): p.append(Vector2(n[i], n[i + 1]))
		match m.get_string(1):
			"M":
				if now.size() > 1: out.append(now)
				now = [p[0]]
			"L": now.append(p[0])
			"H": now.append(Vector2(n[0], now[-1].y))
			"C":
				var a := now[-1]
				for i in range(1, 13): now.append(a.bezier_interpolate(p[0], p[1], p[2], i / 12.0))
			"Q":
				var a := now[-1]
				for i in range(1, 11): now.append(a.lerp(p[0], i / 10.0).lerp(p[0].lerp(p[1], i / 10.0), i / 10.0))
	if now.size() > 1: out.append(now)
	return out

## A shape with light behind it and along its lit edge.
func _rimmed(paths: Array[PackedVector2Array], fill: Variant, z: float) -> void:
	for p in paths:
		var outline := p if not Geometry2D.is_polygon_clockwise(p) else _reversed(p)
		var before := 0.0
		for i in 9:
			var d := 26.0 - i * 3.0
			var want := 0.9 * (1 - _bell(d / 12))
			for ring in Geometry2D.offset_polygon(outline, d, Geometry2D.JOIN_ROUND): _add(picture, ring, _wash(_light, (want - before) / (1 - before)))
			before = want
	_layer(paths, fill, z)
	for p in paths:
		var moved := Transform2D(0, Vector2(-2.5 * _flip, 2)) * p
		for core in Geometry2D.offset_polygon(moved if not Geometry2D.is_polygon_clockwise(moved) else _reversed(moved), -2.5):
			for edge in _minus(p, core): _add(picture, edge, _wash(_light, 0.75))

## What is left of a shape without its core. A ring is cut in two, because a polygon has no holes.
static func _minus(shape: PackedVector2Array, core: PackedVector2Array) -> Array[PackedVector2Array]:
	var left := Geometry2D.clip_polygons(shape, core)
	if not left.any(Geometry2D.is_polygon_clockwise): return left
	var middle := Vector2.ZERO
	for p in core: middle += p / core.size()
	var out: Array[PackedVector2Array] = []
	for side: PackedVector2Array in [_box(middle - Vector2(2000, 1000), Vector2(2000, 2000)), _box(middle - Vector2(0, 1000), Vector2(2000, 2000))]:
		for half in Geometry2D.intersect_polygons(shape, side):
			for part in Geometry2D.clip_polygons(half, core): if not Geometry2D.is_polygon_clockwise(part): out.append(part)
	return out

func _reversed(points: PackedVector2Array) -> PackedVector2Array:
	var out := points.duplicate()
	out.reverse()
	return out

static func _bell(x: float) -> float:
	return 1 / (1 + exp(-1.7 * x))

# --- the picture

func _paint_sky() -> void:
	var all := _box(Vector2.ZERO, Vector2(W, H))
	_add(picture, all, _down(0, H * 0.72, _sky))
	_add(depth, all, _down(0, H, [Color("#080808"), Color("#404040")]))
	var sun := Vector2(W * _pick(0.36, 0.64), 0)
	sun.y = H * _pick(0.24, 0.34)
	var r := _pick(50, 92)
	# Brushed clouds: many soft strokes that thicken away from the light.
	for i in 210:
		var y := H * pow(_random(), 1.2) * 0.75
		var at := Vector2(_random() * W, y)
		var size := Vector2(_pick(50, 210), 0)
		size.y = _pick(4, 22)
		var close := exp(-at.distance_to(sun) / 190)
		var lean := Transform2D((at.x - sun.x) * 0.0006 + _pick(-0.12, 0.12), at)
		var c := _light if _random() < 0.35 + close * 0.6 else _sky[0] if _random() < 0.5 else _sky[1]
		_add(picture, lean * _box(-size, size * 2), _wash(c, 0.05 + close * 0.15), [Vector2.ZERO, Vector2.RIGHT, Vector2.ONE, Vector2.DOWN], _soft)
	_glow(sun, 330, _sky[2], 0.65)
	if _hue in ["B", "U", "C"]:
		var disc := _ellipse(sun, Vector2(r, r))
		_add(picture, disc, _down(sun.y - r, sun.y + r, [_light, _light.lerp(_sky[1], 0.45)]))
		for i in 14:
			var at := Vector2(sun.x + _pick(-r, r), 0)
			at.y = sun.y + _pick(-r, r)
			for part in Geometry2D.intersect_polygons(_ellipse(at, Vector2.ONE * _pick(4, r * 0.35)), disc): _add(picture, part, _wash(_sky[1], 0.16))
		return
	_glow(sun, r * 1.7, Color.WHITE)
	for i in 26:
		var t := _random() * 6.3
		var w := _pick(0.012, 0.05)
		var l := _pick(240, 620)
		var ray: PackedVector2Array = [sun, sun + Vector2.from_angle(t - w) * l, sun + Vector2.from_angle(t + w) * l]
		var uvs := PackedVector2Array()
		for p in ray: uvs.append((p - sun) / l * 0.5 + Vector2(0.5, 0.5))
		_add(picture, ray, Color(_light.r * 0.2, _light.g * 0.2, _light.b * 0.2, 0), uvs, _soft)

## Four receding layers of terrain. Haze grows with distance.
func _paint_land() -> void:
	_flip = -1.0 if _random() < 0.5 else 1.0
	for n in 4:
		var k := n / 3.0
		var base := H * (0.47 + n * 0.095)
		var z := 0.26 + n * 0.12
		var color := _far.lerp(_sky[2], 0.42 * (1 - k)).lerp(_near, k * 0.86)
		var ridge: PackedVector2Array = [Vector2(-10, H)]
		var steps := 9 if _hue in ["R", "U", "C"] else 26
		var phase := _random() * 9
		for i in steps + 1:
			var x := float(i) / steps * (W + 20) - 10
			var valley := pow(absf(x / W - 0.5) * 2, 1.5) * (90 - n * 8)
			var jag := (-1.0 if i % 2 else 0.2) * _pick(40, 105) * (1 - k * 0.45) if steps < 12 else sin(i * 0.5 + phase) * 17 + _pick(-6, 6)
			ridge.append(Vector2(x, base - valley + jag))
		ridge.append(Vector2(W + 10, H))
		_layer([ridge], _down(base - 130, base + 150, [color.lerp(_light, 0.24 * (1 - k)), color, color.lerp(_sky[2], 0.3 * (1 - k))]), z)
		var posts: Array[PackedVector2Array] = []
		for i in 4 + n * 2:
			# Structures keep to the sides so that the subject stays clear.
			var x := W / 2 + (1 if i % 2 else -1) * _pick(0.17 + k * 0.1, 0.56) * W
			var y := base - pow(absf(x / W - 0.5) * 2, 1.5) * 70 + 28
			var h := _pick(70, 190) * (0.65 + k * 0.75)
			_post(posts, x, y, h, h * _pick(0.09, 0.15))
		_layer(posts, _down(base - 190, base + 40, [color.lerp(_near, 0.18), color.lerp(_near, 0.35)]), z + 0.03)
		# Mist between layers.
		var clear := Color(_sky[2], 0)
		_add(picture, _box(Vector2(0, base - 10), Vector2(W, 120)), _down(base - 10, base + 110, [clear, Color(_sky[2], 0.34 * (1 - k * 0.8)), clear]))

func _post(to: Array[PackedVector2Array], x: float, y: float, h: float, w: float) -> void:
	match _hue:
		"G":
			to.append_array(_path("M%f %fQ%f %f %f %fL%f %fQ%f %f %f %f" % [x - w * 0.3, y, x, y - h * 0.5, x - w * 0.15, y - h, x + w * 0.15, y - h, x + w * 0.2, y - h * 0.5, x + w * 0.5, y]))
			for q in 9:
				var at := Vector2(x + _pick(-1, 1) * w * 2.2, 0)
				at.y = y - h * _pick(0.75, 1.15)
				var r := Vector2(w * _pick(0.8, 1.7), 0)
				r.y = w * _pick(0.4, 0.9)
				to.append(_ellipse(at, r))
		"B": _branch(to, Vector2(x, y), -1.57 + _pick(-0.15, 0.15), h, w * 0.4, 3)
		"W", "M":
			to.append(_box(Vector2(x - w * 0.5, y - h * 0.7), Vector2(w, h)))
			to.append([Vector2(x - w * 0.72, y - h * 0.7), Vector2(x, y - h * 1.18), Vector2(x + w * 0.72, y - h * 0.7)])
		_:
			var lean := _pick(-0.25, 0.25) * h
			to.append([Vector2(x - w * 0.8, y), Vector2(x + lean * 0.7 - w * 0.6, y - h * 0.7), Vector2(x + lean, y - h), Vector2(x + lean * 0.8 + w * 0.6, y - h * 0.62), Vector2(x + w * 0.9, y)])

func _branch(to: Array[PackedVector2Array], at: Vector2, t: float, l: float, w: float, deep: int) -> void:
	var end := at + Vector2.from_angle(t) * l
	to.append([at - Vector2(w, 0), end, at + Vector2(w, 0)])
	if deep: for o: float in [-0.55, 0.5]: _branch(to, at.lerp(end, 0.55), t + o + _pick(-0.2, 0.2), l * 0.55, w * 0.5, deep - 1)

## Dark sprigs at the lower corners frame the picture. Sparks float over everything.
func _paint_front() -> void:
	for side: float in [-1.0, 1.0]:
		var fill := _down(H * 0.68, H, [_near.lerp(_sky[1], 0.2), _near])
		for i in 16:
			var x := W / 2 + side * _pick(0.24, 0.56) * W
			var h := _pick(90, 260)
			var t := -1.57 + side * _pick(-0.5, 0.15)
			var w := _pick(5, 14)
			var tip := Vector2(x + cos(t) * h, H * 0.98 + sin(t) * h)
			_layer(_path("M%f %fQ%f %f %f %fQ%f %f %f %f" % [x - w, H, x - w, H - h * 0.6, tip.x, tip.y, x + w * 1.4, H - h * 0.5, x + w, H]), fill, 0.95)
	_add(picture, _box(Vector2(0, H * 0.62), Vector2(W, H * 0.38)), _down(H * 0.62, H, [Color(_near, 0), Color(_near, 0.8)]))
	for i in 60:
		var at := Vector2(_random() * W, 0)
		at.y = H * _pick(0.1, 0.85)
		var r := _pick(3, 13)
		_glow(at, r, _spark, _pick(0.3, 1))

# --- the subject

func _paint_subject() -> void:
	var c := Vector2(W * 0.5, H * 0.4)
	if "LAND" in _face.types: return
	if "CREATURE" in _face.types or "LUMINARY" in _face.types:
		if RegEx.create_from_string("(?i)\\bflying\\b").search(_face.text) != null: _drake(c)
		else: _traveller(c)
	elif "ARTIFACT" in _face.types: _crystal(c)
	elif "ENCHANTMENT" in _face.types or "SORCERY" in _face.types: _seal(c)
	else: _bolt(c)

func _lit(x0: float, x1: float) -> Ramp:
	var stops: Array[Color] = [_near.lerp(_sky[1], 0.72), _near.lerp(_sky[1], 0.2), _near]
	var places: Array[float] = [0.0, 0.45, 1.0]
	if _flip < 0:
		stops.reverse()
		places = [0.0, 0.45, 1.0]
	return Ramp.new(Vector2(x0, 0), Vector2(x1, 0), stops, places)

## A drake crossing the light, wings wide.
func _drake(c: Vector2) -> void:
	const G := 1.02
	var at := func(x: float, y: float) -> String: return "%f %f" % [c.x + (x * 0.97 - y * 0.24) * G * _flip, c.y - 14 + (y * 0.97 + x * 0.24) * G]
	var a := func(points: Array) -> String:
		var out := ""
		for i in range(0, points.size(), 2): out += " " + at.call(points[i], points[i + 1])
		return out
	var p: String = "M" + a.call([-150, 6]) + "C" + a.call([-118, -26, -60, -20, -26, -16]) + "C" + a.call([-10, -60, -6, -128, -46, -226])
	var px := -46.0
	var py := 226.0
	for tip: Array in [[30, 0.8], [66, 0.64], [92, 0.46], [104, 0.28]]:
		p += "Q" + a.call([(px + tip[0]) / 2 + 2, -((py + 226 * tip[1]) / 2 - 26), tip[0], -226 * tip[1]])
		px = tip[0]
		py = 226 * tip[1]
	p += "Q" + a.call([74, -24, 52, -13]) + "C" + a.call([110, -8, 170, -14, 236, 26]) + "C" + a.call([176, 6, 120, 10, 52, 14])
	# The other wing is drawn back to the shoulder.
	p += "L" + a.call([52, 13]) + "Q" + a.call([74, 24, 104, 62]) + "Q" + a.call([94, 66, 92, 100]) + "Q" + a.call([76, 96, 66, 142]) + "Q" + a.call([44, 132, 30, 178]) + "Q" + a.call([2, 160, -46, 222])
	p += "C" + a.call([-6, 128, -10, 60, -26, 16]) + "C" + a.call([-60, 14, -96, 14, -126, 26]) + "L" + a.call([-120, 14]) + "L" + a.call([-166, 16]) + "Z"
	_rimmed(_path(p), _lit(c.x - 220, c.x + 220), 0.86)
	for m: float in [-1.0, 1.0]: for q: Array in [[30, 178], [66, 142], [92, 100]]:
		_line(_path("M" + a.call([-24, m * 26]) + "Q" + a.call([q[0] * 0.3, m * q[1] * 0.7, q[0], m * q[1] * 0.97]))[0], 2.4, _wash(_sky[2], 0.3))
	_glow(Vector2(c.x + (-138 * 0.97 - 8 * 0.24) * G * _flip, c.y - 14 + (8 * 0.97 - 138 * 0.24) * G), 16, _spark)

## A small traveller on a ledge gives the scene its scale.
func _traveller(c: Vector2) -> void:
	var power := _face.power if _face.has_stats else 2
	var toughness := _face.toughness if _face.has_stats else 2
	var g := 1.02 if power + toughness > 7 else 0.84
	var foot := H * 0.6
	var a := func(letter: String, points: Array) -> String:
		for i in range(0, points.size(), 2): letter += " %f %f" % [c.x + points[i] * g * _flip, foot + (points[i + 1] - 196) * g]
		return letter
	var top: Array[Vector2] = [Vector2(-176, 44), Vector2(-120, 8), Vector2(-40, -8), Vector2(74, -4), Vector2(132, 20), Vector2(188, 66)]
	var ledge: PackedVector2Array = [Vector2(c.x - 210, H)]
	for p in top: ledge.append(Vector2(c.x, foot) + p)
	ledge.append(Vector2(c.x + 226, H))
	_layer([ledge], _down(foot - 10, foot + 170, [_near.lerp(_sky[1], 0.5), _near]), 0.74)
	_line(ledge.slice(1, 7), 3, _wash(_light, 0.5))
	_glow(Vector2(c.x - 20, foot - 110 * g), 170, _sky[2], 0.55)
	# Cloak thrown sideways by the wind.
	_rimmed(_path(a.call("M", [-22, -62]) + a.call("C", [-90, -40, -140, 10, -214, 4]) + a.call("C", [-190, 30, -206, 44, -236, 62]) + a.call("C", [-190, 66, -170, 84, -182, 112])
		+ a.call("C", [-130, 92, -92, 128, -78, 162]) + a.call("C", [-52, 130, -26, 96, 4, 60]) + "Z"), _lit(c.x - 220, c.x + 60), 0.78)
	for q: Array in [[-206, 8], [-214, 56], [-170, 96], [-88, 146]]:
		_line(_path(a.call("M", [-20, -44]) + a.call("C", [-60, -10, q[0] * 0.6, q[1] * 0.55, q[0], q[1]]))[0], 2.4, _wash(_sky[2], 0.26))
	_rimmed(_path(a.call("M", [-2, -134]) + a.call("C", [18, -136, 26, -110, 20, -86]) + a.call("C", [44, -74, 48, -20, 42, 30]) + a.call("C", [46, 90, 58, 150, 76, 194])
		+ a.call("C", [52, 184, 36, 200, 10, 191]) + a.call("C", [-14, 202, -36, 185, -60, 196]) + a.call("C", [-46, 140, -40, 80, -37, 30])
		+ a.call("C", [-43, -20, -40, -70, -20, -84]) + a.call("C", [-30, -108, -22, -134, -2, -134]) + "Z"), _lit(c.x - 70, c.x + 70), 0.84)
	for q: Array in [[-34, 184], [2, 186], [40, 184]]: _line(_path(a.call("M", [q[0] * 0.35, -30]) + a.call("Q", [q[0] * 0.3, 80, q[0], q[1]]))[0], 2.4, _wash(_sky[2], 0.22))
	_rimmed(_path(a.call("M", [34, -48]) + a.call("L", [80, -34]) + a.call("L", [82, -20]) + a.call("L", [32, -22])), _near.lerp(_sky[1], 0.25), 0.88)
	_rimmed(_path(a.call("M", [74, -176]) + a.call("L", [80, -176]) + a.call("L", [88, 196]) + a.call("L", [80, 196])), _near, 0.9)
	var lamp := Vector2(c.x + 77 * g * _flip, foot - 376 * g)
	_glow(lamp, 110, _spark)
	_glow(lamp, 34, Color.WHITE)

func _crystal(c: Vector2) -> void:
	_glow(c, 230, _spark, 0.45)
	_rimmed([PackedVector2Array([c + Vector2(0, -150), c + Vector2(82, -40), c + Vector2(0, 160), c + Vector2(-82, -40)])], _lit(c.x - 82, c.x + 82), 0.84)
	for i in 6:
		var a := Vector2(-82 + 164 * i / 6.0, 0)
		var b := Vector2(-82 + 164 * (i + 1) / 6.0, 0)
		for p: int in 2:
			var x := a.x if p == 0 else b.x
			var y := -40 - 110 * (1 - absf(x) / 82) * 0.02
			if p == 0: a.y = y
			else: b.y = y
		var tone := _sky[1].lerp(_light if i % 2 else _near, 0.25 + _random() * 0.4)
		_layer([PackedVector2Array([c + Vector2(0, -150), c + b, c + a])], tone, 0.86)
		_layer([PackedVector2Array([c + Vector2(0, 160), c + b, c + a])], tone.lerp(_near, 0.42), 0.8)
	var ring := _ellipse(c, Vector2(150, 34), -0.3)
	ring.append(ring[0])
	for i in 6: _line(ring, 26.0 - i * 4, _wash(_spark, 0.09))
	_line(ring, 5, _light)
	for part in _band(ring, 7): _add(depth, part, Color(0.91, 0.91, 0.91))
	_glow(c + Vector2(0, -20), 80, Color.WHITE, 0.25)

func _seal(c: Vector2) -> void:
	_glow(c, 250, _spark, 0.4)
	_add(picture, _ellipse(c, Vector2(158, 158)), _wash(_near, 0.5))
	for ring: Array in [[158.0, 24, 0.7], [118.0, 12, 0.76], [70.0, 6, 0.84]]:
		var r: float = ring[0]
		var n: int = ring[1]
		var parts: Array[PackedVector2Array] = []
		var soft: Array[PackedVector2Array] = []
		for i in 60:
			var a := Vector2.from_angle(i * TAU / 60)
			var b := Vector2.from_angle((i + 1) * TAU / 60)
			parts.append([c + a * r, c + b * r, c + b * (r - 5), c + a * (r - 5)])
			for wide in 4: soft.append([c + a * (r + 14 - wide * 3.5), c + b * (r + 14 - wide * 3.5), c + b * (r - 19 + wide * 3.5), c + a * (r - 19 + wide * 3.5)])
		for i in n:
			var t := float(i) / n * 6.2832
			parts.append([c + Vector2.from_angle(t) * (r - 8), c + Vector2.from_angle(t + 0.07) * (r - 16), c + Vector2.from_angle(t) * (r - 25), c + Vector2.from_angle(t - 0.07) * (r - 16)])
		for p in soft: _add(picture, p, _wash(_spark, 0.13))
		_layer(parts, _light.lerp(_spark, 0.35), ring[2])
	var star := PackedVector2Array()
	var points := 5 + floori(_random() * 4)
	for i in points * 2: star.append(c + Vector2.from_angle(i * PI / points - 1.57) * (20 if i % 2 else 62))
	_rimmed([star], _light.lerp(_spark, 0.25), 0.92)
	_glow(c, 130, _spark, 0.6)

## Instants and everything unknown: a bolt of raw color.
func _bolt(c: Vector2) -> void:
	_glow(c, 260, _spark, 0.6)
	for i in 46:
		var t := _random() * 6.2832
		var r0 := _pick(20, 60)
		var r1 := r0 + _pick(50, 230)
		var w := _pick(0.008, 0.05)
		var z := _pick(0.5, 0.95)
		var tone := _light if _random() < 0.5 else _spark
		_layer([PackedVector2Array([c + Vector2.from_angle(t - w * 2) * r0, c + Vector2.from_angle(t) * r1, c + Vector2.from_angle(t + w * 2) * r0])], _wash(tone, 0.75), z, 0.75)
	_glow(c, 120, Color.WHITE, 0.7)
