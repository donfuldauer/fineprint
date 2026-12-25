# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node3D
## Cards in every style and state. Options: id, style, foil, card, art, px, py, kw, patterns, mix, play.

const STYLES := CardFactory.STYLES

@export var id := "hand"
@export var style := "standard"

@onready var table: CardsTable = $Table
@onready var pictures: HFlowContainer = $Pictures

var _cards: CardFactory
var _options := {}
var _foil := false
var _time := 0.0
var _screen := Vector2.ZERO
var _step := Callable()

func _ready() -> void:
	if get_tree().current_scene == self: shot_setup({"id": id, "style": style})

func shot_setup(options: Dictionary) -> void:
	_options = options
	id = options.get("id", id)
	style = options.get("style", style)
	_foil = "foil" in options
	_cards = CardFactory.main
	_cards.halo_patterns = "patterns" in options
	_screen = get_viewport().get_visible_rect().size
	if not has_method("_show_" + id): push_error("Unknown id " + id)
	else: await call("_show_" + id)
	await _cards.settle()
	_time = 0

func _process(delta: float) -> void:
	_time += delta
	if _step.is_valid(): _step.call(_time)

func _sample(slug: String, with_style := style, foil := _foil) -> CardFace:
	return CardSamples.make(slug, with_style, foil)

## Lies on the table.
func _lay(face: CardFace, x: float, z: float, status := {}, mode := "tile") -> CardNode:
	var card := _cards.create()
	table.add_child(card)
	card.set_mode(mode, true)
	card.set_status(_status(status))
	card.set_face(face)
	card.position = Vector3(x, 0.07, z)
	card.rotation = Vector3(-PI / 2, 0, -PI / 2 if status.get("tapped", false) else 0.0)
	return card

func _status(values: Dictionary) -> CardStatus:
	var status := CardStatus.new()
	for name: String in values: status.set(name, PackedStringArray(values[name]) if name == "keywords" else values[name])
	return status

## Hangs square to the camera.
func _hang(face: CardFace, at: Vector2, width: float, turn := Vector3.ZERO) -> CardNode:
	var card := _cards.create()
	if "art" in _options: face.art = _options.art
	table.hang(card, at, width, turn)
	card.set_face(face)
	return card

func _row(i: int) -> Vector2:
	return Vector2(_screen.x * (0.1 + i * 0.2), _screen.y / 2)

func _look(x: float, y: float, z: float) -> void:
	table.view(Vector3(x, y, z), Vector3(x, 0, 0), 30)

func _units() -> PackedStringArray:
	return PackedStringArray(Array(CardSamples.slugs()).filter(func(s: String) -> bool: return _sample(s).has_stats and s not in CardSamples.TOKENS and not s.begins_with("lab_")))

func _show_hand() -> void:
	var hand := ["dawnpetal_scout", "verdant_surge", "ixaru", "greenhollow", "countess_orsolya", "chrome_ronin", "shardling"]
	for i in hand.size():
		var k := i - 3
		var up := i == 4
		var c := _hang(_sample(hand[i]), Vector2(_screen.x * (0.5 + k * 0.118), _screen.y * (0.6 if up else 0.83) + k * k * _screen.y * 0.012), _screen.x * (0.235 if up else 0.17), Vector3(0, 0, 0.0 if up else -k * 0.055))
		c.position.z += 0.7 if up else i * 0.05
		if up: c.set_pointer(Vector2(0.5, 0.4))
		c.set_status(_status({"halo": "playable" if i in [1, 2, 4] else "none"}))
	for i in 3: _lay(_sample(["mossveil_caller", "gilded_antlerking", "bat"][i]), -2 + i * 2, -1)

## One large card.
func _show_one() -> void:
	var c := _hang(_sample(_options.get("card", "ixaru")), _screen / 2, _screen.y * 0.66)
	if "px" in _options: c.set_pointer(Vector2(float(_options.px), float(_options.get("py", "0"))))

func _show_styles() -> void:
	for i in 5: _hang(_sample(_options.get("card", ["ixaru", "countess_orsolya", "kaida_nine", "nyxaltis", "gilded_antlerking"][i]), STYLES[i]), _row(i), _screen.x * 0.183)

func _show_set(slugs: PackedStringArray) -> void:
	for i in slugs.size(): _hang(_sample(slugs[i], style if "style" in _options else STYLES[i] if "mix" in _options else "standard"), _row(i), _screen.x * 0.183)

func _show_spells() -> void: _show_set(["last_bell", "overvolt", "sunken_sanctum", "lucid_reservoir", "lab_epic"])
func _show_lands() -> void: _show_set(CardSamples.LANDS.keys())
func _show_missing() -> void: _show_set(["lab_blank", "lab_storm", "lab_idol", "lab_pact", "lab_epic"])
func _show_tokens() -> void: _show_set(["sprout", "bat", "drone", "facet_golem", "sprout"])

