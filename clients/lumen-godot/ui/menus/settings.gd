# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage

## What the list of steps shows.
var _listed := ""

func build() -> void:
	var s := state.settings
	var percent := func(v: float) -> String: return "%d%%" % roundi(v * 100)
	var volume := func(v: float) -> String: return "%d%%" % roundi(v * 100) if v > 0 else "Off"
	for pair: Array in [[%Master, "master"], [%Music, "music"], [%Effects, "effects"], [%Ambience, "ambience"]]:
		(pair[0] as SlideRow).setup(0, 1, 0.05, s.volumes[pair[1]], volume).changed.connect(func(v: float) -> void:
			var volumes := state.settings.volumes.duplicate()
			volumes[pair[1]] = v
			menus.save_settings({"volumes": volumes}))
	(%Quality as Segments).wrap = UiKit.narrow(self)
	(%Quality as Segments).setup("Quality", ["Auto", "Low", "Medium", "High", "Ultra"], ["auto", "low", "medium", "high", "ultra"], s.quality).chosen.connect(func(v: Variant) -> void: menus.save_settings({"quality": v}))
	(%Display as Segments).wrap = UiKit.narrow(self)
	(%Display as Segments).setup("Display", ["Borderless", "Full screen", "Window"], ["borderless", "exclusive", "window"], s.display).chosen.connect(func(v: Variant) -> void:
		menus.save_settings({"display": v})
		_offer_sizes())
	for row: Control in [%DisplayRow, %ResolutionRow]: row.visible = OS.has_feature("pc")
	(%Resolution as Segments).chosen.connect(func(v: Variant) -> void: menus.save_settings({"window_height" if state.settings.display == "window" else "picture_height": v}))
	_offer_sizes()
	(%TextSize as SlideRow).setup(0.9, 1.4, 0.05, s.text_scale, percent)
	# The page itself grows with the text, so the size is taken when the pointer lets go.
	var bar := %TextSize.get_node(^"%Bar") as HSlider
	bar.drag_ended.connect(func(moved: bool) -> void: if moved: menus.save_settings({"text_scale": bar.value}))
	(%TextSize as SlideRow).changed.connect(func(v: float) -> void: if UiKit.by_keyboard: menus.save_settings({"text_scale": v}))
	for row: Array in [[%Motion, "Less motion", "No shaking, flashes or long flights", "reduced_motion"], [%Patterns, "Patterned highlights", "Shapes as well as colors around cards", "pattern_halos"],
		[%AutoPass, "Automatic pass", "Skips stops where you can do nothing", "auto_pass"], [%AutoTap, "Automatic payment", "Taps lands for you when the choice is safe", "auto_tap"],
		[%OrderGraveyard, "Choose graveyard order when several cards go there together", "Otherwise the engine picks an order", "order_graveyard"],
		[%StopOwnSpell, "Stop on my own spells", "Lets you answer your own spell or ability", "stop_own_spell"],
		[%StopEndStep, "Stop at end step", "A last chance to act in every turn", "stop_end_step"]]:
		(row[0] as ToggleRow).setup(row[1], row[2], s.get(row[3]), func(on: bool) -> void: menus.save_settings({row[3]: on}))
	(%Speed as SlideRow).setup(0.6, 1.6, 0.1, s.speed, func(v: float) -> String: return "%.1f×" % v).changed.connect(func(v: float) -> void: menus.save_settings({"speed": v}))
	(%Update as FileRow).picked.connect(menus.update_requested.emit)
	for f: FileRow in [%Database, %DeckList]: f.picked.connect(_ready_to_import.unbind(1))
	(%Import as UiButton).pressed.connect(func() -> void: menus.import_requested.emit((%Database as FileRow).path, (%DeckList as FileRow).path))
	(%Cancel as UiButton).pressed.connect(menus.import_cancelled.emit)
	(%Restore as UiButton).pressed.connect(menus.restore_requested.emit)
	_ready_to_import()
	sync()
	show_import()

## Of the window, or of the 3D picture on a full screen. The interface is always as sharp as the screen.
func _offer_sizes() -> void:
	var window := get_window()
	var windowed := state.settings.display == "window"
	var texts := ["Auto"]
	var values := [0]
	for h in Display.window_heights(window) if windowed else Display.picture_heights(window):
		texts.append("%d × %d" % [h * 16 / 9, h] if windowed else "%dp" % h)
		values.append(h)
	if not windowed:
		texts.append("Native")
		values.append(-1)
	var now := state.settings.window_height if windowed else state.settings.picture_height
	(%Resolution as Segments).wrap = true
	(%Resolution as Segments).setup("Resolution", texts, values, now if now in values else 0)

func _ready_to_import() -> void: (%Import as UiButton).disabled = (%Database as FileRow).path == "" or (%DeckList as FileRow).path == ""

## The import under way in place of the files, or how the last one ended.
func show_import() -> void:
	var now := menus.importing
	# The keyboard goes on with what takes the place of the control that had the focus.
	var moved := UiKit.by_keyboard and get_viewport().gui_get_focus_owner() in ([%Import, %Restore, %Update] if now else [%Cancel])
	for part: Control in [%Database, %DeckList, %Import]: part.visible = now == null
	(%Update as Control).visible = now == null and state.imported
	(%Progress as Control).visible = now != null
	(%Restore as UiButton).disabled = now != null
	if moved: (%Cancel if now else %Update if state.imported else %Database as Control).grab_focus()
	for pair: Array in [[%Problem, menus.import_problem], [%Kept, menus.import_note], [%News, menus.import_news]]:
		(pair[0] as Label).text = pair[1]
		(pair[0] as Control).visible = pair[1] != ""
	if now == null:
		_listed = ""
		return
	(%Counting as Control).visible = now.waiting == ""
	(%Count as Label).text = UiWords.import_count(now)
	UiKit.fill_bar(%ImportBar, now)
	var listed := str(now.steps, now.current, now.waiting)
	if listed == _listed: return
	_listed = listed
	# Read out loud, so it only changes with the step.
	(%Step as Label).text = UiWords.import_waits(now) if now.waiting else "Step %d of %d: %s" % [now.current + 1, now.steps.size(), now.steps[now.current]]
	UiKit.clear(%Steps)
	for i in now.steps.size():
		var row := HBoxContainer.new()
		var done := now.waiting != "" or i < now.current
		var at := i == now.current and not done
		row.add_child(UiIcon.new("check" if done else "right" if at else "clock", 14, UiKit.color(&"gold_hi" if at else &"dim")))
		var text := UiKit.label(now.steps[i], &"Strong" if at else &"Hint")
		text.accessibility_name = "%s: %s" % [now.steps[i], "done" if done else "now" if at else "to come"]
		row.add_child(text)
		%Steps.add_child(row)

func sync() -> void:
	(%InUse as Label).text = "In use: " + state.collection
	(%Aside as Label).text = UiWords.aside(state.aside)
	(%Aside as Control).visible = state.aside > 0
	(%Update as Control).visible = menus.importing == null and state.imported

func fit() -> void:
	super()
	(%Columns as AutoGrid).columns = 1 if size.x < 942 else 2
	for row: BoxContainer in [%QualityRow, %DisplayRow, %ResolutionRow]: row.vertical = size.x < 1010
