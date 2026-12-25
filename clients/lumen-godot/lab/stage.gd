# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## Bench of the stage: grey, metal, colored and glowing things in the light of each mood.
##   mood=menu|ziggurat|vesper|neon|meridian  q=low|medium|high|ultra|auto  cam=table  drift=1
##   nobloom=1  nohaze=1  flash=0.8  shake=1  still=1  to=<mood> with a crossfade of one second  ratio=0.5
## stage_bench.web.ts builds the same things in the web version.

@onready var _stage := Stage.of(self)

func shot_setup(options: Dictionary) -> void:
	var rig := _stage.get("rig") as StageRig
	_stage.reduced_motion = options.has("still")
	rig.drift = 1.0 if options.has("drift") else 0.0
	if options.get("cam") == "table": _stage.fly(Vector3(0, 14.2, 10.6), Vector3(0, 0, 0.9), 36)
	if options.has("ratio"): _stage.set("max_pixel_ratio", float(options.ratio))
	_stage.set_quality(options.get("q", "high"))
	_stage.apply_mood(_mood(options.get("mood", "menu")))
	if options.has("to"): _stage.apply_mood(_mood(options.to), 1.0)
	if options.has("nobloom"): (_stage.get("post") as StagePost).bloom = false
	if options.has("nohaze"): (_stage.get("surroundings") as WorldEnvironment).environment.volumetric_fog_enabled = false
	if options.has("shake"): _stage.shake(float(options.shake))
	if options.has("flash"):
		# Held, so that a picture of it is repeatable.
		get_tree().process_frame.connect(func() -> void: _stage.flash(float(options.flash)))

func _mood(id: String) -> Mood:
	return load("res://stage/moods/%s.tres" % id) as Mood
