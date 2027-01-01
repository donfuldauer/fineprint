# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name DeckCard
extends UiButton
## A deck as a tall picture.

var _shift := Vector2.ZERO
var _aim := Vector2.ZERO

func fill(deck: UiTypes.DeckListing, card: CardFace = null) -> DeckCard:
	named(deck.name)
	accessibility_description = deck.description
	var cover := %Cover as ArtPicture
	cover.hue = UiKit.hue(deck.colors)
	cover.shade = ArtPicture.Shade.TEXT
	cover.show_front(deck, card)
	(%Name as Label).text = deck.name
	(%Text as Label).text = "Not ready to play" if deck.unfinished else deck.description
	for c in deck.colors:
		var gem := TextureRect.new()
		gem.texture = UiKit.symbol(c, 22, self)
		gem.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
		gem.custom_minimum_size = Vector2(22, 22)
		gem.mouse_filter = MOUSE_FILTER_IGNORE
		%Colors.add_child(gem)
	return self

func _ready() -> void:
	super()
	toggled.connect(_light.unbind(1))
	mouse_entered.connect(_light)
	mouse_exited.connect(func() -> void:
		_aim = Vector2.ZERO
		set_process(true)
		_light())
	_light()

func _light() -> void:
	(%Rim as Control).theme_type_variation = &"DeckRimOn" if button_pressed else &"DeckRim"
	(%Edge as FrameEdge).lit = button_pressed
	(%Cover as ArtPicture).grade = Vector2.ONE if button_pressed or is_hovered() else Vector2(0.72, 0.72)

func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseMotion and not UiKit.still:
		_aim = ((event as InputEventMouseMotion).position / size * 2.0 - Vector2.ONE).clampf(-1, 1)
		set_process(true)

func _process(delta: float) -> void:
	_shift = _shift.lerp(_aim, 1.0 - exp(-delta * 10.0))
	var cover := %Cover as ArtPicture
	cover.zoom = 1.1 * (1.0 + 0.05 * _shift.length())
	cover.drift = -_shift * Vector2(0.026, 0.022)
	cover.lean = _shift * deg_to_rad(10)
	(%Edge as FrameEdge).lean = cover.lean
	(%Rim as Control).modulate.a = 1.0 - 0.5 * _shift.length() * 0.7
	(%Words as Control).offset_transform_enabled = true
	(%Words as Control).offset_transform_position = _shift * Vector2(5, 3)
	if _shift.distance_to(_aim) < 0.002: set_process(false)
