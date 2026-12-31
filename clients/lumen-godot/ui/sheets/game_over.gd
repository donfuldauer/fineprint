# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name GameOverSheet
extends UiSheet

signal rematch
signal left
## The sheet stays open.
signal replay_requested

const FIGURE := preload("res://ui/sheets/figure.tscn")

func fill(r: UiTypes.GameOver) -> void:
	accessibility_name = r.title
	var title := %Title as Label
	title.text = r.title
	title.set_instance_shader_parameter(&"cold", 1.0 if r.result < 0 else 0.0)
	(%Reason as Label).text = r.reason
	(%Score as Label).text = r.score
	(%Score as Control).visible = r.score != ""
	if r.goes_on:
		(%Again as PrimaryButton).title = "Next game"
		(%Leave as Button).text = "Leave the match"
	(%Seal as Control).theme_type_variation = &"SealLost" if r.result < 0 else &"Seal"
	(%Icon as UiIcon).symbol = "trophy" if r.result > 0 else "moon" if r.result < 0 else "table"
	(%Rays as Control).set_instance_shader_parameter(&"cold", 1.0 if r.result < 0 else 0.0)
	(%Rays as Control).self_modulate.a = 0.12 if r.result == 0 else 0.42
	var rows: Array[PackedStringArray] = [["Turns", str(r.turns)]]
	rows.append_array(r.stats)
	for i in rows.size():
		var f := FIGURE.instantiate()
		(f.get_node(^"%Value") as Label).text = rows[i][1]
		(f.get_node(^"%Label") as Label).text = rows[i][0]
		(f.get_node(^"%Line") as Control).visible = i > 0
		%Figures.add_child(f)
	(%Hash as Label).text = "Match record " + r.hash
	(%Again as BaseButton).pressed.connect(func() -> void:
		dismiss()
		rematch.emit())
	(%Replay as BaseButton).pressed.connect(replay_requested.emit)
	(%Leave as BaseButton).pressed.connect(func() -> void:
		dismiss()
		left.emit())

func _ready() -> void:
	(%Column as Control).custom_minimum_size.x = minf(544.0, get_viewport_rect().size.x - 32.0)
	var letter := roundi(clampf(get_viewport_rect().size.y * 0.1, 41.6, 80.0))
	UiKit.tight(%Title, letter, 1.25, preload("res://ui/type/title.tres"), 0.08)
	(%Title as Label).set_instance_shader_parameter(&"height", letter * 1.25)
	(%Seal as Control).visible = not UiKit.low(self)
	(%Rays as Control).set_instance_shader_parameter(&"moving", 0.0 if UiKit.still else 1.0)
	if UiKit.still: return
	var i := 0
	for part: Control in (%Seal as Control).get_parent().get_children():
		UiKit.enter(part, i * 0.07)
		i += 1
