# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Display
extends RefCounted
## The window of the game: full screen as a window, full screen alone, or a window of some size.

## Heights of pictures and windows that are offered, all 16:9.
const HEIGHTS: Array[int] = [720, 900, 1080, 1440, 2160]
## Options of Godot that choose a window themselves, which tests and pictures use.
const ASKED: Array[String] = ["--resolution", "--windowed", "-w", "--fullscreen", "-f", "--maximized", "-m", "--position"]

static var _shown := ""

## Follows the settings when they changed. A window that the player resized stays as it is.
static func apply(window: Window, settings: UiTypes.Settings) -> void:
	var now := "%s %d" % [settings.display, settings.window_height if settings.display == "window" else 0]
	if now == _shown: return
	var first := _shown == ""
	_shown = now
	if DisplayServer.get_name() == "headless" or (first and _is_asked()): return
	if settings.display == "window":
		if window.mode != Window.MODE_WINDOWED: window.mode = Window.MODE_WINDOWED
		_resize(window, settings.window_height)
	else: window.mode = Window.MODE_EXCLUSIVE_FULLSCREEN if settings.display == "exclusive" else Window.MODE_FULLSCREEN

## Heights that fit the screen with the frame of a window.
static func window_heights(window: Window) -> Array[int]:
	var room := DisplayServer.screen_get_usable_rect(window.current_screen).size
	return HEIGHTS.filter(func(h: int) -> bool: return h < room.y and h * 16 / 9 <= room.x)

## Heights below that of the screen.
static func picture_heights(window: Window) -> Array[int]:
	return HEIGHTS.filter(func(h: int) -> bool: return h < DisplayServer.screen_get_size(window.current_screen).y)

## In pixels. 0 stands for a usual size, which counts pixels of an ordinary screen: a dense one has more.
static func _resize(window: Window, height: int) -> void:
	var screen := DisplayServer.screen_get_usable_rect(window.current_screen)
	var wanted := Vector2(height * 16.0 / 9.0, height) if height > 0 else Vector2(1280, 720) * UiKit.density()
	window.size = Vector2i(wanted.min(Vector2(screen.size) * (1.0 if height > 0 else 0.9)))
	window.position = screen.position + (screen.size - window.size) / 2

static func _is_asked() -> bool:
	for option in ASKED: if option in OS.get_cmdline_args(): return true
	return false
