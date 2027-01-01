# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name UiKit
extends RefCounted
## What every part of the interface shares: pictures from the game, sizes, sounds, plain words.
##
## Sizes in the scenes are pixels at the normal text size. `follow` sets the content scale of the
## window from its size, its density and the text size, so scenes, fonts and icons scale together.

## The game sets these three. Clear them (`Callable()`) before quitting when they hold lambdas.
## func(face: CardFace, width: int) -> Texture2D. Awaited. `width` is in screen pixels.
static var portrait: Callable
## func(symbol: String, size: int) -> Texture2D for a mana or cost symbol, in screen pixels.
static var glyph: Callable
## func(slug: String) -> Texture2D for an illustration. The packaged art unless the game says otherwise.
static var art: Callable = _packaged_art
## No long travel, no loops that catch the eye.
static var still := false
static var text_scale := 1.0
## The last input came from keys or a gamepad, so focus must be visible and useful.
static var by_keyboard := false
## Fingers use the interface, so nothing to press is smaller than FINGER.
static var touch := OS.has_feature("mobile")

const THEME: Theme = preload("res://ui/theme.tres")
const GLASS: ShaderMaterial = preload("res://ui/materials/glass.tres")
const FINGER := 44.0
const COLOR_NAMES := {"W": "white", "U": "blue", "B": "black", "R": "red", "G": "green", "C": "colorless", "T": "tap"}

static var _icons := {}
static var _symbols: RegEx
static var _windows: Array[int] = []

# ------------------------------------------------------------------------ size

## Keeps the scale of the window right from now on. Safe to call again.
static func follow(node: Node) -> void:
	_pad_buttons()
	var window := node.get_window()
	if window.get_instance_id() not in _windows:
		_windows.append(window.get_instance_id())
		window.size_changed.connect(rescale.bind(window))
	rescale(window)

## Godot binds the D-pad and the stick by itself, but no buttons to accept and cancel.
static func _pad_buttons() -> void:
	for pair: Array in [[&"ui_accept", JOY_BUTTON_A], [&"ui_cancel", JOY_BUTTON_B]]:
		if InputMap.action_get_events(pair[0]).any(func(e: InputEvent) -> bool: return e is InputEventJoypadButton): continue
		var press := InputEventJoypadButton.new()
		press.button_index = pair[1]
		press.device = -1
		InputMap.action_add_event(pair[0], press)

static func rescale(window: Window) -> void:
	var factor := density() * rem(Vector2(window.size) / density()) / 16.0
	if not is_equal_approx(window.content_scale_factor, factor): window.content_scale_factor = factor

## Screen pixels for each layout pixel of a normal display.
static func density() -> float:
	if DisplayServer.get_name() == "headless": return 1.0
	var scale := DisplayServer.screen_get_scale()
	if scale <= 1.0 and OS.has_feature("windows"): scale = snappedf(DisplayServer.screen_get_dpi() / 96.0, 0.25)
	return clampf(scale, 1.0, 4.0)

## Text grows with the room there is, as in the web version.
static func rem(room: Vector2) -> float:
	var base := 16.0
	if room.y <= 480 or room.x <= 480: base = 14.0
	if room.x >= 1700 and room.y >= 900: base = 20.0
	if room.x >= 2400 and room.y >= 1300: base = 26.0
	return base * text_scale

## Size of the window in display pixels, which decides about the layout. Not scaled by the text size.
static func room(node: CanvasItem) -> Vector2:
	var window := node.get_window()
	return node.get_viewport_rect().size * (window.content_scale_factor / density() if window else 1.0)
## Large text takes the room of a wide window, so it counts here too.
static func phone(node: CanvasItem) -> bool: return minf(room(node).x, node.get_viewport_rect().size.x) <= 600
static func narrow(node: CanvasItem) -> bool: return minf(room(node).x, node.get_viewport_rect().size.x) <= 760
static func low(node: CanvasItem) -> bool: return room(node).y <= 480
static func pixels(node: CanvasItem) -> float:
	var window := node.get_window()
	return window.content_scale_factor if window else 1.0

## Least side of something to press, in the units of the layout. 0 for a mouse.
static func finger(node: Node) -> float:
	if not touch: return 0.0
	var window := node.get_window() if node.is_inside_tree() else null
	return ceilf(FINGER * density() / window.content_scale_factor) if window else FINGER

static func apply_settings(node: Node, settings: UiTypes.Settings) -> void:
	still = settings.reduced_motion
	text_scale = clampf(settings.text_scale if settings.text_scale > 0 else 1.0, 0.9, 1.4)
	follow(node)

