# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Comet
extends Prop
## A comet on a leash. It flies around the table along the path in the scene and drops back into its cradle.

var _drop := Spring.new(0.0, 190.0, 7.0)
@onready var _body: Node3D = $Flight/Follower/Body
@onready var _follower: PathFollow3D = $Flight/Follower
@onready var _motion: AnimationPlayer = $Motion
@onready var _drip: GPUParticles3D = $Flight/Follower/Body/Drip

func _ready() -> void: _motion.animation_finished.connect(_land)

func poke(_point: Vector3) -> void: launch()

func launch() -> void:
	if _motion.is_playing(): return
	place.sfx("attack.whoosh", global_position, {"pan": 0.4, "pitch": 1.4, "gain": 0.6})
	place.sfx("prop.crystal", global_position, {"pan": 0.4, "pitch": 1.9})
	(place as Meridian).power[Meridian.Power.COMET] = 3.0
	var stage := Stage.of(self)
	# Without a long flight it hops in its cradle.
	if stage and stage.reduced_motion: _drop.v = 6.0
	else: _motion.play(&"flight")

## The flight calls this some times: its light runs over the chart.
func chime() -> void:
	var at := _follower.global_position
	(place as Meridian).table.pulse(at * Vector3(0.82, 0, 0.8), Meridian.ICE, 0.35)

func _land(_animation: StringName) -> void:
	_follower.progress_ratio = 0.0
	_drop.v = -7.0
	place.sfx("prop.crystal", global_position, {"pan": 0.4, "pitch": 1.3})
	$Landing.fire()

func _process(delta: float) -> void:
	var flying := _motion.is_playing()
	_body.rotation = Vector3(sin(place.time * 0.6) * 0.3, _body.rotation.y + delta * (9.0 if flying else 0.7), 0.0)
	var height := _drop.step(delta)
	_body.position.y = 0.0 if flying else height * 0.12 + sin(place.time * 1.3) * 0.03
	_drip.emitting = not flying
