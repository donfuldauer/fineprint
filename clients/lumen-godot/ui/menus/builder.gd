# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage
## Editing happens on a copy. Neither setup nor a saved deck changes until save.

const PAGE := 12
const ROWS := 40
const ZONES := ["main", "sideboard", "commandZone"]
const COLORS := ["", "W", "U", "B", "R", "G", "C"]
const LIMIT := 2 * 1024 * 1024

var _format := 0
var _sources: Array[UiTypes.DeckListing] = []
var _source := 0
var _deck := {}
var _zone := 0
var _row_start := 0
var _edited := false
var _revision := 0
var _valid := false
var _report := ""
## Card id to "error" or "warning", for cards with a finding.
var _flags := {}
## The usual types, then whatever else this collection holds. "" is all of them.
var _types: Array[String] = ["", "CREATURE", "INSTANT", "SORCERY", "ARTIFACT", "ENCHANTMENT", "LUMINARY", "PLANESWALKER", "BATTLE", "LAND"]
var _show_draft := false
var _action: Callable
var _parsed := {}
var _faces: Dictionary[String, CardFace] = {}
var _matches: Array[CardFace] = []
var _adds: Dictionary[String, UiButton] = {}
var _page := 0

func build() -> void:
	for face in state.cards: _faces[face.id] = face
	for f in state.formats:
		if menus.plan and menus.plan.format == f.id: _format = %Formats.item_count
		%Formats.add_item(f.name)
	%Formats.item_selected.connect(func(index: int) -> void:
		%Formats.select(_format)
		_guard(_choose.bind(index, 0)))
	%Starting.item_selected.connect(func(index: int) -> void:
		%Starting.select(_source)
		_guard(_load_deck.bind(index)))
	%Confirm.confirmed.connect(func() -> void: _action.call())
	%Cancel.pressed.connect(cancel)
	%Stop.pressed.connect(menus.import_cancelled.emit)
	show_import()
	%New.pressed.connect(func() -> void: _guard(_load_deck.bind(_sources.size())))
	%Delete.pressed.connect(func() -> void: _confirm("Delete this saved deck and discard its draft?", "Delete", _delete))
	%Save.pressed.connect(_save)
	%Import.pressed.connect(_import)
	%Importer.confirmed.connect(_preview)
	%Paste.text_changed.connect(_reset_preview)
	%Choose.pressed.connect(func() -> void: %Picker.popup_centered_clamped(Vector2i(700, 540)))
	%Picker.filters = PackedStringArray(["*.txt,*.csv,*.tsv,*.dek,*.xml,*.cod,*.json,*.dec,*.mwDeck,*.dck,*.xmage,*.deck,*.mtga,*.o8d,*.octgn ; Deck lists", "* ; All files"])
	%Picker.file_selected.connect(_read)
	%Browse.pressed.connect(_switch.bind(false))
	%Draft.pressed.connect(_switch.bind(true))
	%NameEdit.text_changed.connect(func(_text: String) -> void:
		_edited = true
		_save_state())
	%Debounce.timeout.connect(_validate)
	for i in ZONES.size():
		var button := %Zones.get_child(i) as Button
		button.pressed.connect(_select_zone.bind(i))
	for color: String in ["Any color", "White", "Blue", "Black", "Red", "Green", "Colorless"]: %Color.add_item(color)
	var more := {}
	for face in state.cards: for type in face.types: if type not in _types and type != "TOKEN": more[type] = true
	var own := more.keys()
	own.sort()
	_types.append_array(own)
	for type: String in _types: %Type.add_item(type.capitalize() if type else "All types")
	%Search.text_changed.connect(_filter.unbind(1))
	%Type.item_selected.connect(_filter.unbind(1))
	%Color.item_selected.connect(_filter.unbind(1))
	%Reset.pressed.connect(func() -> void:
		%Search.clear()
		%Type.select(0)
		%Color.select(0)
		_filter())
	%Prev.pressed.connect(_catalog.bind(-1))
	%Next.pressed.connect(_catalog.bind(1))
	_choose(_format, menus.plan.seats[0].deck if menus.plan else state.loadout.deck)
	_filter()

