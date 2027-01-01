# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MenuPage
extends Control
## One screen of the menus: a header, a scrolling body and sometimes a footer.

const GUTTER := 10.0
## Widest body. 0 uses the whole window.
@export var most_width := 0.0
var menus: Menus
var state: UiTypes.MenuState:
	get: return menus.state

func _ready() -> void:
	if has_node(^"%Back"): (%Back as UiButton).pressed.connect(func() -> void: menus.go("home"))
	resized.connect(fit)
	build()
	fit()

## Fills the page from `state`.
func build() -> void: pass
## New state with the same cards, decks and formats.
func sync() -> void: pass

func fit() -> void:
	if not has_node(^"%Pad"): return
	var side := clampf(size.x * 0.03, 14.4, 48.0)
	# Header and footer line up with the column of the body.
	var body := maxf(side, (size.x - GUTTER - most_width) * 0.5) if most_width > 0 else side
	var end := body + GUTTER if most_width > 0 else side
	for box: Control in [%Bar, %Foot] if has_node(^"%Foot") else [%Bar]:
		box.add_theme_constant_override(&"margin_left", int(body))
		box.add_theme_constant_override(&"margin_right", int(end))
		box.add_theme_constant_override(&"margin_top", 6 if UiKit.low(self) else int(clampf(size.y * 0.022, 13, 24)) if box == %Bar else 11)
		box.add_theme_constant_override(&"margin_bottom", 6 if UiKit.low(self) else int(clampf(size.y * 0.015, 10, 16)) if box == %Bar else 14)
	(%Pad as Control).add_theme_constant_override(&"margin_left", int(body))
	# Room for the scroll bar, so that nothing moves when it appears.
	(%Pad as Control).add_theme_constant_override(&"margin_right", int(body + GUTTER))

## Whether leaving this page would lose something.
func unsaved() -> bool: return false

## Where the keyboard starts.
func first_focus() -> Control: return null
