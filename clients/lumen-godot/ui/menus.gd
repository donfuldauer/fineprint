# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Menus
extends Control
## Everything outside a match: home, play, gallery, atelier, settings and help. The table lives behind
## it and follows what is highlighted here.

signal start_requested(setup: UiTypes.MatchSetup)
signal resume_requested
signal loadout_changed(loadout: UiTypes.Loadout)
signal settings_changed(settings: UiTypes.Settings)
## { screen } and sometimes battlefield, companion ("" for none), sleeve or card (CardFace or null).
signal previewed(what: Dictionary)
## User-supplied unsigned database and deck list. Answer with `import_finished`.
signal import_requested(database: String, decks: String)
## A card update for the imported cards. The same answer.
signal update_requested(path: String)
signal import_cancelled
## The player left the deck builder, with or without saving.
signal builder_left
## Back to the showcase set, for the next start too.
signal restore_requested
signal exit_requested

const PAGES: Dictionary[String, PackedScene] = {"builder": preload("res://ui/menus/builder.tscn"), "decks": preload("res://ui/menus/decks.tscn"), "home": preload("res://ui/menus/home.tscn"), "play": preload("res://ui/menus/play.tscn"), "gallery": preload("res://ui/menus/gallery.tscn"),
	"cosmetics": preload("res://ui/menus/cosmetics.tscn"), "settings": preload("res://ui/menus/settings.tscn"), "help": preload("res://ui/menus/help.tscn")}

## Choices on the play screen survive a visit to another screen.
class Plan:
	var format := ""
	var seats: Array[UiTypes.SeatSetup] = []
	var seed := 0
	## The player typed the seed.
	var pinned := false
	var battlefield := "auto"

## What the deck builder starts with.
class Opening:
	var format := ""
	## Deck to change. A supplied one is copied. Null for a new deck.
	var listing: UiTypes.DeckListing
	## Goes on with this draft.
	var draft: UiTypes.DeckDraft
	## Starts with the window for a deck list.
	var importing := false
	func _init(format_: String, listing_: UiTypes.DeckListing = null, draft_: UiTypes.DeckDraft = null, importing_ := false) -> void:
		format = format_
		listing = listing_
		draft = draft_
		importing = importing_

class Filter:
	var colors: Array[String] = []
	var type := ""
	var rarity := ""
	var text := ""

@export var catalog: UiCatalog
var state: UiTypes.MenuState
var screen := "home"
var plan: Plan
## The page before the deck builder, which it goes back to.
var came_from := "decks"
## Format of the decks page, or "" for the one of the play page.
var shelf := ""
var opening: Opening
var saved_format := ""
var saved_index := -1
var filter := Filter.new()
## The import under way, or null.
var importing: UiTypes.ImportProgress
var import_problem := ""
var import_note := ""
## What the last card update did.
var import_news := ""

var _page: MenuPage
var _shape := ""
var _room := Vector3i.ZERO

func _ready() -> void:
	UiKit.follow(self)
	hide()
	(%Dismiss as UiButton).pressed.connect((%Error as Control).hide)
	# Not while the containers are being resized.
	resized.connect(_change_room, CONNECT_DEFERRED)

func _change_room() -> void: if visible and screen != "builder" and _page and _room != _kind_of_room(): render(screen)

func show_screen(next: String, new_state: UiTypes.MenuState) -> void:
	state = new_state
	UiKit.apply_settings(self, state.settings)
	show()
	render(next)

## Choices that belong to the cards before.
func forget_choices() -> void:
	plan = null
	saved_format = ""
	saved_index = -1
	shelf = ""
	opening = null

## Shows new state. The screen is only built again when its cards, decks or formats changed.
func update_state(new_state: UiTypes.MenuState) -> void:
	state = new_state
	UiKit.apply_settings(self, state.settings)
	if not visible: return
	if _outline() != _shape: render(screen)
	elif _page: _page.sync()

func hide_menus() -> void:
	hide()
	busy(false)
	(%Error as Control).hide()
	for c in get_children(): if c is UiSheet: (c as UiSheet).dismiss()
	if _page: _page.queue_free()
	_page = null

func error(message: String) -> void:
	(%Message as Label).text = message
	(%Error as Control).show()
	UiKit.enter(%Error, 0.0, Vector2(0, -14), 0.4)
	UiKit.sfx("ui.error")

## Says that the engine is still at work on a new match.
func busy(on: bool) -> void: (%Busy as Control).visible = on

## Only touches what shows it, so nothing is built again and the focus stays.
func show_import(progress: UiTypes.ImportProgress) -> void:
	importing = progress
	import_problem = ""
	import_note = ""
	import_news = ""
	_page_import()

## The import is over, or was cancelled. `problem` is why it failed, `note` what else the player should
## know, and `news` what it did.
func import_finished(problem := "", note := "", news := "") -> void:
	importing = null
	import_problem = problem
	import_note = note
	import_news = news
	_page_import()

