# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Meridian
extends Place
## The Crystalline Void: a chart of dead stars, still keeping time. A slab of voidglass floats in the
## nebula, in a broken ring of giant crystals, before a black sun.

## Entries of `power`, the brightness of everything that glows by itself.
enum Power { BASE, RIM, ORRERY, HOLE, COMET }

const ICE := Color(0.2746773, 0.8148466, 1.0)
const VIOLET := Color(0.3915725, 0.1878208, 1.0)
const ROSE := Color(1.0, 0.2122308, 0.5775804)
const PEACH := Color(1.0, 0.4793202, 0.2462013)
const DEEP := Color(0.0423114, 0.1070231, 1.0)
const MANA: Dictionary[String, Color] = {
	"W": Color(0.9215819, 0.7681512, 0.3915725), "U": Color(0.0742136, 0.3662526, 1.0), "B": Color(0.3515326, 0.1499598, 0.6653873),
	"R": Color(1.0, 0.1441285, 0.0466651), "G": Color(0.1144354, 0.6172066, 0.1470273),
}
const NO_MANA := Color(0.5840784, 0.6444797, 0.7156935)

## They get swell, chart and eclipse, see shaders/void.gdshaderinc.
@export var void_materials: Array[ShaderMaterial]
## They get the list of powers.
@export var glowing_materials: Array[ShaderMaterial]
@export var dark_star: ShaderMaterial

var power := PackedFloat32Array([1.0, 1.0, 1.0, 1.0, 1.0])
## Swell of the whole sky, 0 at rest.
var swell := 0.0
## The star goes dark and the light drains, 0..1.
var eclipse := 0.0
## The constellations are fully lit, 0..1.
var chart := 0.0
var flare := 0.0

var _awake := 0.0
var _dusk := 0.0
var _align := 0.0
var _align_goal := 0.0
var _rush := 0.0
var _tide := 0.0
var _tide_goal := 0.0
var _over := 0
@onready var table: MeridianTable = $Table
@onready var shards: Shards = $Shards
@onready var _ring: MeridianRing = $Scenery/Ring
@onready var _comet: Comet = $Comet
@onready var _left: OmniLight3D = $Left
@onready var _right: OmniLight3D = $Right

static func damp(from: float, to: float, speed: float, delta: float) -> float:
	return lerpf(from, to, 1.0 - exp(-speed * delta))

static func mana(colors: PackedStringArray) -> Color:
	if colors.is_empty(): return NO_MANA
	var sum := Color(0, 0, 0)
	for letter in colors: sum += MANA.get(letter, NO_MANA)
	return sum / colors.size()

func _process(delta: float) -> void:
	super(delta)
	_awake = maxf(0.0, _awake - delta)
	_dusk = maxf(0.55 if _over < 0 else 0.0, _dusk - delta * 0.75)
	swell = damp(swell, 0.06 + 0.06 * sin(time * 0.33), 1.5, delta)
	chart = damp(chart, 1.0 if _awake > 0.0 or _over > 0 else 0.0, 1.8, delta)
	eclipse = damp(eclipse, minf(1.0, _dusk), 8.0 if _dusk > 0.9 else 2.5, delta)
	flare = damp(flare, 0.12 + 0.1 * sin(time * 0.47) + chart * 0.4, 1.3, delta)
	_align = damp(_align, _align_goal, 3.2 if _align_goal > 0.0 else 1.0, delta)
	_rush = damp(_rush, 0.0, 1.2, delta)
	_tide = damp(_tide, _tide_goal, 1.6, delta)
	for i in power.size():
		var goal := 0.92 + 0.08 * sin((time + i) * 0.7)
		if i == Power.RIM: goal *= 1.0 + swell * 0.8 - eclipse * 0.6
		power[i] = damp(power[i], goal, 2.4, delta)
	for material in void_materials:
		material.set_shader_parameter(&"swell", swell)
		material.set_shader_parameter(&"chart", chart)
		material.set_shader_parameter(&"eclipse", eclipse)
	for material in glowing_materials: material.set_shader_parameter(&"power", power)
	dark_star.set_shader_parameter(&"flare", flare)
	table.turn = _tide
	_ring.travel(delta * (1.0 + _rush), _align)
	var lit := 1.0 + swell * 0.6 - eclipse * 0.6
	_left.light_energy = (9.0 + 12.0 * ($Violet as Growth).glow) * lit * (1.0 - 0.2 * _tide) / PI
	_right.light_energy = (8.0 + 12.0 * ($Blue as Growth).glow) * lit * (1.0 + 0.2 * _tide) / PI
	_left.light_color = VIOLET.lerp(DEEP, 0.2 + 0.2 * sin(time * 0.2)).linear_to_srgb()

