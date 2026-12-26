# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxHue
extends Resource
## The five tones that every effect of one mana color is made of. Linear HDR, as in Mood.

## Nearly white, very bright.
@export var core := Color.WHITE
## The identity of the color, above the bloom threshold.
@export var main := Color.WHITE
## Falling edge of a gradient.
@export var deep := Color.GRAY
## A second accent that keeps the effect from being monochrome.
@export var alt := Color.WHITE

static func make(core_color: Color, main_color: Color, deep_color := main_color, alt_color := main_color) -> VfxHue:
	var hue := VfxHue.new()
	hue.core = core_color
	hue.main = main_color
	hue.deep = deep_color
	hue.alt = alt_color
	return hue
