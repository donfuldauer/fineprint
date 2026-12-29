# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name CardPalette
extends Resource
## Colors of the printed cards by mana letter: W U B R G, C colorless, M more than three colors.

const ORDER: PackedStringArray = ["W", "U", "B", "R", "G"]

## Light and glyphs.
@export var mana: Dictionary[String, Color] = {}
## Metal of the frame: the hue as an alloy.
@export var metal: Dictionary[String, Color] = {}
## Tint of the smoked glass.
@export var glass: Dictionary[String, Color] = {}
## Stock and ink of the retro style.
@export var paper: Dictionary[String, Color] = {}
@export var paper_dark: Dictionary[String, Color] = {}
@export var rarity: Dictionary[String, Color] = {}
@export var rarity_retro: Dictionary[String, Color] = {}

static var _shared: CardPalette

## Kept, because reading the file again would take a third of a millisecond for every hue.
static func shared() -> CardPalette:
	if _shared == null: _shared = load("res://cards/card_palette.tres")
	return _shared

## Colors that identify a card, in a fixed order. Never empty.
static func hues(face: CardFace) -> PackedStringArray:
	var from := face.colors if not face.colors.is_empty() else face.land_colors
	var found := PackedStringArray()
	for letter in ORDER: if letter in from: found.append(letter)
	return found if not found.is_empty() else PackedStringArray(["C"])

## Same, for a band of at most three colors: more of them become gold.
static func bands(face: CardFace) -> PackedStringArray:
	var found := hues(face)
	return found if found.size() <= 3 else PackedStringArray(["M"])

## Symbols of the gem: a land shows all mana it makes, and none if it makes none.
static func symbols(face: CardFace) -> PackedStringArray:
	return face.land_colors if "LAND" in face.types else hues(face).slice(0, 1)

## "W" as the letter of a mana glyph.
static func glyph_letter(hue: String) -> String:
	return "C" if hue == "M" else hue

## Printing ink of the retro style.
static func ink(hue: String) -> Color:
	return shared().paper_dark[hue].lerp(Color("#140a06"), 0.72)
