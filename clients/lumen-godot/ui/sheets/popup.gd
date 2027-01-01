# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PopupSheet
extends UiSheet
## A small sheet that is filled from code: a title, whatever belongs under it, and a row of buttons.

var body := VBoxContainer.new()
var actions := HFlowContainer.new()

static func show_popup(host: Control, title: String, width := 460.0) -> PopupSheet:
	var out := PopupSheet.new()
	out.theme = UiKit.THEME
	out.accessibility_name = title
	var shade := ColorRect.new()
	shade.color = Color(0.02, 0.015, 0.035, 0.78)
	shade.mouse_filter = MOUSE_FILTER_IGNORE
	shade.set_anchors_preset(PRESET_FULL_RECT)
	out.add_child(shade)
	var center := CenterContainer.new()
	center.set_anchors_preset(PRESET_FULL_RECT)
	center.mouse_filter = MOUSE_FILTER_IGNORE
	out.add_child(center)
	var panel := GlassPanel.new()
	panel.theme_type_variation = &"GlassWide"
	panel.mouse_filter = MOUSE_FILTER_STOP
	panel.custom_minimum_size.x = minf(width, host.get_viewport_rect().size.x - 24.0)
	center.add_child(panel)
	var column := VBoxContainer.new()
	column.add_theme_constant_override(&"separation", 14)
	panel.add_child(column)
	column.add_child(UiKit.label(title, &"SheetTitle", true))
	out.body.add_theme_constant_override(&"separation", 10)
	column.add_child(out.body)
	out.actions.alignment = FlowContainer.ALIGNMENT_END
	out.actions.add_theme_constant_override(&"h_separation", 10)
	column.add_child(out.actions)
	out.open(host)
	return out

## A button in the last row. It closes the sheet first, unless it should stay.
func offer(text: String, run := Callable(), stay := false, style: StringName = &"Button") -> UiButton:
	var out := UiButton.make(text, func() -> void:
		if not stay: dismiss()
		if run.is_valid(): run.call(), style)
	actions.add_child(out)
	return out
