# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name HudToast
extends GlassPanel
## A short message that goes by itself.

func fill(text: String, tone: String) -> HudToast:
	var bad := tone == "error"
	(%Text as Label).text = text
	(%Text as Label).add_theme_color_override(&"font_color", Color("#ffd0c3") if bad else UiKit.color(&"ink"))
	(%Icon as UiIcon).symbol = "warning" if bad else "lens"
	(%Icon as UiIcon).modulate = UiKit.color(&"bad" if bad else &"gold")
	accessibility_name = text
	return self

func _ready() -> void:
	(%Text as Control).custom_minimum_size.x = minf((%Text as Label).get_theme_font(&"font").get_string_size((%Text as Label).text, HORIZONTAL_ALIGNMENT_LEFT, -1, 14).x + 2.0, minf(400.0, get_viewport_rect().size.x * 0.92 - 80.0))
	UiKit.enter(self, 0.0, Vector2(0, 14), 0.35)
	await get_tree().create_timer(maxf(2.6, (%Text as Label).text.length() * 0.065)).timeout
	UiKit.leave(self)
