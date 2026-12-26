# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Mood
extends Resource
## Colors, light and grade of a battlefield. Values are those of the web version, linear HDR.

@export var background := Color.BLACK
@export_group("Fog")
@export var fog_color := Color.BLACK
@export var fog_near := 20.0
@export var fog_far := 60.0
@export_group("Key light")
@export var key_color := Color.WHITE
@export var key_intensity := 3.0
@export var key_position := Vector3(6, 12, 6)
@export_group("Fill light")
@export var fill_sky := Color.WHITE
@export var fill_ground := Color.BLACK
@export var fill_intensity := 1.0
@export_group("Rim light")
@export var rim_color := Color.WHITE
@export var rim_intensity := 1.0
@export var rim_position := Vector3(-6, 6, -10)
@export_group("Picture")
@export var exposure := 1.0
@export var bloom_strength := 0.6
@export var bloom_radius := 0.5
@export var bloom_threshold := 1.0
@export var lift := Color.BLACK
@export var gain := Color.WHITE
@export var saturation := 1.0
@export var vignette := 0.3
@export_group("Interface")
@export var accent_a := Color.GOLD
@export var accent_b := Color.SKY_BLUE
