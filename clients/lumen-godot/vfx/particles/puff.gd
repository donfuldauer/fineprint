# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxPuff
extends Node3D
## A particle effect: one or more VfxSpray layers that start together. The kit pools them.
## One-shot layers are bursts. Others are streams, which run until `halt` and follow this node.

var _left := 0.0
var _streaming := false

func layers() -> Array[VfxSpray]:
	var found: Array[VfxSpray] = []
	found.assign(get_children())
	return found
func setup() -> void:
	for layer in layers(): layer.setup()
## Options: those of VfxSpray.play, and "layers": layer name to options of that layer alone,
## "total": particles of all layers together.
func play(kit: VfxKit, options: Dictionary) -> void:
	visible = true
	_left = 0.0
	_streaming = false
	var special: Dictionary = options.get("layers", {})
	if "total" in options: options["count"] = options["total"] / layers().reduce(func(n: float, layer: VfxSpray) -> float: return n + layer.usual, 0.0)
	for layer in layers():
		layer.play(kit, options.merged(special[layer.name], true) if layer.name in special else options)
		_left = maxf(_left, layer.lifetime)
		_streaming = _streaming or not layer.one_shot
## Ends a stream. What is in the air lives on.
func halt() -> void:
	_streaming = false
	for layer in layers(): layer.emitting = false
## Ends at once.
func cut() -> void:
	_streaming = false
	_left = -1.0
## False when nothing is left to see.
func tick(dt: float) -> bool:
	if not _streaming: _left -= dt
	return _left > -0.05
func rest() -> void:
	visible = false
	for layer in layers(): layer.emitting = false
