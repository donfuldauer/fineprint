# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardWall
extends ScrollContainer
## All results of a search as one long wall of cards. Only what is near the visible part exists.

signal chosen(id: String)
signal inspected(id: String)

const GAP := 12.0
## Seconds without scrolling before cards are painted.
const REST := 0.06

## func(tile: WallTile). Writes the name, the number and the marks.
var decorate: Callable
## func(at: Vector2, id: String) -> Variant. Data for a card that is dragged away.
var lift: Callable
## Wished width of a card. The columns share the rest of the room.
var card_width := 176.0: set = _set_width
var results: Array[DeckCatalog.Entry] = []

var _space := Control.new()
var _tiles: Dictionary[int, WallTile] = {}
var _spare: Array[WallTile] = []
var _columns := 1
var _cell := Vector2(176, 246)
var _rest := Timer.new()
## The one stop for Tab.
var _now := 0

func _init() -> void:
	horizontal_scroll_mode = SCROLL_MODE_DISABLED
	_space.size_flags_horizontal = SIZE_EXPAND_FILL
	_space.mouse_filter = MOUSE_FILTER_PASS
	add_child(_space)
	_rest.one_shot = true
	_rest.wait_time = REST
	add_child(_rest)
	_rest.timeout.connect(func() -> void: for i in _tiles: _tiles[i].wake())

func _ready() -> void:
	get_v_scroll_bar().value_changed.connect(_place.unbind(1))
	_space.resized.connect(_lay_out)
	resized.connect(_place)

func _set_width(v: float) -> void:
	card_width = v
	_lay_out()

## `stay` keeps the place, for results that only changed a little.
func show_results(found: Array[DeckCatalog.Entry], stay := false) -> void:
	results = found
	_now = clampi(_now, 0, maxi(0, found.size() - 1)) if stay else 0
	if not stay: scroll_vertical = 0
	_lay_out()
	refresh()

## Writes numbers and marks again.
func refresh() -> void: if decorate.is_valid(): for i in _tiles: decorate.call(_tiles[i])

func _lay_out() -> void:
	var room := _space.size.x - 6.0
	if room <= 0: return
	# The first card of the view stays there when the columns change.
	var first := floori(scroll_vertical / (_cell.y + GAP)) * _columns
	_columns = maxi(2, floori((room + GAP) / (card_width + GAP)))
	var width := floorf((room - GAP * (_columns - 1)) / _columns)
	var cell := Vector2(width, roundf(width * 1.4))
	var moved := cell != _cell
	_cell = cell
	var rows := ceili(results.size() / float(_columns))
	_space.custom_minimum_size.y = maxf(0.0, rows * (_cell.y + GAP) - GAP) + 14.0
	if moved and first > 0: set_deferred(&"scroll_vertical", floori(first / _columns) * (_cell.y + GAP))
	_place()

func _place() -> void:
	if size.y <= 0: return
	var pitch := _cell.y + GAP
	var from := maxi(0, floori(scroll_vertical / pitch) - 1) * _columns
	var to := mini(results.size(), (floori((scroll_vertical + size.y) / pitch) + 2) * _columns)
	for i: int in _tiles.keys():
		if (i >= from and i < to) or (i < results.size() and _tiles[i].has_focus()): continue
		var tile := _tiles[i]
		_tiles.erase(i)
		tile.hide()
		_spare.append(tile)
	var fresh := false
	for i in range(from, to):
		var tile: WallTile = _tiles.get(i)
		if tile == null:
			tile = _spare.pop_back() if _spare else _make()
			_tiles[i] = tile
			tile.show()
		if tile.entry != results[i] or tile.index != i:
			tile.show_entry(results[i], i)
			if decorate.is_valid(): decorate.call(tile)
			fresh = true
		tile.focus_mode = FOCUS_ALL if i == _now else FOCUS_CLICK
	for i in _tiles:
		_tiles[i].position = Vector2((i % _columns) * (_cell.x + GAP) + 3.0, floori(i / float(_columns)) * pitch + 8.0)
		_tiles[i].size = _cell
	if fresh and is_inside_tree(): _rest.start()

func _make() -> WallTile:
	var tile := WallTile.new()
	_space.add_child(tile)
	tile.pressed.connect(func() -> void: chosen.emit(tile.entry.id))
	tile.inspected.connect(func() -> void: inspected.emit(tile.entry.id))
	tile.gui_input.connect(func(event: InputEvent) -> void: _keys(event, tile))
	tile.focus_entered.connect(func() -> void: _mark(tile.index))
	tile.set_drag_forwarding(func(_at: Vector2) -> Variant: return lift.call(tile, tile.entry.id) if lift.is_valid() else null, Callable(), Callable())
	return tile

func _mark(i: int) -> void:
	if _now in _tiles: _tiles[_now].focus_mode = FOCUS_CLICK
	_now = i
	if i in _tiles: _tiles[i].focus_mode = FOCUS_ALL

func _keys(event: InputEvent, tile: WallTile) -> void:
	var step := 0
	if event.is_action_pressed(&"ui_right", true): step = 1
	elif event.is_action_pressed(&"ui_left", true): step = -1
	elif event.is_action_pressed(&"ui_down", true): step = _columns
	elif event.is_action_pressed(&"ui_up", true): step = -_columns
	elif event is InputEventKey and event.is_pressed() and (event as InputEventKey).keycode == KEY_V:
		tile.accept_event()
		return inspected.emit(tile.entry.id)
	var next := tile.index + step
	# Up and down leave the wall at its ends.
	if step == 0 or next < 0 or next >= results.size(): return
	tile.accept_event()
	focus_card(next)

func focus_card(i: int) -> void:
	if i < 0 or i >= results.size(): return
	var top := floori(i / float(_columns)) * (_cell.y + GAP)
	if top < scroll_vertical: scroll_vertical = roundi(top)
	elif top + _cell.y + 16.0 > scroll_vertical + size.y: scroll_vertical = ceili(top + _cell.y + 16.0 - size.y)
	_place()
	if i in _tiles: _tiles[i].grab_focus()

func first_tile() -> WallTile: return _tiles.get(_now)
