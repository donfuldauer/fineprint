# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SaveFile
extends RefCounted
## Loadout and settings of the player, kept as JSON in user://. Every field is checked when it is
## read, because the file may be old, damaged or edited.

const BATTLEFIELDS: PackedStringArray = ["ziggurat", "vesper", "neon", "meridian", "auto"]
const COMPANIONS: PackedStringArray = ["ember", "tock", "pip", "umbra", ""]
const SLEEVES: PackedStringArray = ["ember", "umbral", "prism", "gilded", "tidal", "static"]
const STYLES: PackedStringArray = ["standard", "borderless", "comic", "glass", "retro"]
const TIERS: PackedStringArray = ["low", "medium", "high", "ultra", "auto"]
const DISPLAYS: PackedStringArray = ["borderless", "exclusive", "window"]
const MOST_SIZE := 1024 * 1024

## Tests write elsewhere.
static var path := "user://lumen.json"

var loadout := UiTypes.Loadout.new()
var settings := UiTypes.Settings.new()

static func restore() -> SaveFile:
	var out := SaveFile.new()
	var raw := {}
	if FileAccess.file_exists(path) and FileAccess.get_size(path) <= MOST_SIZE:
		var reader := JSON.new()
		if reader.parse(FileAccess.get_file_as_string(path)) == OK and reader.data is Dictionary: raw = reader.data
	out._read_loadout(raw.get("loadout") if raw.get("loadout") is Dictionary else {})
	out._read_settings(raw.get("settings") if raw.get("settings") is Dictionary else {})
	return out

func _read_loadout(l: Dictionary) -> void:
	var typed: Variant = l.get("name")
	loadout.name = (typed as String).strip_edges().left(24) if typed is String else ""
	if loadout.name == "": loadout.name = "Wayfarer"
	loadout.battlefield = _pick(BATTLEFIELDS, l.get("battlefield"), "auto")
	loadout.companion = _pick(COMPANIONS, l.get("companion"), "ember")
	var avatar: Variant = l.get("avatar")
	loadout.avatar = avatar if avatar is String and RegEx.create_from_string("^[a-z0-9_]{1,40}$").search(avatar) else "ixaru"
	loadout.sleeve = _pick(SLEEVES, l.get("sleeve"), "ember")
	loadout.styles = _entries(l.get("styles"), func(v: Variant) -> bool: return v is String and v in STYLES)
	loadout.foils = _entries(l.get("foils"), func(v: Variant) -> bool: return v is bool)
	loadout.deck = int(_number(l.get("deck"), 0, 99, 0))
	loadout.best_of = 3 if l.get("best_of") is float and l.best_of == 3.0 else 1

func _read_settings(s: Dictionary) -> void:
	var v: Dictionary = s.get("volumes") if s.get("volumes") is Dictionary else {}
	settings.volumes = {"master": _number(v.get("master"), 0, 1, 0.8), "music": _number(v.get("music"), 0, 1, 0.55),
		"effects": _number(v.get("effects"), 0, 1, 0.8), "ambience": _number(v.get("ambience"), 0, 1, 0.5)}
	settings.quality = _pick(TIERS, s.get("quality"), "auto")
	settings.reduced_motion = _flag(s.get("reduced_motion"), DisplayServer.accessibility_should_reduce_animation() == 1)
	settings.text_scale = _number(s.get("text_scale"), 0.9, 1.4, 1)
	settings.auto_pass = _flag(s.get("auto_pass"), true)
	settings.auto_tap = _flag(s.get("auto_tap"), true)
	settings.order_graveyard = _flag(s.get("order_graveyard"), false)
	settings.stop_own_spell = _flag(s.get("stop_own_spell"), false)
	settings.stop_end_step = _flag(s.get("stop_end_step"), false)
	settings.speed = _number(s.get("speed"), 0.6, 1.6, 1)
	settings.pattern_halos = _flag(s.get("pattern_halos"), false)
	settings.display = _pick(DISPLAYS, s.get("display"), "borderless")
	settings.picture_height = int(_number(s.get("picture_height"), -1, 8640, 0))
	settings.window_height = int(_number(s.get("window_height"), 0, 8640, 0))
	settings.builder_width = _number(s.get("builder_width"), 96, 420, 176)
	settings.builder_sort = _pick(["color", "value", "name", "rarity"], s.get("builder_sort"), "color")
	settings.builder_only = _flag(s.get("builder_only"), true)
	settings.builder_grouping = _pick(["type", "value"], s.get("builder_grouping"), "type")

static func _pick(list: PackedStringArray, value: Variant, otherwise: String) -> String: return value if value is String and value in list else otherwise
static func _number(value: Variant, least: float, most: float, otherwise: float) -> float:
	return clampf(value, least, most) if value is float and is_finite(value) else otherwise
static func _flag(value: Variant, otherwise: bool) -> bool: return value if value is bool else otherwise
static func _entries(value: Variant, fits: Callable) -> Dictionary:
	var out := {}
	if value is Dictionary:
		for key: String in (value as Dictionary).keys().slice(0, 500): if fits.call(value[key]): out[key] = value[key]
	return out

## Writes beside the old file first, so that a crash never leaves half a file.
static func save(loadout_: UiTypes.Loadout, settings_: UiTypes.Settings) -> void:
	var file := FileAccess.open(path + ".new", FileAccess.WRITE)
	if file == null:
		# A locked folder still plays.
		push_warning("Settings cannot be saved: " + error_string(FileAccess.get_open_error()))
		return
	file.store_string(JSON.stringify({"loadout": _fields(loadout_), "settings": _fields(settings_)}, "\t"))
	file.close()
	DirAccess.rename_absolute(path + ".new", path)

static func _fields(of: Resource) -> Dictionary:
	var out := {}
	for p in (of.get_script() as Script).get_script_property_list(): if p.usage & PROPERTY_USAGE_STORAGE: out[p.name] = of.get(p.name)
	return out