## The two accents of a battlefield's mood.
static func set_accents(a: Color, b: Color) -> void:
	THEME.set_color(&"accent", &"Lumen", a)
	THEME.set_color(&"accent_2", &"Lumen", b)
	GLASS.set_shader_parameter(&"accent", b)

## Low quality replaces the blur behind panels by a plain dark plate.
static func set_quality(tier: String) -> void: GLASS.set_shader_parameter(&"clear", tier != "low")

static func note_input(event: InputEvent) -> void:
	if event is InputEventScreenTouch and not touch: use_touch()
	if event is InputEventMouseButton or event is InputEventScreenTouch: by_keyboard = false
	elif event is InputEventKey or event is InputEventJoypadButton: by_keyboard = true
	elif event is InputEventJoypadMotion and absf((event as InputEventJoypadMotion).axis_value) > 0.5: by_keyboard = true

## Makes room for fingers from now on.
static func use_touch() -> void:
	touch = true
	for id in _windows:
		var window := instance_from_id(id) as Window
		if window: window.propagate_notification(Control.NOTIFICATION_THEME_CHANGED)

# --------------------------------------------------------------------- pictures

static func color(name: StringName) -> Color: return THEME.get_color(name, &"Lumen")

## One hue for a set of colors: gold for several, steel for none.
static func hue(colors: PackedStringArray) -> Color:
	return color("hue_" + ("M" if colors.size() > 1 else colors[0] if colors.size() == 1 else "C"))

## An icon drawn sharp at `size` layout pixels.
static func icon(name: String, size := 20) -> Texture2D:
	if name == "": return null
	var key := "%s:%d" % [name, size]
	if key not in _icons:
		var source := load("res://ui/icons/%s.svg" % name) as DPITexture
		_icons[key] = source if source == null or size == 24 else DPITexture.create_from_string(source.get_source(), size / 24.0)
	return _icons[key]

static func symbol(name: String, size: int, node: CanvasItem) -> Texture2D:
	return glyph.call(name, ceili(size * pixels(node))) if glyph.is_valid() else null

static func _packaged_art(slug: String) -> Texture2D:
	var path := "res://shared/art/%s.webp" % slug
	return load(path) if slug and ResourceLoader.exists(path) else null

# ------------------------------------------------------------------------ text

## Writes text in which "{G}" and friends become symbols. Everything else stays literal.
static func write(into: RichTextLabel, text: String, size := 16) -> void:
	into.set_meta(&"text", text)
	into.clear()
	append(into, text, size)

static func append(into: RichTextLabel, text: String, size := 16) -> void:
	if _symbols == null: _symbols = RegEx.create_from_string("\\{([^{}\\s]{1,6})\\}")
	var at := 0
	for found in _symbols.search_all(text):
		if found.get_start() > at: into.add_text(text.substr(at, found.get_start() - at))
		# The symbols of one price stay on one line.
		elif at > 0: into.add_text("\u202f")
		var name := found.get_string(1)
		var picture := symbol(name, size, into)
		if picture: into.add_image(picture, size, size, Color.WHITE, INLINE_ALIGNMENT_CENTER, Rect2(), null, false, "", RichTextLabel.IMAGE_UNIT_PIXEL, RichTextLabel.IMAGE_UNIT_PIXEL, symbol_name(name))
		else: into.add_text("(" + name + ")")
		at = found.get_end()
	if at < text.length(): into.add_text(text.substr(at))

## A paragraph that wraps, or with `line` a piece that keeps to one line.
static func rich(text: String, style: StringName, size := 16, line := false) -> RichTextLabel:
	var out := RichTextLabel.new()
	out.theme_type_variation = style
	out.fit_content = true
	out.scroll_active = false
	out.autowrap_mode = TextServer.AUTOWRAP_OFF if line else TextServer.AUTOWRAP_WORD_SMART
	out.mouse_filter = Control.MOUSE_FILTER_IGNORE
	out.focus_mode = Control.FOCUS_NONE
	out.size_flags_horizontal = Control.SIZE_SHRINK_BEGIN if line else Control.SIZE_EXPAND_FILL
	out.size_flags_vertical = Control.SIZE_SHRINK_CENTER
	# Pictures of symbols need the screen, so what was written before is written again there.
	out.set_meta(&"text", text)
	out.tree_entered.connect(func() -> void: write(out, out.get_meta(&"text"), size))
	out.accessibility_name = text
	return out