## Luminaries carry loyalty instead of power and toughness.
func _show_loyalty() -> void:
	for i in 5:
		var face := _sample("ixaru", STYLES[i])
		face.has_stats = false
		face.loyalty = 5 + i * 2
		face.types = ["LUMINARY"]
		face.type_line = "Legendary Luminary — Ixaru"
		face.text = "+1: Create a 1/1 green Canopy Sprout creature token.\n−3: Creatures you control get +2/+2 until end of turn."
		_hang(face, _row(i) - Vector2(0, _screen.y * 0.12), _screen.x * 0.183)
		var tile := _hang(face, _row(i) + Vector2(0, _screen.y * 0.35), _screen.x * 0.13)
		tile.set_mode("tile", true)

func _show_foil() -> void:
	for i in 5:
		var a := -0.5 + i * 0.25
		_hang(_sample(["ixaru", "countess_orsolya", "nyxaltis", "kaida_nine", "tidemere"][i], style if "style" in _options else "borderless", true), _row(i), _screen.x * 0.183, Vector3(a * 0.5, a, 0))

## The same card from five angles: the window effect.
func _show_depth() -> void:
	for i in 5: _hang(_sample(_options.get("card", "ixaru")), _row(i), _screen.x * 0.183, Vector3(0, -0.7 + i * 0.35, 0))

func _show_tiles() -> void:
	_look(0, 9.5, 7)
	var buffed := _sample("dawnpetal_scout", "standard")
	buffed.power = 4
	buffed.toughness = 5
	var row := [_sample("ixaru", "standard"), _sample("countess_orsolya", "borderless"), _sample("kaida_nine", "comic"), _sample("nyxaltis", "glass"), _sample("gilded_antlerking", "retro"), _sample("facet_golem", "standard", true)]
	for i in 6: _lay(row[i], -3.1 + i * 1.24, -1.4)
	row = [buffed, _sample("sprout"), _sample("bat"), _sample("drone"), _sample("lucid_reservoir"), _sample("sunken_sanctum")]
	for i in 6: _lay(row[i], -3.1 + i * 1.24, 0, {0: {"counters": {"+1/+1": 3}, "keywords": ["VIGILANCE"]}, 4: {"counters": {"charge": 4}}}.get(i, {}))
	for i in 5: _lay(_sample(CardSamples.LANDS.keys()[i], {4: "glass", 2: "borderless"}.get(i, "standard")), -2.6 + i * 1.3, 1.4, {"tapped": i == 1})

func _show_statuses() -> void:
	_look(0, 10, 7.2)
	var all: Array[Array] = [
		["countess_orsolya", {"keywords": ["FLYING"]}], ["gravewarden_acolyte", {"keywords": ["DEATHTOUCH"]}], ["gilded_antlerking", {"keywords": ["LIFELINK"]}],
		["mossveil_caller", {"summoning_sick": true}], ["cathedral_gargoyle", {"keywords": ["INDESTRUCTIBLE"]}], ["hollow_leviathan", {"keywords": ["HEXPROOF"]}],
		["chrome_ronin", {"keywords": ["FIRST_STRIKE"]}], ["chrome_ronin", {"keywords": ["DOUBLE_STRIKE"]}], ["lab_blank", {"keywords": ["TRAMPLE"]}],
		["gutterspark_runner", {"keywords": ["HASTE"]}], ["dawnpetal_scout", {"keywords": ["VIGILANCE"]}], ["facet_golem", {"keywords": ["MENACE"]}],
		["facet_golem", {"damage": 1}], ["ixaru", {"damage": 5}], ["countess_orsolya", {"keywords": ["FLYING", "LIFELINK"], "summoning_sick": true}],
		["ixaru", {"keywords": ["VIGILANCE", "TRAMPLE", "INDESTRUCTIBLE"], "damage": 3}], ["gravewarden_acolyte", {"keywords": ["DEATHTOUCH", "MENACE", "FIRST_STRIKE", "LIFELINK", "HASTE"]}], ["dawnpetal_scout", {"keywords": ["REACH", "DEFENDER", "WARD"]}],
	]
	for i in all.size(): _lay(_sample(all[i][0]), -3.9 + (i % 6) * 1.56, -1.75 + floori(i / 6.0) * 1.65, all[i][1])

## Three large tiles. kw=FIRST_STRIKE;TRAMPLE,MENACE;sick
func _show_close() -> void:
	_look(0, 4.2, 3.1)
	var kw: PackedStringArray = _options.get("kw", "FIRST_STRIKE;INDESTRUCTIBLE;DEATHTOUCH").split(";")
	for i in kw.size():
		_lay(_sample(["chrome_ronin", "cathedral_gargoyle", "gravewarden_acolyte"][i % 3]), -1.7 + i * 1.7, 0, {"keywords": kw[i].split(","), "summoning_sick": "sick" in kw[i], "damage": 1 if "hurt" in kw[i] else 0})

