# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Vesper
extends Place
## Vesper Court: candle smoke, wet slate and a moon that leans in to listen.

const ROSE := Color(1.0, 0.16, 0.22)
const MANA := {
	"W": Color(1.0, 0.82, 0.55), "U": Color(0.25, 0.55, 1.0), "B": Color(0.62, 0.22, 0.95), "R": Color(1.0, 0.22, 0.10), "G": Color(0.30, 0.85, 0.40),
}

## Moonlight on the court in a turn of the viewer, and of the opponent. The moon itself follows.
@export var our_light := Color.WHITE
@export var their_light := Color(0.72, 0.66, 0.92)
@export var our_moon := 1.0
@export var their_moon := 0.78

var _mine := true
var _moon := 1.0
var _moon_to := 1.0
var _bolt := 0.0

@onready var table: VesperTable = $Table
@onready var _candles: Candles = $Candles
@onready var _lanterns: Array[Lantern] = [$LanternLeft, $LanternRight]
@onready var _bell: Bell = $Bell
@onready var _gargoyle: Gargoyle = $Gargoyle
@onready var _raven: Raven = $Raven
@onready var _bush: RoseBush = $RoseBush
@onready var _sky := ($Scenery/Sky as MeshInstance3D).get_active_material(0) as ShaderMaterial
@onready var _window := ($Scenery/RoseWindow as MeshInstance3D).get_active_material(0) as ShaderMaterial
@onready var _shafts := ($Scenery/Shafts as MeshInstance3D).get_active_material(0) as ShaderMaterial

func _process(delta: float) -> void:
	super(delta)
	_moon += (_moon_to + table.vigil * 0.45 - _moon) * minf(1.0, delta * 1.6)
	_bolt = maxf(0.0, _bolt - delta * 2.4)
	if _bolt > 0.0:
		# Lightning lifts the direct light for a blink, twice.
		var k := (1.0 if _bolt > 0.75 or (_bolt < 0.55 and _bolt > 0.3) else 0.25) * _bolt
		var light := sunlight()
		RenderingServer.global_shader_parameter_set(&"place_sun", Vector3(light.r, light.g, light.b) + Vector3(2.2, 2.2, 2.8) * k)
	_sky.set_shader_parameter(&"moon", _moon)
	_window.set_shader_parameter(&"surge", surge + table.vigil * 0.4 + _bolt * 0.5)
	_shafts.set_shader_parameter(&"amount", 0.9 + 0.2 * sin(time * 0.21) + _bolt * 1.5 + table.vigil * 0.8)

## Direct light as it eases to `sun`.
func sunlight() -> Color: return _shown

func react(event: StageEvent) -> void:
	var color: Color = MANA.get(event.colors[0], ROSE) if event.colors else ROSE
	match event.type:
		"turn":
			_mine = event.mine
			_settle()
			table.pulse(Vector3(0, 0, 6 if _mine else -6), Color(1, 0.55, 0.3) if _mine else Color(0.5, 0.25, 0.9), 0.4)
			if _mine: _candles.flare()
			else: blow(0.45)
		"cast":
			table.pulse(Vector3(0, 0, 2 if event.mine else -2), color, 0.45)
			brighten(0.3)
		"enter":
			table.pulse(event.at, color, 1.5 if event.id else 0.55)
			if event.id:
				blow(1.3)
				surge = 1.0
				_thunder()
				_bell.toll(1.0)
				_swing_lanterns(4.0)
				_release($BatsSignature)
				$PetalsSignature.fire()
				_gargoyle.startle()
				_raven.fly()
		"attack":
			blow(0.25 + event.amount * 0.1)
			_swing_lanterns(1.2)
		"impact":
			blow(minf(0.9, event.amount * 0.12))
			_swing_lanterns(minf(3.5, event.amount * 0.6))
			if event.amount >= 4:
				_raven.fly()
				_release($BatsImpact)
			if event.amount >= 6: _thunder(0.7)
		"death":
			$PetalsDeath.fire(Vector3(event.at.x, 0.2, event.at.z))
			brighten(0.2)
		"life":
			if event.amount < 0 and event.mine:
				_dim(Color(1.0, 0.42, 0.50), 1.6)
				_moon_to = 0.8
				if event.amount <= -4: _candles.blow(1)
			elif event.amount > 0:
				_candles.flare()
				brighten(0.4)
		"sweep":
			gust = 2.2
			surge = 1.0
			_thunder()
			_bell.toll(1.5)
			_swing_lanterns(5.0)
			_candles.blow(4)
			_release($BatsSweep)
			$PetalsSweep.fire()
			_bush.shed()
			_raven.fly()
			table.pulse(event.at, ROSE, 1.6)
			_dim(Color(0.45, 0.42, 0.62), 1.8)
		"gameover":
			if event.result > 0:
				_moon_to = 1.35
				sun = Color(1.3, 1.25, 1.2)
				_candles.flare()
				_bell.toll(1.5)
				$PetalsVictory.fire()
				_release($BatsVictory)
			else:
				_moon_to = 0.5
				sun = Color(0.38, 0.36, 0.55)
				gust = 1.2
				_candles.blow(4)
				_bell.toll(0.8)

func _settle() -> void:
	sun = our_light if _mine else their_light
	_moon_to = our_moon if _mine else their_moon

func _dim(light: Color, seconds: float) -> void:
	sun = light
	after(seconds, _settle)

func _thunder(gain := 1.0) -> void:
	var stage := Stage.of(self)
	if not stage or not stage.reduced_motion: _bolt = 1.0
	sfx("sweep", Vector3(3, 0, -9), {"pitch": 0.5, "gain": 0.5 * gain, "delay": 0.25})

func _swing_lanterns(power: float) -> void:
	for lantern in _lanterns: lantern.swing(power)

func _release(bats: Burst) -> void:
	bats.fire()
	sfx("companion.chirp", bats.global_position, {"pitch": 1.8, "gain": 0.25})

func _on_candles_cold_changed(amount: float) -> void: table.vigil = amount

func _on_candles_vigil_begun() -> void:
	table.pulse(Vector3.ZERO, Candles.GHOST, 1.2)
	_release($BatsVigil)

func _on_bell_rung() -> void:
	after(0.5, func() -> void: _release($BatsBell))
	table.pulse(Vector3(9, 0, -6), Color(0.75, 0.45, 0.55), 0.4)
