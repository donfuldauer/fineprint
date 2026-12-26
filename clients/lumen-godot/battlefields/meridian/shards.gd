# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Shards
extends MultiMeshInstance3D
## Loose pieces shared by every crystal that can break. They fall, bounce on the table and on the
## islets, roll, settle and shrink away. The same seed plays the same way.

const GRAVITY := 13.0
const RADIUS := 0.4
const BOUNCE := 0.46
const GONE := Transform3D(Vector3.ZERO, Vector3.ZERO, Vector3.ZERO, Vector3.ZERO)

@export var table: MeridianTable
## Middles of the islets beside the slab.
@export var islets: PackedVector3Array
@export var islet_radius := 0.95

class Piece:
	var index: int
	var at: Vector3
	var v: Vector3
	var spin: Vector3
	var turn := Quaternion.IDENTITY
	var size: float
	var length: float
	var life: float
	var awake := true

var _pieces: Array[Piece] = []
var _next := 0
var _quiet := 0.0
var _random := RandomNumberGenerator.new()

func _ready() -> void:
	_random.seed = 5
	multimesh = multimesh.duplicate() as MultiMesh
	for i in multimesh.instance_count: multimesh.set_instance_transform(i, GONE)

## Throws pieces from a column of the given height. The color is linear.
func burst(at: Vector3, height: float, count: int, power: float, color: Color, life := 6.0) -> void:
	for k in count:
		var piece := Piece.new()
		piece.index = _next
		_next = (_next + 1) % multimesh.instance_count
		for other in _pieces: if other.index == piece.index: other.life = -1.0
		var around := _random.randf() * TAU
		var out := Vector3(cos(around), 0, sin(around))
		piece.at = at + out * 0.15 + Vector3(0, _random.randf() * height, 0)
		piece.v = out * power * _random.randf_range(0.4, 1.0) + Vector3(0, power * _random.randf_range(0.7, 1.5), 0)
		piece.spin = Vector3(_random.randf_range(-9, 9), _random.randf_range(-9, 9), _random.randf_range(-9, 9))
		piece.size = _random.randf_range(0.09, 0.26) * (0.7 + height * 0.25)
		piece.length = _random.randf_range(1.1, 2.1)
		piece.life = life * _random.randf_range(0.6, 1.0)
		multimesh.set_instance_custom_data(piece.index, color.lerp(Color.WHITE, _random.randf() * 0.4))
		_pieces.append(piece)

func _process(delta: float) -> void:
	_quiet -= delta
	if _pieces.is_empty(): return
	var left: Array[Piece] = []
	for piece in _pieces:
		if piece.life < 0.0: continue
		piece.life -= delta
		if piece.awake: _move(piece, delta)
		if piece.life <= 0.0 or piece.at.y < -38.0:
			multimesh.set_instance_transform(piece.index, GONE)
			continue
		var width := piece.size * minf(1.0, piece.life * 1.6)
		multimesh.set_instance_transform(piece.index, Transform3D(Basis(piece.turn).scaled_local(Vector3(width, width * piece.length, width)), piece.at))
		left.append(piece)
	_pieces = left

func _move(piece: Piece, delta: float) -> void:
	piece.v.y -= GRAVITY * delta
	piece.at += piece.v * delta
	var level := _ground(piece.at.x, piece.at.z) + RADIUS * piece.size
	# It only lands from above. A piece that slid off keeps falling.
	if piece.at.y < level and piece.at.y > level - 0.5:
		piece.at.y = level
		var speed := -piece.v.y
		if speed > 0.7:
			_ring(piece.at, speed)
			piece.v.y = speed * BOUNCE
			piece.spin += Vector3(piece.v.z, 0, -piece.v.x) * 2.4
		else: piece.v.y = 0.0
		piece.v *= Vector3(exp(-delta * 2.6), 1, exp(-delta * 2.6))
		piece.spin *= exp(-delta * 5.0)
		if piece.v.length_squared() < 0.004 and piece.spin.length_squared() < 0.05: piece.awake = false
	# A soft wall keeps rubble off the cards.
	if piece.at.y > -0.2 and absf(piece.at.x) < 9.1 and absf(piece.at.z) < 6.4: piece.v.x += signf(piece.at.x) * 0.5
	var turning := piece.spin.length()
	if turning > 1e-3: piece.turn = (Quaternion(piece.spin / turning, turning * delta) * piece.turn).normalized()

func _ring(at: Vector3, speed: float) -> void:
	if speed < 1.4 or _quiet > 0.0: return
	_quiet = 0.05
	Place.of(self).sfx("prop.crystal", at, {"gain": minf(0.35, speed * 0.06), "pitch": 1.6 + _random.randf() * 0.9})

func _ground(x: float, z: float) -> float:
	if table.covers(x, z): return 0.0
	for islet in islets:
		if Vector2((x - islet.x) / 0.82, z - islet.z).length() < islet_radius * 0.92: return islet.y
	return -INF
