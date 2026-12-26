# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PauseSheet
extends UiSheet

signal log_requested
signal menu_requested
signal auto_pass_changed(on: bool)
signal concede_requested
signal exit_requested

func fill(state: UiTypes.HudState) -> void:
	(%Auto as ToggleRow).button_pressed = state != null and state.auto_pass
	(%Concede as Control).visible = state != null and state.can_concede

func _ready() -> void:
	(%Exit as Control).visible = OS.has_feature("pc")
	(%Back as UiButton).pressed.connect(dismiss)
	(%Auto as ToggleRow).toggled.connect(auto_pass_changed.emit)
	for pair: Array in [[%Log, log_requested], [%Main, menu_requested], [%Concede, concede_requested], [%Exit, exit_requested]]:
		(pair[0] as UiButton).pressed.connect(func() -> void:
			dismiss()
			(pair[1] as Signal).emit())