func first_focus() -> Control: return %Search

func unsaved() -> bool: return _edited or %Importer.visible

## New cards wait until the draft is done.
func show_import() -> void:
	var now := menus.importing
	var focused: bool = UiKit.by_keyboard and %Stop.has_focus()
	%Incoming.visible = now != null and now.waiting != ""
	if %Incoming.visible: %Waits.text = UiWords.import_waits(now)
	elif focused: %Search.grab_focus()

func fit() -> void:
	var small := size.x < 820
	%Pages.visible = small
	%Catalog.visible = not small or not _show_draft
	%Panel.visible = not small or _show_draft
	%Browse.modulate.a = 0.7 if _show_draft else 1.0
	%Draft.modulate.a = 1.0 if _show_draft else 0.7
	%Title.visible = size.x >= 560
	%Import.text = "Import" if size.x < 440 else "Import list"
	%Save.text = "Save" if size.x < 440 else "Save deck"
	%New.text = "New" if size.x < 520 else "New deck"
	%Prev.text = "Prev" if size.x < 520 else "Previous"
	%Cards.columns = 4 if size.x >= 1100 else 3 if size.x >= 560 else 2
	%Frame.add_theme_constant_override("separation", 5 if size.y < 500 else 12)

func _switch(draft: bool) -> void:
	_show_draft = draft
	fit()
	if UiKit.by_keyboard:
		if draft: %NameEdit.grab_focus()
		else: %Search.grab_focus()

func _confirm(message: String, accept: String, action: Callable) -> void:
	_action = action
	%Confirm.dialog_text = message
	%Confirm.ok_button_text = accept
	%Confirm.popup_centered_clamped(Vector2i(360, 150))

func _guard(action: Callable) -> void:
	if _edited: _confirm("Discard unsaved deck changes?", "Discard", action)
	else: action.call()

func cancel() -> void: _guard(menus.go.bind(menus.previous))

func _id() -> String: return state.formats[_format].id

func _choose(format: int, index: int) -> void:
	_format = format
	%Formats.select(format)
	_sources.assign(state.decks_for.call(_id()).decks)
	%Starting.clear()
	for d in _sources: %Starting.add_item(("Saved · " if d.local else "Copy · ") + d.name)
	%Starting.add_item("New deck")
	# The host plays without an outside ban list, so nothing checks one.
	%Preset.text = "Rules preset: %s · Ban list: not checked" % state.formats[_format].name
	_load_deck(index if index >= 0 and index < _sources.size() else 0)

func _load_deck(index: int) -> void:
	var item := _sources[index] if index < _sources.size() else null
	_begin(index, item.deck if item else {}, item.name if item and item.local else "Copy of " + item.name if item else "New deck", false)

func _begin(index: int, deck: Dictionary, title: String, edited: bool) -> void:
	_source = index
	%Starting.select(index)
	%Delete.visible = index < _sources.size() and _sources[index].local
	%NameEdit.text = title.left(80)
	_edited = edited
	_deck = {"main": [], "sideboard": [], "commandZone": deck.get("commandZone", []).duplicate()}
	for zone: String in ["main", "sideboard"]:
		var counts := {}
		for row: Dictionary in deck.get(zone, []):
			counts[row.cardDefId] = counts.get(row.cardDefId, 0) + int(row.count)
		for id: String in counts:
			_deck[zone].append({"cardDefId": id, "count": counts[id]})
	_select_zone(0)
	_check()

func _delete() -> void:
	var problem: String = state.store_deck.call(_id(), _sources[_source], null)
	if problem: return menus.error(problem)
	if menus.plan and menus.plan.format == _id():
		for seat in menus.plan.seats:
			if seat.deck == _source: seat.deck = 0
			elif seat.deck > _source: seat.deck -= 1
	_choose(_format, 0)

