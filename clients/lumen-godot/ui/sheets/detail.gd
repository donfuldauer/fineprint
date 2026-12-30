# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name DetailSheet
extends UiSheet
## One card, large, with help for its keywords and what is true for it right now. In the gallery it
## also offers the five treatments and foil.

signal browsed(face: CardFace)
signal customized(face: CardFace, style: String, foil: bool)

const STYLES: Dictionary[String, String] = {"standard": "Classic", "borderless": "Borderless", "comic": "Comic", "glass": "Stained glass", "retro": "Retro"}

var _faces: Array[CardFace] = []
var _at := 0
var _notes: PackedStringArray
## func(face: CardFace) -> PackedStringArray. Awaited. What the engine did not read of it.
var _unread: Callable
var _customize := false
var _picture: CardPicture
var _style := ""
var _foil := false

static func show_card(host: Control, face: CardFace, notes := PackedStringArray(), browse: Array[CardFace] = [], at := 0, customize := false, unread := Callable()) -> DetailSheet:
	var sheet := (load("res://ui/sheets/detail.tscn") as PackedScene).instantiate() as DetailSheet
	sheet._notes = notes
	if browse: sheet._faces = browse
	else: sheet._faces = [face]
	sheet._at = at
	sheet._customize = customize
	sheet._unread = unread
	sheet.open(host)
	return sheet

func _ready() -> void:
	(%Close as UiButton).pressed.connect(dismiss)
	(%Prev as UiButton).pressed.connect(step.bind(-1))
	(%Next as UiButton).pressed.connect(step.bind(1))
	(%Prev as Control).visible = _faces.size() > 1
	(%Next as Control).visible = _faces.size() > 1
	resized.connect(_fit)
	_paint()

func step(by: int) -> void:
	_at = posmod(_at + by, _faces.size())
	_paint()
	browsed.emit(_faces[_at])
	UiKit.sfx("ui.click")

func _unhandled_input(event: InputEvent) -> void:
	if _faces.size() > 1:
		if event.is_action_pressed(&"ui_left"): step(-1)
		elif event.is_action_pressed(&"ui_right"): step(1)
	super(event)

func _fit() -> void:
	if _picture == null: return
	var room := get_viewport_rect().size
	var narrow := UiKit.narrow(self)
	(%Split as BoxContainer).vertical = narrow
	(%Split as BoxContainer).add_theme_constant_override(&"separation", int(clampf(room.x * 0.04, 19.0, 57.6)))
	var width := minf(room.x * 0.68, room.y * 0.42) if narrow else minf(minf(400.0, room.y * 0.56), room.x * 0.4)
	_picture.card_width = floorf(width)
	# Below the close button on a phone, and at the top beside a long text.
	(%Stage as BoxContainer).alignment = BoxContainer.ALIGNMENT_END
	(%Stage as Control).custom_minimum_size.y = roundf(width * 1.4) + 32.0 if narrow else 0.0
	(%Stage as Control).size_flags_vertical = SIZE_SHRINK_BEGIN if UiKit.low(self) else SIZE_SHRINK_CENTER
	(%Info as Control).custom_minimum_size.x = room.x - 48.0 if narrow else minf(456.0, room.x - width - 32.0 - 110.0 - clampf(room.x * 0.04, 19.0, 57.6))

func _paint() -> void:
	var face := _faces[_at]
	accessibility_name = face.name
	UiKit.clear(%Stage)
	_picture = CardPicture.new(face, 360)
	_picture.mouse_filter = Control.MOUSE_FILTER_PASS
	%Stage.add_child(_picture)
	_picture.follow_pointer(_picture, 14.0)
	(%Name as Label).text = face.name
	UiKit.clear(%Cost)
	if face.cost: %Cost.add_child(UiKit.rich(face.cost, &"RichTitle", 26, true))
	(%Type as Label).text = face.type_line
	(%Rarity as Label).text = UiKit.words(face.rarity)
	(%Rarity as Label).add_theme_color_override(&"font_color", UiKit.color(face.rarity))
	UiKit.clear(%More)
	for line in face.text.split("\n", false): _add(UiKit.rich(line, &"RichProse", 17))
	if face.flavor: _add(UiKit.rich(face.flavor, &"RichFlavor", 16))
	if face.has_stats: _stats(face)
	_glossary(face)
	if _notes:
		_divide("Right now")
		var list := VBoxContainer.new()
		for n in _notes: list.add_child(UiKit.rich(n, &"RichBody", 15))
		_add(list)
	if _unread.is_valid():
		var box := VBoxContainer.new()
		box.hide()
		_add(box)
		_tell_unread(face, box)
	if _customize: _treatments(face)
	_fit()

