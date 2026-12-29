# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Checks that the text of every card fits in every style, clear of the plaque and of the mana cost:
##   godot --headless --path . --script res://cards/tools/check_text.gd
## Prints every problem and ends with exit code 1 when there is one.

const DATA := "res://shared/data/lumen.json"
const COLORS := ["W", "U", "B", "R", "G"]

var _problems := 0
var _checked := 0
var _cut := 0

func _initialize() -> void:
	# Fonts and controls are ready after the first frame.
	await process_frame
	var data: Dictionary = JSON.parse_string(FileAccess.get_file_as_string(DATA))
	var faces: Array[CardFace] = []
	for id: String in data.cards: faces.append(_face(id, data.cards[id]))
	faces.append_array(_hard_cases())
	for style in CardFactory.STYLES:
		var sheet: PrintSheet = (load("res://cards/faces/%s.tscn" % style) as PackedScene).instantiate()
		root.add_child(sheet)
		for face in faces:
			sheet.show_face(face)
			_check_sheet(sheet, face, style)
		sheet.queue_free()
	var tile: TileSheet = (load("res://cards/faces/tile.tscn") as PackedScene).instantiate()
	root.add_child(tile)
	for face in faces:
		tile.show_face(face)
		_check_line(tile.title, face, "tile")
		_check_numbers(tile.stats, face, "tile")
	print("%d faces, %d problems, %d lines shortened with an ellipsis" % [_checked, _problems, _cut])
	quit(1 if _problems else 0)

func _face(id: String, card: Dictionary) -> CardFace:
	var face := CardFace.new()
	face.id = id
	face.name = card.name
	face.cost = card.cost
	face.colors = PackedStringArray(card.colors)
	for type: String in card.types: face.types.append(type.to_upper())
	face.type_line = card.typeLine
	face.text = card.description
	face.flavor = card.flavor
	face.has_stats = card.power != null
	if face.has_stats:
		face.power = int(card.power)
		face.toughness = int(card.toughness)
		face.base_power = face.power
		face.base_toughness = face.toughness
	if card.loyalty != null: face.loyalty = int(card.loyalty)
	face.rarity = card.rarity
	face.token = card.token
	if card.land != null: face.land_colors = [str(card.land)]
	return face

## Long cards that no set of ours has, but that a deck of the player may have.
func _hard_cases() -> Array[CardFace]:
	var all: Array[CardFace] = []
	for words: int in [30, 60, 90, 120]:
		for symbols: int in [0, 5, 9]:
			var face := CardFace.new()
			face.id = "hard.%d.%d" % [words, symbols]
			face.name = "Archivist of the Seventeenth Unfinished Library"
			face.cost = "{W}".repeat(symbols)
			face.colors = ["W"]
			face.types = ["CREATURE"]
			face.type_line = "Legendary Artifact Creature — Shapeshifter Wizard Advisor"
			var text := PackedStringArray()
			for i in words: text.append(["whenever", "a", "creature", "enters,", "{2}{W/U}", "vigilance", "you", "draw\n", "it", "counters"][i * 7 % 10])
			face.text = " ".join(text)
			face.flavor = "A very long line that should leave first."
			face.has_stats = true
			face.power = 12
			face.toughness = 13
			all.append(face)
	return all

func _check_sheet(sheet: PrintSheet, face: CardFace, style: String) -> void:
	_checked += 1
	var stats: StatsLabel = sheet.get_node(^"Stats")
	for part in sheet.get_children():
		if not (part as CanvasItem).visible: continue
		if part is FitLabel: _check_line(part, face, style)
		if part is RulesLabel: _check_rules(part, stats, face, style)
	if stats.visible: _check_numbers(stats, face, style)

func _check_line(line: FitLabel, face: CardFace, style: String) -> void:
	var room := line.span()
	var printed: Array = line.fit(line.text(), room.y - room.x)
	if PrintText.width(line.font, printed[0]) * printed[1] > room.y - room.x + 0.6: _report(face, style, "%s is wider than its plate" % line.name)
	if printed[0] != line.text():
		_cut += 1
		# The tile is small, and its name plate cuts long names, as in the web version.
		if not face.id.begins_with("hard.") and style != "tile": _report(face, style, "%s is cut to \"%s\"" % [line.name, printed[0]])

func _check_rules(rules: RulesLabel, stats: StatsLabel, face: CardFace, style: String) -> void:
	var set_text := rules.arrange(face.text, face.flavor, stats.visible)
	if set_text.height > rules.size.y + 0.5: _report(face, style, "rules are %d high in a box of %d" % [set_text.height, rules.size.y])
	if not rules.fits(set_text): _report(face, style, "rules run into the plaque")
	var numbers := stats.get_rect()
	for box in rules.boxes(set_text):
		if box.position.x < -0.5 or box.end.x > rules.size.x + 0.5: _report(face, style, "a line leaves the box")
		if stats.visible and Rect2(box.position + rules.position, box.size).intersects(numbers.grow_individual(0, -4, 0, 0)): _report(face, style, "a line touches the numbers")

func _check_numbers(stats: StatsLabel, face: CardFace, style: String) -> void:
	if stats.visible and stats.printed_width() > stats.size.x + 0.5: _report(face, style, "numbers are wider than the plaque")

func _report(face: CardFace, style: String, what: String) -> void:
	_problems += 1
	print("%s, %s: %s" % [face.id, style, what])
