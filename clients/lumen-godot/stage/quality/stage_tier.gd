# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name StageTier
extends Resource
## What one quality tier may cost. The four files next to this one hold the tiers.

## Largest ratio of rendered pixels to layout points on a high-density screen.
@export var pixel_ratio := 1.75
@export var msaa := Viewport.MSAA_4X
## Smooths the edges of the finished picture. Cheap, for tiers without MSAA.
@export var smoothing := Viewport.SCREEN_SPACE_AA_DISABLED
## Multiplier for every particle count.
@export var particles := 1.0
@export var bloom := true
@export var occlusion := false
## A trace of volumetric fog, in which the key light draws soft shafts behind tall things.
@export var haze := false
@export_group("Shadows")
## Size of the shadow map in pixels. 0 switches shadows off.
@export var shadow_size := 4096
@export var shadow_mode := DirectionalLight3D.SHADOW_PARALLEL_2_SPLITS
@export var shadow_filter := RenderingServer.SHADOW_QUALITY_SOFT_LOW