func _page_import() -> void: if _page and _page.has_method(&"show_import"): _page.call(&"show_import")

## Opens a card in the gallery.
func open_card(id: String) -> void: if _page and _page.has_method(&"open"): _page.call(&"open", id)

func go(next: String) -> void:
	UiKit.sfx("ui.back" if next == "home" else "ui.open")
	render(next)

## Opens the deck builder. Unsaved work in it comes first.
func edit(next: Opening) -> void:
	var left: UiTypes.DeckDraft = state.draft.call() if state.draft.is_valid() else null
	if left and next.draft == null:
		if next.listing and next.listing.local and left.format == next.format and left.key == next.listing.key: next.draft = left
		elif state.formats.any(func(f: UiTypes.FormatInfo) -> bool: return f.id == left.format):
			var sheet := PopupSheet.show_popup(self, "You have an unsaved deck")
			sheet.body.add_child(UiKit.label("“%s” is not saved yet. Go on with it, or discard it and open the other deck?" % (left.name if left.name else "New deck"), &"Prose", true))
			sheet.offer("Discard it", func() -> void:
				state.keep_draft.call(null)
				edit(next))
			sheet.offer("Continue unsaved deck", func() -> void: edit(Opening.new(left.format, null, left)))
			return
	opening = next
	go("builder")

## For the deck builder. Without anything chosen it goes on with the draft, or takes the deck of the player.
func take_opening() -> Opening:
	var out := opening
	opening = null
	if out: return out
	var left: UiTypes.DeckDraft = state.draft.call() if state.draft.is_valid() else null
	if left and state.formats.any(func(f: UiTypes.FormatInfo) -> bool: return f.id == left.format): return Opening.new(left.format, null, left)
	var format := plan.format if plan else state.formats[0].id
	var decks: Array = state.decks_for.call(format).decks
	var at := plan.seats[0].deck if plan else state.loadout.deck
	return Opening.new(format, decks[at if at >= 0 and at < decks.size() else 0] if decks else null)

func render(next: String) -> void:
	if _page:
		remove_child(_page)
		_page.queue_free()
	var left := screen == "builder" and next != "builder"
	if next == "builder" and screen != "builder": came_from = screen if screen in ["play", "decks"] else "decks"
	screen = next
	_shape = _outline()
	_room = _kind_of_room()
	_page = PAGES[next].instantiate() as MenuPage
	_page.menus = self
	_page.set_anchors_preset(PRESET_FULL_RECT)
	add_child(_page)
	move_child(_page, 0)
	preview({})
	var target := _page.first_focus()
	if target and (UiKit.by_keyboard or next == "home"): target.grab_focus()
	if left: builder_left.emit()

## Whether another collection would throw away what the player is doing.
func unsaved() -> bool: return visible and _page != null and _page.unsaved()

func preview(what: Dictionary) -> void: previewed.emit(what.merged({"screen": screen}))

func save_loadout(change: Dictionary) -> void:
	state.loadout = state.loadout.duplicate()
	for key: String in change: state.loadout.set(key, change[key])
	loadout_changed.emit(state.loadout)

func save_settings(change: Dictionary) -> void:
	state.settings = state.settings.duplicate()
	for key: String in change: state.settings.set(key, change[key])
	UiKit.apply_settings(self, state.settings)
	settings_changed.emit(state.settings)

func _outline() -> String:
	return str([state.collection, state.resumable, state.cards.map(func(c: CardFace) -> String: return c.id), state.decks.map(func(d: UiTypes.DeckListing) -> String: return d.name), state.formats.map(func(f: UiTypes.FormatInfo) -> String: return f.id)])

func _kind_of_room() -> Vector3i: return Vector3i(int(UiKit.narrow(self)), int(UiKit.low(self)), int(UiKit.touch))

## Short enough to read out loud, wide enough never to repeat by accident.
static func roll() -> int:
	var bytes := Crypto.new().generate_random_bytes(8)
	return absi(bytes.decode_s64(0) % 1_000_000_000_000)

func _input(event: InputEvent) -> void:
	UiKit.note_input(event)
	if event is InputEventScreenTouch and not event.is_pressed(): _change_room.call_deferred()

func _unhandled_input(event: InputEvent) -> void:
	if not visible or _page == null: return
	if event.is_action_pressed(&"ui_cancel"):
		if (%Error as Control).visible: (%Error as Control).hide()
		elif screen == "builder": _page.call("cancel")
		elif screen != "home": go("home")
		else: return
		return accept_event()
	if get_viewport().gui_get_focus_owner() == null:
		for action: StringName in [&"ui_focus_next", &"ui_down", &"ui_up", &"ui_left", &"ui_right", &"ui_accept"]:
			if not event.is_action_pressed(action): continue
			var target := _page.first_focus()
			if target: target.grab_focus()
			else: UiKit.focus_first(_page)
			return accept_event()
