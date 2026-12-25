# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Neon
extends Place
## Rain-slick Rooftops: a wet roof deck forty floors up, between towers that answer the match.

const PINK := Color("ff2f92")
const CYAN := Color("22d8ff")
const AMBER := Color("ffa53a")
const VIOLET := Color("8a5cff")
const LIME := Color("a8ff5a")
const RED := Color("ff4438")
const MANA: Dictionary[String, Color] = {
	"W": Color("f6e3a8"), "U": Color("4da3ff"), "B": Color("a06cd5"), "R": Color("ff6a3d"), "G": Color("5fce6b"),
}

## The same surprises every time.
var random := RandomNumberGenerator.new()
var _over := 0
var _hum := 0

@onready var power: NeonPower = $Power
@onready var city: NeonCity = $City
@onready var deck: NeonDeck = $Deck
@onready var storm: NeonStorm = $Storm
@onready var _koi: NeonKoi = $Koi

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

func _ready() -> void:
	super()
	random.seed = 17
	deck.adopt_lamps(self)

func _process(delta: float) -> void:
	super(delta)
	# Mains hum: now and then one tube stutters.
	var beat := int(time * 1.7)
	if beat == _hum: return
	_hum = beat
	if not is_calm() and random.randf() < 0.2 and not city.is_dark: power.value[random.randi_range(1, 3)] = 0.35

## Reduced motion is on.
func is_calm() -> bool:
	var stage := Stage.of(self)
	return stage != null and stage.reduced_motion

func react(event: StageEvent) -> void:
	var ours := light(CYAN if event.mine else PINK)
	match event.type:
		"turn":
			deck.tide = 1.0 if event.mine else -1.0
			deck.pulse(Vector3(0, 0, 7 if event.mine else -7), ours, 0.9)
			city.hurry(3.0)
		"cast":
			deck.pulse(Vector3(0, 0, 2 if event.mine else -2), mana(event.colors), 0.7)
			city.flare(0.25)
		"enter":
			var color := mana(event.colors)
			deck.pulse(event.at, color, 1.8 if event.id else 0.7)
			if event.id:
				surge_mains(1.0)
				city.hurry(30.0)
				storm.strike(1.0)
				_sparks_along(7, color * 5.0)
		"attack":
			city.hurry(8.0)
			deck.pulse(Vector3.ZERO, ours, 0.5 + minf(0.8, event.amount * 0.15))
		"impact":
			deck.pulse(event.at, light(Color("ffd0a0")), minf(1.6, 0.3 + event.amount * 0.16))
			if event.amount >= 5:
				surge_mains(0.6)
				_sparks_along(4, light(AMBER, 5.0))
				storm.strike(0.6)
		"death":
			deck.pulse(event.at, light(VIOLET), 0.6)
			power.value[random.randi_range(1, 3)] = 0.1
		"life":
			var hurt := event.amount < 0
			if event.mine: city.embarrass(1.0 if hurt else -0.4)
			deck.pulse(event.at, light(RED if hurt else Color("7dffb0")), minf(1.5, 0.5 + absf(event.amount) * 0.12))
			if event.amount <= -5: for channel in [1, 2, 3]: power.value[channel] = 0.05
		"sweep":
			deck.pulse(event.at, light(Color("e8f2ff")), 2.4)
			storm.strike(1.2)
			after(0.16, blackout.bind(1.1))
		"gameover":
			_over = event.result
			city.mourning = _over < 0
			city.rejoicing = _over > 0
			if _over > 0:
				surge_mains(1.2)
				_koi.swim()
				deck.tide = 1.0
			elif _over < 0:
				blackout(1.6)
				city.embarrass(2.0)

## Every lamp and the whole city flare up.
func surge_mains(amount: float) -> void:
	city.flare(amount)
	power.flare(amount)

## Lights die outward, then come back block by block.
func blackout(seconds: float) -> void:
	if is_calm(): seconds *= 0.6
	city.is_dark = true
	power.cut(seconds)
	after(seconds, func() -> void:
		city.is_dark = false
		sfx("prop.neon", Vector3.ZERO, {"gain": 0.5, "pitch": 0.7}))

## The three signs agree on one picture.
func _on_signs_agree() -> void: _koi.swim()

func _sparks_along(count: int, color: Color) -> void:
	for burst: Burst in [$SparksLeft, $SparksRight]:
		(burst.process_material as ShaderMaterial).set_shader_parameter(&"color_a", color.linear_to_srgb())
	for i in count:
		var p: Vector2 = NeonDeck.OUTLINE[random.randi_range(0, NeonDeck.OUTLINE.size() - 1)] * 1.02
		(($SparksLeft if p.x < 0.0 else $SparksRight) as Burst).fire(Vector3(p.x, 0.15, p.y))
