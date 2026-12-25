# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Ziggurat
extends Place
## The Drowsing Sun: a stone table in the jungle, before a temple that never quite fell asleep.

const GOLD := Color(1.0, 0.62, 0.18)
const MANA := {
	"W": Color(1.0, 0.86, 0.5), "U": Color(0.2, 0.55, 1.0), "B": Color(0.52, 0.28, 0.9), "R": Color(1.0, 0.3, 0.12), "G": Color(0.25, 0.95, 0.35),
}

## Sunlight in a turn of the viewer, and of the opponent.
@export var our_sun := Color.WHITE
@export var their_sun := Color(0.72, 0.80, 0.92)

var _calm := Color.WHITE

@onready var table: ZigguratTable = $Table
@onready var water: Water = $Water
@onready var _runes: Runes = $Runes
@onready var _guardian: Guardian = $Guardian
@onready var _bloom: Bloom = $Bloom
@onready var _gong: Gong = $Gong
@onready var _urn: Urn = $Urn
@onready var _lilies: Lilies = $Lilies
@onready var _shafts: MeshInstance3D = $Scenery/Shafts

func _process(delta: float) -> void:
	super(delta)
	var light := 0.85 + 0.25 * sin(time * 0.23) + surge * 0.8 + table.wake * 0.6
	(_shafts.material_override as ShaderMaterial).set_shader_parameter(&"amount", light)

func react(event: StageEvent) -> void:
	var color: Color = MANA.get(event.colors[0], GOLD) if event.colors else GOLD
	match event.type:
		"turn":
			_calm = our_sun if event.mine else their_sun
			sun = _calm
			table.pulse(Vector3(0, 0, 6 if event.mine else -6), GOLD if event.mine else Color(0.2, 0.8, 0.65), 0.4)
			_runes.flicker()
			blow(0.25)
		"cast":
			table.pulse(Vector3(0, 0, 2 if event.mine else -2), color, 0.45)
			brighten(0.25)
		"enter":
			table.pulse(event.at, color, 1.5 if event.id else 0.6)
			if event.id:
				blow(1.3)
				surge = 1.0
				_scatter_birds($BirdsSignature)
				$PetalsSignature.fire()
				_guardian.startle()
				_gong.strike(0.6)
				_urn.rattle()
			elif event.colors.has("G"): _bloom.flutter()
		"attack": blow(0.3 + event.amount * 0.12)
		"impact":
			blow(minf(1.0, event.amount * 0.13))
			if event.amount >= 4:
				_scatter_birds($BirdsImpact)
				_urn.rattle()
				$PetalsImpact.fire()
			if event.amount >= 6: _gong.strike(0.35)
		"death": $LeavesDeath.fire(Vector3(event.at.x, 0.2, event.at.z))
		"life":
			if event.amount < 0 and event.mine: tint_sun(Color(1.05, 0.62, 0.45), 1.6, _calm)
			elif event.amount > 0:
				brighten(0.5)
				tint_sun(Color(1.18, 1.1, 0.95), 1.4, _calm)
		"sweep":
			gust = 2.2
			surge = 1.0
			_scatter_birds($BirdsSweep)
			$PetalsSweep.fire()
			_guardian.startle()
			_lilies.splash(Vector2(10, -0.6), $Lilies/SplashBig)
			tint_sun(Color(0.5, 0.48, 0.5), 1.4, _calm)
			table.pulse(event.at, Color(1, 0.5, 0.16), 1.6)
		"gameover":
			if event.result > 0:
				table.awaken(16.0)
				sun = Color(1.25, 1.15, 0.95)
				$PetalsVictory.fire()
				_scatter_birds($BirdsSweep)
				_guardian.wake(12.0)
			else:
				sun = Color(0.42, 0.45, 0.58)
				gust = 1.0

## Parrots burst from the canopy and cross the clearing.
func _scatter_birds(flock: Burst) -> void:
	flock.fire()
	$LeavesCanopy.fire()

## The runes are solved.
func _on_runes_solved() -> void:
	table.awaken(11.2)
	sfx("prop.bell", Vector3.ZERO, {"pitch": 0.8})
	flash(0.35, Color(1, 0.8, 0.45))
	shake(0.22)
	table.pulse(Vector3(0, 0.4, 0), GOLD * 1.6, 1.0)
	surge = 1.0
	blow(0.8)
	for i in 10:
		var around := Vector3(cos(i * TAU / 10), 0, sin(i * TAU / 10))
		$PetalsGold.fire(around * Vector3(4.9, 0, 4.6) + Vector3(0, 0.1, 0))
		$MotesGold.fire(around * 3.3 + Vector3(0, 0.1, 0))
	_guardian.wake(9.0)