static func label(text: String, style: StringName = &"Label", wrap := false) -> Label:
	var out := Label.new()
	out.theme_type_variation = style
	out.text = text
	out.mouse_filter = Control.MOUSE_FILTER_IGNORE
	if wrap:
		out.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
		out.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	return out

## What the engine did not read of a card. The words come from a file that nobody checked, so nothing in
## them becomes a symbol or markup.
static func gap_list(lines: PackedStringArray) -> VBoxContainer:
	var out := VBoxContainer.new()
	out.mouse_filter = Control.MOUSE_FILTER_IGNORE
	for line in lines: out.add_child(label(line, &"Warn", true))
	return out

## Shows how far an import is.
static func fill_bar(bar: ProgressBar, progress: UiTypes.ImportProgress) -> void:
	bar.indeterminate = progress.total <= 0 and not still
	bar.max_value = maxi(progress.total, 1)
	bar.value = progress.done if progress.total > 0 else 0

## Sets the size and the height of the line as a part of the size, which a label can't do itself.
static func tight(node: Label, size: int, line: float, font: Font = null, tracking := 0.0) -> void:
	var base := font if font else node.get_theme_font(&"font")
	if base.has_meta(&"loose"): base = base.get_meta(&"loose")
	var spare := roundi(base.get_height(size) - size * line)
	var narrow: FontVariation = base.duplicate() if base is FontVariation else FontVariation.new()
	if not base is FontVariation: narrow.base_font = base
	narrow.spacing_top -= floori(spare * 0.5)
	narrow.spacing_bottom -= ceili(spare * 0.5)
	if tracking: narrow.spacing_glyph = roundi(size * tracking)
	narrow.set_meta(&"loose", base)
	node.add_theme_font_override(&"font", narrow)
	node.add_theme_font_size_override(&"font_size", size)

static func symbol_name(name: String) -> String:
	if name in COLOR_NAMES: return COLOR_NAMES[name]
	if name.is_valid_int(): return name + " generic"
	return " or ".join(Array(name.split("/")).map(func(s: String) -> String: return COLOR_NAMES.get(s, s)))

## "DECLARE_BLOCKERS" or "someId" to words with a leading capital.
static func words(text: Variant) -> String:
	var s := RegEx.create_from_string("([a-z])([A-Z])").sub(str(text), "$1 $2", true)
	s = RegEx.create_from_string("[_.]+").sub(s, " ", true).strip_edges().to_lower()
	return s.left(1).to_upper() + s.substr(1)

static func plural(n: int, one: String, many := "") -> String:
	return "%d %s" % [n, one if n == 1 else many if many else one + "s"]

# --------------------------------------------------------------- sound, movement

static func sfx(name: String, options := {}) -> void:
	var tree := Engine.get_main_loop() as SceneTree
	var sound := tree.root.get_node_or_null(^"Sound") as SoundBoard if tree else null
	if sound and name: sound.sfx(name, options)

## Fades a control in while it glides to its place.
static func enter(node: Control, delay := 0.0, from := Vector2(0, 14), seconds := 0.45) -> void:
	if still or not node.is_inside_tree(): return
	node.modulate.a = 0.0
	node.offset_transform_enabled = true
	node.offset_transform_position = from
	var t := node.create_tween().set_parallel().set_ease(Tween.EASE_OUT).set_trans(Tween.TRANS_EXPO)
	t.tween_property(node, ^"modulate:a", 1.0, seconds).set_delay(delay)
	t.tween_property(node, ^"offset_transform_position", Vector2.ZERO, seconds).set_delay(delay)

static func leave(node: Control, by := Vector2(0, -8), seconds := 0.3) -> void:
	if still or not node.is_inside_tree(): return node.queue_free()
	node.offset_transform_enabled = true
	var t := node.create_tween().set_parallel()
	t.tween_property(node, ^"modulate:a", 0.0, seconds)
	t.tween_property(node, ^"offset_transform_position", by, seconds)
	t.chain().tween_callback(node.queue_free)

static func clear(node: Node) -> void:
	for child in node.get_children():
		node.remove_child(child)
		child.queue_free()

## Every button below `node`, in order.
static func buttons(node: Node) -> Array[BaseButton]:
	var out: Array[BaseButton] = []
	out.assign(node.find_children("*", "BaseButton", true, false))
	return out

## Puts the focus on the first control that can take it.
static func focus_first(node: Node) -> void:
	for c: Control in node.find_children("*", "Control", true, false):
		if c.focus_mode == Control.FOCUS_ALL and c.is_visible_in_tree() and not (c is BaseButton and (c as BaseButton).disabled): return c.grab_focus(not by_keyboard)
