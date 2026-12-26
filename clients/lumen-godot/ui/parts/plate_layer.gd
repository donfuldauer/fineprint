# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name PlateLayer
extends Resource
## One coat of a PlateBox: a fill, a hairline, a glow or a shadow.

## Distance from the edge of the box. Negative values reach outside.
@export var inset := 0.0: set = _set_inset
@export var offset := Vector2.ZERO: set = _set_offset
## 0 fills the shape. Otherwise only a ring of this width is painted, inward from `inset`.
@export var width := 0.0: set = _set_width
## Softness of the edge, as the blur radius of a CSS shadow.
@export var blur := 0.0: set = _set_blur
## Paints only outside the box, like a CSS box shadow. Keeps glass clear.
@export var outside := false: set = _set_outside
@export var color := Color.WHITE: set = _set_color
## Stretched over the shape, usually a GradientTexture2D.
@export var texture: Texture2D: set = _set_texture

func _set_inset(v: float) -> void: inset = v; emit_changed()
func _set_offset(v: Vector2) -> void: offset = v; emit_changed()
func _set_width(v: float) -> void: width = v; emit_changed()
func _set_blur(v: float) -> void: blur = v; emit_changed()
func _set_outside(v: bool) -> void: outside = v; emit_changed()
func _set_color(v: Color) -> void: color = v; emit_changed()
func _set_texture(v: Texture2D) -> void: texture = v; emit_changed()
