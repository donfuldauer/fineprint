# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Lilies
extends Prop
## Water lilies: ripples, spray and a golden carp that leaps. The animation "leap" holds its flight.

var _busy := false
var _water: Water:
	get: return (place as Ziggurat).water

func poke(point: Vector3) -> void:
	splash(Vector2(point.x, point.z), $SplashSmall)
	place.sfx("prop.water", point)
	place.after(0.35, leap)

func leap() -> void:
	if _busy: return
	_busy = true
	var motion := $Motion as AnimationPlayer
	motion.play(&"leap")
	await motion.animation_finished
	await get_tree().create_timer(0.6, false).timeout
	_busy = false

## Drops and a ripple at (x, z).
func splash(at: Vector2, drops: Burst) -> void:
	_water.ripple(at.x, at.y, drops.amount / 18.0)
	drops.fire(Vector3(at.x, _water.height + 0.05, at.y))

func _dive_out() -> void:
	splash(Vector2(10.2, 0.55), $SplashOut)
	place.sfx("prop.water", Vector3(10.2, 0, 0.55), {"pitch": 1.15})

func _dive_in() -> void:
	splash(Vector2(9.95, -1.75), $SplashBig)
	place.sfx("prop.water", Vector3(9.95, 0, -1.75), {"pitch": 0.9})

func _on_drip() -> void:
	_water.ripple(9.6 + 0.8 * absf(sin(place.time * 3.1)), -4.0 + 5.0 * sin(place.time * 1.7), 0.35)
