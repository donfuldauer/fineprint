# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage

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
	(%InUse as Label).text = "In use: " + state.collection
	for f: FileRow in [%Database, %DeckList]: f.picked.connect(_ready_to_import.unbind(1))
	(%Import as UiButton).pressed.connect(func() -> void:
		(%Import as UiButton).disabled = true
		(%Import as UiButton).text = "Reading"
		(%Problem as Label).text = ""
		menus.import_requested.emit((%Database as FileRow).path, (%DeckList as FileRow).path))
	(%Restore as UiButton).pressed.connect(menus.restore_requested.emit)
	_ready_to_import()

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

## "" when the import went well.
func import_finished(problem: String) -> void:
	(%Import as UiButton).text = "Import"
	(%Problem as Label).text = problem
	(%Problem as Control).visible = problem != ""
	_ready_to_import()

func sync() -> void: (%InUse as Label).text = "In use: " + state.collection

func fit() -> void:
	super()
	(%Columns as AutoGrid).columns = 1 if size.x < 942 else 2
	for row: BoxContainer in [%QualityRow, %DisplayRow, %ResolutionRow]: row.vertical = size.x < 1010