func sfx(sound: String, at: Vector3, options := {}) -> void:
	super(sound, at, options.merged({"pan": clampf(at.x / 12.0, -0.85, 0.85)}))

func react(event: StageEvent) -> void:
	var side := ICE if event.mine else VIOLET
	match event.type:
		"turn":
			_tide_goal = 1.0 if event.mine else -1.0
			table.pulse(Vector3.ZERO, side, 0.9)
			_swell_to(0.35)
		"cast":
			table.pulse(Vector3(0, 0, 2 if event.mine else -2), mana(event.colors), 0.7)
			_rush += 2.0
		"enter":
			table.pulse(event.at, mana(event.colors), 1.9 if event.id else 0.7)
			if event.id:
				_swell_to(1.3)
				_hold(2.6)
				flare = 1.3
				if event.id == "eclipse": _dusk = 1.4
				for growth: Growth in [$Violet, $Blue, $Rose]: growth.glow = 1.3
		"attack":
			_rush += 5.0
			table.pulse(Vector3.ZERO, side, 0.5 + minf(0.8, event.amount * 0.15))
		"impact":
			table.pulse(event.at, Color("dff2ff").srgb_to_linear(), minf(1.7, 0.3 + event.amount * 0.17))
			if event.amount >= 5:
				_swell_to(0.8)
				_rush += 9.0
				flare = 1.0
				# Loose chips jump off the crystals at the rim.
				shards.burst(Vector3(-10.6, 0.3, -5.2), 0.5, 5, 2.4, VIOLET, 4.0)
				shards.burst(Vector3(10.6, 0.3, -5.2), 0.5, 5, 2.4, ICE, 4.0)
		"death":
			table.pulse(event.at, VIOLET, 0.8)
			_dusk = maxf(_dusk, 0.25)
		"life":
			table.pulse(event.at, ROSE if event.amount < 0 else Color("9dffd8").srgb_to_linear(), minf(1.5, 0.5 + absi(event.amount) * 0.12))
			if event.amount < 0 and event.mine: _dusk = maxf(_dusk, minf(0.9, 0.25 - event.amount * 0.08))
			if event.amount > 0: _swell_to(0.3)
		"sweep":
			# Everything holds still in the dark, then the sky rushes back.
			_dusk = 1.5
			_hold(1.6)
			table.pulse(event.at, Color("f0e8ff").srgb_to_linear(), 2.4)
			after(1.25, func() -> void:
				_swell_to(1.7)
				flare = 1.8
				table.pulse(Vector3.ZERO, PEACH, 1.8))
		"gameover":
			_over = 1 if event.result > 0 else -1
			if _over > 0:
				awaken()
				_swell_to(1.4)
				_align_goal = 1.0
				_tide_goal = 1.0
			else: _dusk = 1.5

## The secret: all five tuning crystals were played, and the chart of the sky wakes.
func awaken() -> void:
	_awake = 14.0
	sfx("signature.rise", Vector3.ZERO, {"gain": 0.6, "pitch": 1.2})
	flare = 1.4
	table.pulse(Vector3.ZERO, PEACH, 1.8)
	_comet.launch()
	($Rising as Burst).fire()

func _swell_to(amount: float) -> void:
	var stage := Stage.of(self)
	swell = maxf(swell, amount * 0.5 if stage and stage.reduced_motion else amount)

## The ring lines up for a moment.
func _hold(seconds: float) -> void:
	_align_goal = 1.0
	after(seconds, func() -> void: _align_goal = 0.0)