func _save() -> void:
	if %Save.disabled: return
	var item := UiTypes.DeckListing.new()
	item.name = %NameEdit.text.strip_edges()
	item.description = "%d main · %d sideboard" % [_total(_deck.main), _total(_deck.sideboard)]
	item.deck = _deck.duplicate(true)
	for row: Dictionary in _deck.main:
		if row.cardDefId in _faces:
			for color in _faces[row.cardDefId].colors:
				if color not in item.colors: item.colors.append(color)
	var old := _sources[_source] if _source < _sources.size() and _sources[_source].local else null
	var problem: String = state.store_deck.call(_id(), old, item)
	if problem: return menus.error(problem)
	menus.saved_format = _id()
	menus.saved_index = state.decks_for.call(_id()).decks.find(item)
	menus.go("play")

func _save_state() -> void:
	var blank: bool = %NameEdit.text.strip_edges().is_empty()
	%Save.disabled = not _valid or blank
	%Save.tooltip_text = "Enter a deck name." if blank else "Check the draft for issues." if not _valid else "Save and select in Play"
	%Report.text = "Enter a deck name to save." if blank and _valid else _report
	%Report.theme_type_variation = &"Warn" if %Save.disabled else &"Hint"

func _check() -> void:
	_revision += 1
	_valid = false
	_report = "Checking deck…"
	%Findings.hide()
	_save_state()
	%Debounce.start()

func _validate() -> void:
	if not state.inspect_deck.is_valid(): return
	var version := _revision
	var report: Dictionary = await state.inspect_deck.call(_id(), _deck)
	if not is_inside_tree() or version != _revision: return
	_valid = report.get("valid", false)
	var lines := PackedStringArray()
	if report.has("error"): lines.append("Cannot validate deck. " + str(report.error).left(300))
	elif _valid: lines.append("Ready to play · " + state.formats[_format].name)
	else: lines.append(UiKit.plural(report.get("errors", []).size(), "error"))
	_report = "\n".join(lines)
	%Validation.scroll_vertical = 0
	_explain(report)
	_save_state()

## Every finding, on its card and with the rule behind it, and what the engine cannot do yet for a card.
func _explain(report: Dictionary) -> void:
	UiKit.clear(%Findings)
	var groups := {}
	var flags := {}
	for key: String in ["warnings", "errors"]:
		for issue: Dictionary in report.get(key, []):
			if issue.get("cardDefId"): flags[issue.cardDefId] = key.trim_suffix("s")
	for key: String in ["errors", "warnings"]:
		for issue: Dictionary in report.get(key, []):
			var id: String = issue.cardDefId if issue.get("cardDefId") is String else ""
			groups.get_or_add(id, []).append(("Warning · " if key == "warnings" else "") + "%s: %s" % [UiWords.issue_rule(str(issue.get("code"))), _plain(str(issue.get("message", "")).left(400), id)])
	var gaps: Dictionary = report.get("gaps", {})
	for id: String in gaps: groups.get_or_add(id, []).append_array(UiWords.gap_lines(gaps[id]))
	for id: String in groups:
		if id: %Findings.add_child(_title_of(id))
		for line: String in groups[id]:
			var text := UiKit.label(line.left(600), &"Hint", true)
			%Findings.add_child(text)
	%Findings.visible = not groups.is_empty()
	%Validation.custom_minimum_size.y = clampf(size.y * 0.2, 58.0, 190.0) if groups else 58.0
	if flags == _flags: return
	_flags = flags
	_refresh()

## The name of the card with a finding. It opens the card.
func _title_of(id: String) -> UiButton:
	var face := _faces.get(id) as CardFace
	var out := UiButton.new().named("Read " + _name_of(id))
	out.text = _name_of(id)
	out.clip_text = true
	out.alignment = HORIZONTAL_ALIGNMENT_LEFT
	out.disabled = face == null
	if face: out.pressed.connect(_inspect.bind(face))
	return out

