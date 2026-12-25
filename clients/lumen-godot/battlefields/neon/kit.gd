# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonKit
extends RefCounted
## Colors and small helpers that every part of the neon battlefield shares.

const PINK := Color("ff2f92")
const CYAN := Color("22d8ff")
const AMBER := Color("ffa53a")
const VIOLET := Color("8a5cff")
const LIME := Color("a8ff5a")
const RED := Color("ff4438")
const MANA: Dictionary[String, Color] = {
	"W": Color("f6e3a8"), "U": Color("4da3ff"), "B": Color("a06cd5"), "R": Color("ff6a3d"), "G": Color("5fce6b"),
}

## A linear color for shaders. A gain above 1 glows.
static func light(color: Color, gain := 1.0) -> Color:
	var c := color.srgb_to_linear() * gain
	c.a = 1.0
	return c

static func mana(colors: PackedStringArray) -> Color:
	if colors.is_empty(): return light(Color("c9d2dc"))
	var sum := Color(0, 0, 0)
	for m in colors: sum += light(MANA.get(m, Color("c9d2dc")))
	return sum / colors.size()

## Eases toward a target at the same pace for every frame rate.
static func damp(from: float, to: float, pace: float, delta: float) -> float:
	return lerpf(from, to, 1.0 - exp(-pace * delta))

## Reduced motion is on.
static func is_calm(node: Node) -> bool:
	var stage := Stage.of(node)
	return stage != null and stage.reduced_motion
