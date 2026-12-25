# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Candles
extends Node3D
## Four clusters of candles. Snuff them all and the dead keep vigil for a while.

const WARM := Color(1.0, 0.50, 0.18)
const GHOST := Color(0.30, 0.72, 1.0)

## Emitted when the vigil begins, once the bell has faded.
signal vigil_begun
## 0 candlelight .. 1 the cold light of a vigil.
signal cold_changed(amount: float)

## Intensity of the light of one side for each burning cluster.
@export var side_light := 8.0
## The part of it that reaches the court: the shade of the windows lies on it.
@export_range(0.0, 1.0) var court_share := 0.5

var vigil := false
var cold := 0.0:
	set(value):
		cold = value
		cold_changed.emit(value)

@onready var place := Place.of(self)
@onready var _clusters: Array[CandleCluster] = [$LeftFar, $LeftNear, $RightFar, $RightNear]

## Somebody clicked a cluster.
func touch(cluster: CandleCluster) -> void:
	if vigil:
		cluster.flare(2.4)
		place.sfx("prop.crystal", cluster.global_position, {"pitch": 1.3, "gain": 0.5})
	elif cluster.out: cluster.relight()
	else:
		place.sfx("prop.lantern", cluster.global_position, {"pitch": 0.8})
		cluster.snuff(11.0)
		if _clusters.all(func(c: CandleCluster) -> bool: return c.out): place.after(0.7, _keep_vigil)

## A gust takes the first `count` clusters.
func blow(count: int) -> void:
	if vigil: return
	for i in count: if not _clusters[i].out: _clusters[i].snuff(3.5 + i * 0.4)

func flare() -> void:
	for cluster in _clusters: cluster.flare(2.1)

func _keep_vigil() -> void:
	vigil = true
	place.sfx("prop.bell", Vector3(0, 0, -6), {"pitch": 0.5})
	place.after(1.1, func() -> void:
		for cluster in _clusters: cluster.haunt()
		place.sfx("prop.crystal", Vector3.ZERO, {"pitch": 0.7})
		place.glide(1.6, func(k: float) -> void: cold = k)
		for i in 12: $Spirits.fire(Vector3(sin(i * TAU / 12) * 2.8, 0.05, cos(i * TAU / 12) * 2.8))
		vigil_begun.emit())
	place.after(12.0, func() -> void:
		place.glide(2.5, func(k: float) -> void: cold = 1.0 - k)
		for cluster in _clusters: cluster.calm()
		vigil = false)

func _process(_delta: float) -> void:
	var tint := WARM.lerp(GHOST, cold)
	var sun := (place as Vesper).sunlight()
	_shine($CardsLeft, $CourtLeft, tint, sun, _clusters[0].brightness + _clusters[1].brightness)
	_shine($CardsRight, $CourtRight, tint, sun, _clusters[2].brightness + _clusters[3].brightness)

func _shine(cards: OmniLight3D, court: OmniLight3D, tint: Color, sun: Color, sum: float) -> void:
	cards.light_color = tint.linear_to_srgb()
	cards.light_energy = sum * side_light / PI
	court.light_color = (tint * sun).linear_to_srgb()
	court.light_energy = cards.light_energy * court_share