func _name_of(id: String) -> String: return _faces[id].name if id in _faces else id.left(80)
func _plain(message: String, id: String) -> String: return message.replace(id, _name_of(id)) if id else message

func _filter() -> void:
	_matches.clear()
	var query: String = %Search.text.strip_edges()
	var color: String = COLORS[%Color.selected]
	var type: String = _types[%Type.selected]
	for f in state.cards:
		if f.token or "TOKEN" in f.types or f.type_line.begins_with("Token ") or (type and type not in f.types): continue
		if color and color not in f.shown_colors(): continue
		if query and not (f.name.containsn(query) or f.type_line.containsn(query) or f.text.containsn(query)): continue
		_matches.append(f)
	_page = 0
	_catalog(0)

func _catalog(step: int) -> void:
	_page += step
	_adds.clear()
	UiKit.clear(%Cards)
	%Wall.scroll_vertical = 0
	var start := _page * PAGE
	var end := mini(start + PAGE, _matches.size())
	%Prev.disabled = start == 0
	%Next.disabled = end == _matches.size()
	%Matches.text = "%d–%d of %d" % [start + 1, end, _matches.size()] if end else "No matches"
	for i in range(start, end):
		var face := _matches[i]
		var box := VBoxContainer.new()
		box.size_flags_horizontal = SIZE_EXPAND_FILL
		%Cards.add_child(box)
		var cell := WallCell.new().fill(face)
		box.add_child(cell)
		cell.pressed.connect(_inspect.bind(face))
		cell.wake()
		var add := UiButton.new()
		_adds[face.id] = add
		add.clip_text = true
		add.pressed.connect(_add.bind(face.id))
		box.add_child(add)
	_add_labels()

func _add_labels() -> void:
	var counts := {}
	for entry: Variant in _deck[ZONES[_zone]]:
		if _zone == 2: counts[entry] = counts.get(entry, 0) + 1
		else: counts[entry.cardDefId] = entry.count
	var section: String = ["main", "sideboard", "command zone"][_zone]
	for id in _adds:
		var count: int = counts.get(id, 0)
		_adds[id].text = "+ " + section.capitalize() + (" · %d" % count if count else "")
		_adds[id].named("Add %s to %s (%d)" % [_faces[id].name, section, count], true)

func _inspect(face: CardFace) -> void: DetailSheet.show_card(menus, face)

# Schemes, planes and carnival cards form separate decks. Only commanders
# also belong to main. Fine Print decides whether a choice is legal.
func _separate() -> bool: return _id() in ["raid-boss", "world-tour", "carnival"]

func _add(id: String) -> void:
	var list: Array = _deck[ZONES[_zone]]
	if _zone == 2:
		if list.size() >= UiTypes.MOST_ENTRIES: return menus.error("Remove a commander before adding another.")
		if _separate():
			list.append(id)
			return _changed()
		if id in list: return menus.error("Already in the command zone.")
		if not _deck.main.any(func(e: Dictionary) -> bool: return e.cardDefId == id):
			if _deck.main.size() >= UiTypes.MOST_ENTRIES: return menus.error("Make space in the main deck first.")
			_deck.main.append({"cardDefId": id, "count": 1})
	else:
		for i in list.size():
			if list[i].cardDefId == id: return _adjust(i, 1)
	if list.size() >= UiTypes.MOST_ENTRIES: return menus.error("Remove an entry before adding another.")
	list.append(id if _zone == 2 else {"cardDefId": id, "count": 1})
	_changed()

func _adjust(index: int, delta: int) -> void:
	var list: Array = _deck[ZONES[_zone]]
	if _zone == 2 or list[index].count + delta <= 0:
		if _zone == 0 and not _separate(): _deck.commandZone.erase(list[index].cardDefId)
		list.remove_at(index)
	else: list[index].count += delta
	_changed()