## The answer may come when another card is open already.
func _tell_unread(face: CardFace, box: Variant) -> void:
	var lines: PackedStringArray = await _unread.call(face)
	if lines.is_empty() or not is_instance_valid(box) or box.is_queued_for_deletion(): return
	var title := preload("res://ui/parts/divider.tscn").instantiate() as Divider
	title.text = "Not fully read"
	box.add_child(title)
	box.add_child(UiKit.gap_list(lines))
	box.show()

func _add(node: Control) -> void: %More.add_child(node)
func _divide(text: String) -> void:
	var d := preload("res://ui/parts/divider.tscn").instantiate() as Divider
	d.text = text
	_add(d)

func _stats(face: CardFace) -> void:
	var line := HBoxContainer.new()
	line.add_child(UiKit.label("%d / %d" % [face.power, face.toughness], &"Stats"))
	if face.base_power != face.power or face.base_toughness != face.toughness:
		var printed := UiKit.label("Printed as %d / %d" % [face.base_power, face.base_toughness], &"Hint")
		printed.size_flags_vertical = SIZE_SHRINK_CENTER
		line.add_child(printed)
	_add(line)

func _glossary(face: CardFace) -> void:
	var known := UiWords.keywords_of(face)
	if known.is_empty(): return
	var box := PanelContainer.new()
	box.theme_type_variation = &"GlossaryBox"
	var grid := GridContainer.new()
	grid.columns = 2
	grid.add_theme_constant_override(&"h_separation", 14)
	grid.add_theme_constant_override(&"v_separation", 5)
	for id in known:
		var name_ := UiKit.label(UiWords.KEYWORDS[id][0], &"Value")
		name_.size_flags_vertical = SIZE_SHRINK_BEGIN
		grid.add_child(name_)
		grid.add_child(UiKit.rich(UiWords.KEYWORDS[id][1], &"RichBody", 14))
	box.add_child(grid)
	_add(box)

func _treatments(face: CardFace) -> void:
	_style = face.style
	_foil = face.foil
	_divide("Treatment")
	var row := AutoGrid.new()
	row.columns = STYLES.size()
	row.gap = Vector2(8, 8)
	row.accessibility_name = "Card treatment"
	var group := ButtonGroup.new()
	for style in STYLES:
		var look := face.duplicate() as CardFace
		look.style = style
		look.foil = false
		var b := preload("res://ui/sheets/treatment.tscn").instantiate() as UiButton
		b.button_group = group
		b.named(STYLES[style])
		(b.get_node(^"%Label") as Label).text = STYLES[style]
		var picture := CardPicture.new(look)
		picture.shadow = 0.0
		b.get_node(^"%Slot").add_child(picture)
		b.toggled.connect(func(on: bool) -> void:
			picture.chosen = on
			(b.get_node(^"%Label") as Label).add_theme_color_override(&"font_color", UiKit.color(&"gold_hi" if on else &"dim")))
		b.button_pressed = style == face.style
		b.pressed.connect(func() -> void: _apply(style, _foil))
		row.add_child(b)
	_add(row)
	var foil := (preload("res://ui/parts/toggle_row.tscn").instantiate() as ToggleRow)
	foil.setup("Foil finish", "", _foil, func(on: bool) -> void: _apply(_style, on))
	_add(foil)

func _apply(style: String, foil: bool) -> void:
	_style = style
	_foil = foil
	var look := _faces[_at].duplicate() as CardFace
	look.style = style
	look.foil = foil
	_faces = _faces.duplicate()
	_faces[_at] = look
	_picture.show_face(look)
	customized.emit(look, style, foil)