func _show_states() -> void:
	_look(0, 10, 7.2)
	var units := _units()
	var halos := ["none", "playable", "target", "selected", "attacking", "blocking", "source", "danger"]
	for i in 8: _lay(_sample(units[i + 1]), -3.9 + (i % 4) * 1.6, -1.7 if i < 4 else 0.0, {"halo": halos[i], "badge": {3: 1, 5: 2}.get(i, 0)})
	_lay(_sample("gilded_antlerking"), 2.7, -1.6, {"halo": "playable"}, "card")
	_lay(_sample("nyxaltis"), 4.1, -1.6, {"halo": "selected", "badge": 3}, "card")
	_lay(_sample("chrome_ronin"), -3.7, 1.7, {"tapped": true})
	_lay(null, -1.9, 1.7)
	_lay(_sample("chrome_ronin"), -0.3, 1.7, {"face_down": true})
	var weak := _sample("shardling")
	weak.power = 0
	_lay(weak, 1.3, 1.7)
	var strong := _sample("facet_golem")
	strong.power = 13
	strong.toughness = 12
	_lay(strong, 2.9, 1.7)

func _show_dissolve() -> void:
	var some: Array[CardNode] = []
	for i in 5:
		var c := _hang(_sample(["ixaru", "countess_orsolya", "nyxaltis", "kaida_nine", "last_bell"][i]), _row(i), _screen.x * 0.18)
		if i: c.set_dissolve([0.0, 0.25, 0.45, 0.65, 0.85][i], Color(["", "#ff6a2a", "#a06cff", "#ff4a1f", "#5fce6b"][i]))
		else: c.set_flash(0.7)
		some.append(c)
	if "play" in _options: _step = func(t: float) -> void: for c in some: c.set_dissolve(fmod(t * 0.5, 1.2))

## Down at 0.5 s, 90 ms apart, so one picture shows several stages.
func _show_morph() -> void:
	_look(0, 7.5, 5.5)
	var row: Array[CardNode] = []
	for i in 4: row.append(_lay(_sample(["ixaru", "countess_orsolya", "sprout", "greenhollow"][i]), -2.2 + i * 1.5, 0, {}, "card"))
	_step = func(t: float) -> void: for i in 4: row[i].set_mode("tile" if fmod(t, 3) > 0.5 + i * 0.09 else "card")

## A crowded table from the real camera.
func _show_board() -> void:
	var units := _units()
	var words := func(slug: String) -> PackedStringArray:
		var out := PackedStringArray()
		for part in _sample(slug).text.replace("\n", ",").split(","):
			var word := part.strip_edges().to_upper().replace(" ", "_")
			if word and RegEx.create_from_string("^[A-Z_]+$").search(word): out.append(word)
		return out
	for i in 7: _lay(_sample(units[i]), -3.9 + i * 1.3, 2, {"keywords": words.call(units[i]), "summoning_sick": i == 5, "halo": "playable" if i < 2 else "none"})
	for i in 7:
		var slug := units[(i + 6) % units.size()]
		_lay(_sample(slug), -3.9 + i * 1.3, -1.7, {"keywords": words.call(slug), "damage": 1 if i == 3 else 0, "halo": "target" if i == 2 else "none"})
	var lands := CardSamples.LANDS.keys()
	for i in 8: _lay(_sample(lands[4 if i % 2 else 0]), -4.2 + i * 1.2, 4.3, {"tapped": i > 5})
	for i in 8: _lay(_sample(lands[1 if i % 2 else 2]), -4.2 + i * 1.2, -3.9)
	for i in 7:
		var k := i - 3
		var c := _hang(_sample(CardSamples.slugs()[i * 3]), Vector2(_screen.x * (0.5 + k * 0.066), _screen.y * 0.97 + k * k * 3), _screen.x * 0.1, Vector3(0, 0, -k * 0.045))
		c.position.z += i * 0.05
		c.set_status(_status({"halo": "playable" if i % 2 else "none"}))

func _show_many() -> void:
	var slugs := CardSamples.slugs()
	for i in 60: _lay(_sample(slugs[i % slugs.size()]), -6.6 + (i % 12) * 1.2, -2.6 + floori(i / 12.0) * 1.2)

func _show_portraits() -> void:
	table.visible = false
	var slugs := CardSamples.slugs()
	for i in int(_options.get("n", "15")):
		_picture(await _cards.portrait(CardSamples.make(slugs[(i * 7) % slugs.size()], STYLES[i % 5], i % 7 == 6), 210))

func _show_glyphs() -> void:
	table.visible = false
	for size: float in [96, 40, 20]: for symbol: String in ["W", "U", "B", "R", "G", "C", "T", "X", "0", "2", "12", "W/U", "2/W"]: _picture(CardFactory.glyph(symbol, size))

func _picture(texture: Texture2D) -> void:
	var picture := TextureRect.new()
	picture.texture = texture
	picture.size_flags_vertical = Control.SIZE_SHRINK_BEGIN
	pictures.add_child(picture)