func _changed() -> void:
	_edited = true
	_refresh()
	_check()

func _select_zone(index: int) -> void:
	_zone = index
	_row_start = 0
	%List.scroll_vertical = 0
	_refresh()

func _total(entries: Array) -> int:
	var total := 0
	for entry: Dictionary in entries: total += int(entry.count)
	return total

func _refresh() -> void:
	_add_labels()
	%Main.text = "Main %d" % _total(_deck.main)
	%Sideboard.text = "Side %d" % _total(_deck.sideboard)
	%Command.text = "Cmd %d" % _deck.commandZone.size()
	%Draft.text = "Draft · " + %Zones.get_child(_zone).text
	for i in ZONES.size():
		var button := %Zones.get_child(i) as Button
		button.theme_type_variation = &"PrimaryButton" if i == _zone and size.x >= 480 else &"Button"
		button.modulate.a = 1.0 if i == _zone else 0.75
		button.tooltip_text = ["Main deck", "Sideboard", "Command zone"][i]
	var kinds := [0, 0, 0]
	for entry: Dictionary in _deck.main:
		var types: PackedStringArray = _faces[entry.cardDefId].types if entry.cardDefId in _faces else PackedStringArray()
		kinds[0 if "LAND" in types else 1 if "CREATURE" in types else 2] += int(entry.count)
	%Makeup.text = "%d Land · %d Creature · %d Other" % kinds
	var focus := get_viewport().gui_get_focus_owner()
	var resume := focus != null and %Rows.is_ancestor_of(focus)
	var row_index := focus.get_parent().get_index() if resume else 0
	var action_index := focus.get_index() if resume else 0
	UiKit.clear(%Rows)
	var list: Array = _deck[ZONES[_zone]]
	if _row_start >= list.size(): _row_start = maxi(_row_start - ROWS, 0)
	if list.is_empty():
		var hint := Label.new()
		hint.text = "Use + in Collection to add cards here."
		hint.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
		hint.theme_type_variation = &"Hint"
		%Rows.add_child(hint)
	if _row_start: _more("Previous entries", -ROWS)
	for i in range(_row_start, mini(_row_start + ROWS, list.size())):
		var row := HBoxContainer.new()
		%Rows.add_child(row)
		var id: String = list[i] if _zone == 2 else list[i].cardDefId
		var face := _faces.get(id) as CardFace
		var title := face.name if face else id.left(80)
		if _zone == 0 and _id().ends_with("leader"): row.add_child(_crown(id, title))
		var inspect := UiButton.new().named("Inspect " + title, true)
		inspect.text = title
		inspect.clip_text = true
		if id in _flags:
			inspect.symbol = "warning"
			inspect.tooltip_text = "Has an error" if _flags[id] == "error" else "Has a warning"
			inspect.modulate = Color("#ffb3a1") if _flags[id] == "error" else Color("#ffe0a8")
		inspect.disabled = not face
		inspect.alignment = HORIZONTAL_ALIGNMENT_LEFT
		inspect.size_flags_horizontal = SIZE_EXPAND_FILL
		inspect.pressed.connect(_inspect.bind(face))
		row.add_child(inspect)
		var less := UiButton.new().named("Remove " + title, true)
		less.text = "−"
		less.pressed.connect(_adjust.bind(i, -1))
		row.add_child(less)
		if _zone == 2: continue
		var count := Label.new()
		count.text = str(list[i].count)
		count.theme_type_variation = &"Gold"
		row.add_child(count)
		var more := UiButton.new().named("Increase " + title, true)
		more.text = "+"
		more.pressed.connect(_adjust.bind(i, 1))
		row.add_child(more)
	if _row_start + ROWS < list.size(): _more("More entries", ROWS)
	if resume and UiKit.by_keyboard:
		var row := %Rows.get_child(mini(row_index, %Rows.get_child_count() - 1))
		if row.get_child_count() > action_index: row.get_child(action_index).grab_focus()
		else: %Zones.get_child(_zone).grab_focus()

## Puts a card of the main deck in the command zone as well, or takes it out.
func _crown(id: String, title: String) -> UiButton:
	var out := UiButton.new().named("Command zone · " + title, true)
	out.symbol = "command"
	out.modulate.a = 1.0 if id in _deck.commandZone else 0.45
	out.pressed.connect(func() -> void:
		if id in _deck.commandZone: _deck.commandZone.erase(id)
		else: _deck.commandZone.append(id)
		_changed())
	return out

func _more(title: String, step: int) -> void:
	var button := UiButton.new().named(title)
	button.text = title
	button.pressed.connect(func() -> void:
		_row_start += step
		%List.scroll_vertical = 0
		_refresh())
	%Rows.add_child(button)

# Plain text controls only. Parsed names, warnings and card metadata are untrusted.
func _import() -> void:
	%Paste.clear()
	_reset_preview()
	%Importer.popup_centered_clamped(Vector2i(620, 550))
	%Paste.grab_focus()

func _reset_preview() -> void:
	_parsed = {}
	%Importer.ok_button_text = "Preview"
	%Summary.text = "Paste text or choose a local deck file (up to 2 MiB). Include Sideboard and Commander headings for separate zones. Preview before replacing the draft."

func _read(path: String) -> void:
	%Paste.clear()
	_reset_preview()
	var file := FileAccess.open(path, FileAccess.READ)
	if not file or file.get_length() > LIMIT:
		%Summary.text = "Choose a readable file up to 2 MiB."
		return
	var data := file.get_buffer(LIMIT)
	var text := ""
	var bom := data.decode_u16(0) if data.size() >= 2 else 0
	if bom == 0xfffe or bom == 0xfeff:
		data = data.slice(2)
		if bom == 0xfffe: data.bswap16()
		text = data.get_string_from_utf16()
		if text.to_utf16_buffer() != data: text = ""
	else:
		if data.slice(0, 3) == PackedByteArray([239, 187, 191]): data = data.slice(3)
		text = data.get_string_from_utf8()
		if text.to_utf8_buffer() != data: text = ""
	if text.is_empty():
		%Summary.text = "Choose a non-empty UTF-8 or UTF-16 deck file."
		return
	%Paste.text = text
	_preview()

func _preview() -> void:
	if _parsed.has("deck"):
		%Importer.hide()
		_begin(_sources.size(), _parsed.deck, _parsed.name if _parsed.name else "Imported deck", true)
		_switch(true)
		return
	if %Paste.text.to_utf8_buffer().size() > LIMIT:
		%Summary.text = "Shorten the list to 2 MiB or less."
		return
	_parsed = state.import_list.call(%Paste.text)
	if _parsed.has("error"):
		%Summary.text = _parsed.error.left(2000)
		return
	var deck: Dictionary = _parsed.deck
	var lines := PackedStringArray(["%d main · %d sideboard · %d command" % [_total(deck.main), _total(deck.sideboard), deck.commandZone.size()]])
	for warning: String in _parsed.warnings: lines.append("Warning · " + warning.left(300))
	for zone: String in ZONES:
		if deck[zone].size() > UiTypes.MOST_ENTRIES:
			%Summary.text = "Limit each section to %d entries." % UiTypes.MOST_ENTRIES
			_parsed = {}
			return
		if not deck[zone]: continue
		lines.append(zone.capitalize())
		for entry: Variant in deck[zone]:
			var id: String = entry if entry is String else entry.cardDefId
			var count: int = 1 if entry is String else entry.count
			lines.append("%d × %s" % [count, _faces[id].name if id in _faces else id.left(80)])
	%Summary.text = "\n".join(lines)
	%Result.scroll_vertical = 0
	%Importer.ok_button_text = "Replace draft" if _edited else "Use deck list"
