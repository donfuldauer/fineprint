# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Main
extends Node
## The game: opens the cards, shows the menus, and starts and ends matches. What happens during a
## match is in MatchFlow, what lies on the table in Table.

const MATCH: PackedScene = preload("res://game/match/match.tscn")
const LOADING: PackedScene = preload("res://game/loading/loading.tscn")
const SEATS: MatchSeats = preload("res://game/match/seats.tres")
## Seconds that the remembered cards may take before the player can start without them.
const PATIENCE := 3.0
## Seconds that the mixer may take to let go of the sounds when the program closes. A device that stopped
## working never does.
const FADING := 2.0
const NOT_KEPT := "These cards are in use, but this device could not keep them. Import them again next time."
const NOT_OPENED := "Your imported cards could not be opened. Import the files again in Settings."
const STILL_KEPT := "Your imported cards could not be opened this time. They are still on this device, and the next start tries again."
const NOT_FORGOTTEN := "The imported cards could not be deleted from this device and may open again next time."
## What the player does before new cards come into use.
const LEAVE_MATCH := "leave the match"
const LEAVE_BUILDER := "leave the deck builder"

## Everything has loaded and the menu or the first match is open.
signal started

@export var table_view: CameraView
@export var menu_view: CameraView
@export_group("Parts")
@export var stage: Stage
@export var world: World
@export var vfx: Vfx
@export var exhibit: Exhibit
@export var input: TableInput
@export var hud: Hud
@export var menus: Menus
@export var loading: LoadingScreen
@export var backstage: Backstage

var options := LaunchOptions.read()
var save := SaveFile.restore()
var collection: Collection
## The running match, or null.
var match_flow: MatchFlow

var _showcase: Collection
## The collection that is being opened, or that is ready and waits in `_held`.
var _opening: Collection
var _held: Collection
## Screen whose preview the scene shows.
var _screen := ""
## Counts starts, so that a slow one notices that it is out of date.
var _starts := 0
## A match is on its way to the table.
var _dealing := false
## Over the game while a place gets ready for its first match.
var _cover: LoadingScreen
var _quitting := false
## Until the menu or a watched match is there.
var _booting := true

func _enter_tree() -> void:
	# Before the stage gets ready.
	stage.start_quality = options.text("quality", save.settings.quality)
	stage.max_pixel_ratio = options.number("ratio", 8.0)

func _ready() -> void:
	get_tree().auto_accept_quit = false
	if options.has("warm"): WarmUp.always = true
	backstage.stage = stage
	backstage.world = world
	backstage.vfx = vfx
	if options.number("quit", -1.0) >= 0.0: get_tree().create_timer(options.number("quit"), true, false, true).timeout.connect(quit)
	Engine.time_scale = clampf(options.number("steps", 1.0), 1.0, 20.0)
	# The clock only runs as fast as physics can follow, and Godot allows it a few steps a picture.
	Engine.physics_ticks_per_second = roundi(60.0 / Engine.time_scale)
	UiKit.portrait = Cards.portrait
	UiKit.glyph = CardFactory.glyph
	input.world = world
	input.hud = hud
	hud.close_hud()
	menus.start_requested.connect(_on_start_requested)
	menus.resume_requested.connect(resume)
	menus.exit_requested.connect(_ask_to_quit.bind(menus))
	menus.loadout_changed.connect(_change_loadout)
	menus.settings_changed.connect(_change_settings)
	menus.previewed.connect(_preview)
	menus.import_requested.connect(import)
	menus.update_requested.connect(update_cards)
	menus.import_cancelled.connect(cancel_import)
	menus.builder_left.connect(func() -> void: if _held != null and menus.importing.waiting == LEAVE_BUILDER: _adopt(_held))
	menus.restore_requested.connect(restore)
	hud.menu_requested.connect(pause_to_menu)
	hud.exit_requested.connect(_ask_to_quit.bind(hud))
	hud.auto_pass_requested.connect(_set_auto_pass)
	hud.emote_requested.connect(_emote)
	hud.rematch_requested.connect(rematch)
	hud.leave_requested.connect(leave)
	hud.replay_requested.connect(_save_replay)
	stage.quality_changed.connect(_follow_quality)
	get_viewport().size_changed.connect(_fit)
	_follow_quality()
	_apply_settings()
	_boot()

func _notification(what: int) -> void: if what == NOTIFICATION_WM_CLOSE_REQUEST: quit()

## Closes the program. First everything stops that others still use: the match, and the sounds,
## which the mixer lets go of on its own thread, a moment later or, on a busy computer, many moments.
func quit() -> void:
	if _quitting: return
	_quitting = true
	_starts += 1
	# Otherwise the next start would bring back the cards before these.
	if _held != null and not CardStore.keep(_held): CardStore.forget()
	if _opening != null: _opening.cancelled = true
	_end_match()
	Sound.close()
	_quit_in_silence()

func _quit_in_silence() -> void:
	var tree := get_tree()
	await tree.create_timer(0.1, true, false, true).timeout
	var latest := Time.get_ticks_msec() + roundi(FADING * 1000.0)
	while not Sound.is_silent() and Time.get_ticks_msec() < latest: await tree.process_frame
	tree.quit()

## Only a match in progress would be lost.
func _ask_to_quit(host: Control) -> void:
	if match_flow == null or (match_flow.state.over and not match_flow.state.series.goes_on()): return quit()
	AskSheet.ask(host, "Exit the game?", "The match in progress ends and is not saved.", "Exit", quit, true)

func _exit_tree() -> void:
	if _opening != null: _opening.cancelled = true
	UiKit.portrait = Callable()
	UiKit.glyph = Callable()

func _boot() -> void:
	Sound.scene("menu")
	loading.tell("Shuffling the showcase decks")
	# A picture first, because the next step takes a moment. The splash window of the system covers this one
	# until the loading screen has really been drawn.
	for i in 2: await PrintedTexture.drawn()
	LumenHost.hide_splash()
	loading.tell("Waking the rules engine")
	_showcase = Collection.new()
	await _showcase.open_showcase(self)
	if _showcase.problem: return loading.fail("Lumen could not start", _showcase.problem)
	collection = _showcase
	var note := ""
	if CardStore.exists() and not options.has("watch"): note = await _reopen()
	loading.tell("Raising the battlefield")
	_fly(menu_view.menu(_aspect()))
	var place := MenuWriter.home(collection, save)
	var first := WarmUp.is_first()
	# The first start with a graphics card takes longer. The menu needs little, and the rest gets ready
	# behind it.
	var unveil := _new_unveil(loading, "Raising the battlefield for the first time") if first else null
	await world.enter(place)
	if first: await world.invite("mine", save.loadout.companion)
	else: world.invite("mine", save.loadout.companion)
	if first:
		await unveil.reveal()
		_drop_unveil(unveil)
	loading.tell("Lighting the candles")
	await WarmUp.interface(loading, first)
	backstage.pack = collection.pack
	if not WarmUp.is_new(Backstage.CARDS):
		# From both places of the camera, because only what is in the picture gets ready.
		_fly(table_view.table(_aspect(), true))
		var warm_up := WarmUp.new()
		add_child(warm_up)
		await warm_up.run(vfx, collection.pack, world.catalog.sleeves, table_view.target)
		backstage.skip(Backstage.CARDS)
		_fly(menu_view.menu(_aspect()))
	if first: WarmUp.remember("menu")
	if options.has("watch"): await start(_watched())
	else:
		menus.show_screen("home", _menu_state())
		menus.import_note = note
		if note: menus.error(note)
	loading.leave()
	_booting = false
	backstage.view = table_view.table(_aspect(), true)
	backstage.begin([place])
	started.emit()

func _new_unveil(screen: LoadingScreen, step: String) -> Unveil:
	var out := Unveil.new()
	add_child(out)
	world.unveil = out
	if screen != null:
		screen.tell(step)
		out.advanced.connect(screen.tell_part.bind(step))
	return out

func _drop_unveil(unveil: Unveil) -> void:
	if world.unveil == unveil: world.unveil = null
	unveil.queue_free()

## await. Hides the game while a place gets ready for its first match.
func _cover_up() -> void:
	if _cover == null:
		_cover = LOADING.instantiate()
		hud.get_parent().add_child(_cover)
		_cover.tell("Raising the battlefield")
		_cover.arrive()
	await get_tree().create_timer(LoadingScreen.ARRIVAL, true, false, true).timeout

func _uncover() -> void:
	if _cover != null: _cover.leave()
	_cover = null

## A match between computer players from the command line.
func _watched() -> UiTypes.MatchSetup:
	var setup := UiTypes.MatchSetup.new()
	setup.format = options.text("format", collection.pack.format_id if collection.pack.format_id else "core-duel")
	setup.seed = options.whole("seed", 7)
	setup.battlefield = options.text("place", "auto")
	if setup.battlefield not in SaveFile.BATTLEFIELDS: setup.battlefield = "auto"
	setup.best_of = 3 if options.whole("best") == 3 else 1
	for deck in options.text("decks", "0,1").split(","):
		var seat := UiTypes.SeatSetup.new()
		seat.deck = deck.to_int()
		setup.seats.append(seat)
	return setup

# ------------------------------------------------------------------- collection

## await. Opens the cards that the player imported before. Answers what the player should know about it.
func _reopen() -> String:
	var kept := Collection.new()
	_opening = kept
	kept.advanced.connect(loading.show_progress)
	loading.skip_requested.connect(func() -> void:
		kept.cancelled = true
		loading.end_progress()
		loading.tell("Starting with the showcase set"))
	get_tree().create_timer(PATIENCE, true, false, true).timeout.connect(func() -> void: if _opening == kept and not kept.cancelled: loading.offer_skip())
	var receipt := await kept.open_kept(self)
	_opening = null
	loading.end_progress()
	if kept.cancelled: return ""
	if kept.problem:
		print("The imported cards did not open: ", kept.problem)
		# Cards that aren't damaged may open with another version.
		if CardStore.intact(): return STILL_KEPT
		CardStore.forget()
		return NOT_OPENED
	collection = kept
	var renewed := kept.receipt != receipt
	if renewed: CardStore.keep(kept)
	kept.drop_files()
	# A new version of the engine wrote a new receipt, and says once what it can't use.
	return UiWords.aside(kept.aside) if renewed and kept.aside else ""

## await. Opens card files of the player. The current cards stay in use until all is well, and until the
## player has finished what they do with them.
func import(database: String, decks: String) -> void:
	if _opening != null: return
	var next := _begin()
	await next.open_files(self, database, decks)
	_end(next)

## await. The same for a card update of the imported cards. Their saved decks stay.
func update_cards(path: String) -> void:
	if _opening != null or collection.showcase: return
	var next := _begin()
	await next.open_update(self, path)
	_end(next)

func _begin() -> Collection:
	var next := Collection.new()
	_opening = next
	next.advanced.connect(menus.show_import)
	return next

func _end(next: Collection) -> void:
	if next.cancelled: return
	if next.problem:
		_opening = null
		menus.import_finished(next.problem)
		if not menus.visible: hud.toast(next.problem, "error")
		elif menus.screen != "settings": menus.error(next.problem)
	elif _dealing or (match_flow != null and not menus.visible): _hold(next, LEAVE_MATCH)
	elif menus.unsaved(): _hold(next, LEAVE_BUILDER)
	else: _adopt(next)

func _hold(next: Collection, until: String) -> void:
	_held = next
	var now := UiTypes.ImportProgress.new()
	now.steps = menus.importing.steps
	now.current = now.steps.size()
	now.waiting = until
	menus.show_import(now)
	if not menus.visible: hud.toast(UiWords.import_waits(now))

## Works until the new cards are in use. A collection that is still being opened closes itself.
func cancel_import() -> void:
	if _opening == null: return
	_opening.cancelled = true
	if _held != null: _held.close()
	_held = null
	_opening = null
	menus.import_finished()

## Uses imported cards from now on, and at the next start.
func _adopt(next: Collection) -> void:
	_remember(next)
	_use(next)

func _remember(next: Collection) -> void:
	_held = null
	_opening = null
	var kept := CardStore.keep(next)
	# Otherwise the next start would bring back the cards before these.
	if not kept: CardStore.forget()
	if kept and next.changes: menus.import_finished("", "", UiWords.changes(next.changes))
	else: menus.import_finished("", "" if kept else NOT_KEPT)
	next.drop_files()

## Back to the cards of the game, at the next start too.
func restore() -> void:
	if _opening != null: return
	menus.import_finished("", "" if CardStore.forget() else NOT_FORGOTTEN)
	_use(_showcase)

func _use(next: Collection) -> void:
	if next == collection: return
	if match_flow or _dealing: leave()
	_swap(next)
	menus.update_state(_menu_state())

func _swap(next: Collection) -> void:
	if collection != _showcase: collection.close()
	collection = next
	# Decks may have been saved since it was opened.
	collection.pack.load_decks(collection.pack.local_path)
	menus.forget_choices()

# --------------------------------------------------------------------- settings

func _store() -> void:
	var settings := save.settings
	if options.has("quality"):
		# Not the wish of the player.
		settings = settings.duplicate()
		settings.quality = "auto"
	SaveFile.save(save.loadout, settings)

func _change_loadout(next: UiTypes.Loadout) -> void:
	save.loadout = next
	_store()
	menus.update_state(_menu_state())

func _change_settings(next: UiTypes.Settings) -> void:
	var before := save.settings
	save.settings = next
	_apply_settings()
	if next.quality != before.quality: stage.set_quality(next.quality)
	_store()
	menus.update_state(_menu_state())

func _apply_settings() -> void:
	var s := save.settings
	Sound.volumes(s.volumes)
	stage.reduced_motion = s.reduced_motion
	Cards.halo_patterns = s.pattern_halos
	UiKit.apply_settings(self, s)
	Display.apply(get_window(), s)
	stage.picture_height = 0 if s.display == "window" else s.picture_height
	if match_flow == null: return
	match_flow.table.timeline.speed = s.speed
	match_flow.auto_pass = s.auto_pass
	collection.host.preferences(_preferences())

func _preferences() -> Dictionary:
	var s := save.settings
	return {"autoPass": s.auto_pass, "autoTap": s.auto_tap, "orderGraveyard": s.order_graveyard, "stopOwnSpell": s.stop_own_spell, "stopEndStep": s.stop_end_step}

func _set_auto_pass(on: bool) -> void:
	var next: UiTypes.Settings = save.settings.duplicate()
	next.auto_pass = on
	save.settings = next
	_apply_settings()
	_store()

func _follow_quality() -> void: UiKit.set_quality(stage.tier)

# ------------------------------------------------------------------------ menus

func _menu_state() -> UiTypes.MenuState: return MenuWriter.write(collection, save, match_flow != null and not match_flow.state.over)

func _preview(what: Dictionary) -> void:
	if match_flow and not match_flow.state.over: return
	if what.get("battlefield"): _preview_place(what.battlefield)
	if "companion" in what: world.invite("mine", what.companion)
	if what.screen != _screen:
		_screen = what.screen
		exhibit.show_card(MenuWriter.cover(collection, save) if _screen == "home" else null)
	if what.get("card") or what.get("sleeve"): exhibit.show_card(what.get("card"), what.get("sleeve", ""))

## A place that is new to the graphics card builds up piece by piece, and the menu goes on.
func _preview_place(id: String) -> void:
	if world.unveil != null or not WarmUp.is_new(id):
		world.enter(id)
		return
	var unveil := _new_unveil(null, "")
	await world.enter(id)
	await unveil.reveal()
	_drop_unveil(unveil)

# ------------------------------------------------------------------------ match

func _on_start_requested(setup: UiTypes.MatchSetup) -> void:
	setup.seed = options.whole("seed", setup.seed)
	start(setup)

## await. Returns when the first card is dealt. `series` continues a match with its next game.
func start(setup: UiTypes.MatchSetup, series: MatchSeries = null) -> void:
	_starts += 1
	var turn := _starts
	_dealing = true
	await _deal(setup, series, turn)
	if turn != _starts: return
	_dealing = false
	# No match came of it, so nothing uses the cards before.
	if _held != null and match_flow == null: _adopt(_held)

func _deal(setup: UiTypes.MatchSetup, series: MatchSeries, turn: int) -> void:
	_end_match()
	exhibit.show_card(null)
	_screen = ""
	var state := MatchState.new()
	state.setup = setup
	state.pack = collection.pack
	state.loadout = save.loadout
	var host := collection.host
	if (collection.pack.decks_for(setup.format).decks as Array).is_empty():
		_uncover()
		if not menus.visible: menus.show_screen("play", _menu_state())
		return menus.error("Build a deck for this format first.")
	var choices := PackedInt32Array()
	for s in setup.seats: choices.append(s.deck)
	# The decks of a match stay as they were when it began, whatever happens in the deck builder.
	if series == null:
		var offered: Array[UiTypes.DeckListing] = collection.pack.decks_for(setup.format).decks
		var listings: Array[UiTypes.DeckListing] = []
		for i in choices: listings.append(offered[i if i >= 0 and i < offered.size() else 0])
		series = MatchSeries.create(setup, listings, collection.pack.seat_decks(setup.format, choices))
	state.series = series
	var working := [true]
	get_tree().create_timer(MatchFlow.PATIENCE, true, false, true).timeout.connect(func() -> void: if working[0] and turn == _starts and menus.visible: menus.busy(true))
	state.gaps = await collection.gaps_of(series.decks)
	if turn != _starts: return
	await collection.learn_kinds()
	if turn != _starts: return
	var reply: LumenReply = await host.wait(host.create({
		"format": setup.format, "seed": setup.seed, "decks": series.decks, "first": series.first,
		"seats": setup.seats.map(func(s: UiTypes.SeatSetup) -> Dictionary: return {"human": s.human, "difficulty": s.difficulty}),
		"preferences": _preferences()}))
	working[0] = false
	if turn != _starts: return
	menus.busy(false)
	if not reply.ok():
		_uncover()
		if not menus.visible: menus.show_screen("play", _menu_state())
		return menus.error(reply.error)
	var first: Dictionary = reply.value
	var decks := series.listings
	var ids: Array[String] = []
	for p: Dictionary in first.view.players: ids.append(p.playerId)
	state.seats = SEATS.assign(ids, setup, series, save.loadout)
	var home := maxi(0, state.seats.find_custom(func(s: MatchState.Seat) -> bool: return s.human)) if state.people() == 1 else 0
	if state.people() == 1: state.viewer = state.seats[home].id
	var place := setup.battlefield if setup.battlefield != "auto" else save.loadout.battlefield if save.loadout.battlefield != "auto" else MenuWriter.home_of(decks[home])
	menus.hide_menus()
	world.seat(false)
	_fly(table_view.table(_aspect(), state.people() > 0), 2.2)
	var rival := SEATS.rival_companion(setup, decks, save.loadout.companion)
	var missing := backstage.missing([place, save.loadout.companion, rival])
	if missing:
		if not _booting: await _cover_up()
		if turn != _starts: return
		backstage.view = table_view.table(_aspect(), state.people() > 0)
		var tell := (loading if _booting else _cover).tell_part.bind("Raising the battlefield")
		if not backstage.advanced.is_connected(tell): backstage.advanced.connect(tell)
		await backstage.hurry(missing)
		if backstage.advanced.is_connected(tell): backstage.advanced.disconnect(tell)
		if turn != _starts: return
	# All at the same time.
	world.enter(place)
	world.invite("mine", save.loadout.companion)
	world.invite("theirs", rival)
	await Cards.preload_art(_arts(series.decks))
	await world.settle()
	# The first picture of a new place can take long, so the table waits for it.
	var rehearsal := Rehearsal.of(stage, table_view.table(_aspect(), state.people() > 0))
	if rehearsal != null: add_child(rehearsal)
	await WarmUp.pictures(2)
	if rehearsal != null: rehearsal.queue_free()
	if turn != _starts: return
	_uncover()
	_open_table(state, host, first)
	Sound.scene(place)
	Sound.sfx("card.shuffle")

func _open_table(state: MatchState, host: LumenHost, first: Dictionary) -> void:
	backstage.paused = true
	var flow: MatchFlow = MATCH.instantiate()
	match_flow = flow
	add_child(flow)
	flow.auto_pass = save.settings.auto_pass
	flow.table.timeline.speed = save.settings.speed
	flow.table.tall = TableLayout.is_tall(_aspect())
	flow.table.fan.touch = OS.has_feature("mobile")
	flow.announced.connect(world.react)
	flow.tension_changed.connect(Sound.intensity)
	flow.finished.connect(_on_finished)
	if options.has("watch"): flow.reported.connect(func(line: String) -> void:
		print(line)
		if options.text("quit").begins_with("turn") and line.begins_with("Turn %d:" % options.text("quit").trim_prefix("turn").to_int()): quit())
	flow.setup(state, host, hud, vfx, _seat_point)
	input.match_flow = flow
	hud.game_over(null)
	hud.open_hud()
	flow.play(first, options.whole("skip"))

func _arts(decks: Array[Dictionary]) -> PackedStringArray:
	var out := PackedStringArray()
	for d in decks:
		for c: Dictionary in d.main:
			var art := collection.pack.printed(c.cardDefId).art
			if art and art not in out: out.append(art)
	return out

func _on_finished(result: int) -> void:
	# The match is gone then, and nothing new may begin.
	if options.text("quit") == "end": return quit()
	if match_flow.state.view == null: return leave()
	vfx.victory(result)
	Sound.sfx("victory" if result > 0 else "defeat" if result < 0 else "draw.game")
	world.emote("mine", "lose" if result < 0 else "win")

func _end_match() -> void:
	if match_flow == null: return
	input.match_flow = null
	match_flow.close()
	match_flow = null
	backstage.paused = false
	hud.game_over(null)
	hud.handoff("")
	hud.close_hud()

## Ends the match and opens the menus.
func leave() -> void:
	_starts += 1
	_dealing = false
	menus.busy(false)
	_end_match()
	if _held != null:
		var next := _held
		_remember(next)
		_swap(next)
	_uncover()
	world.invite("theirs", "")
	world.seat(true)
	_fly(menu_view.menu(_aspect()), 1.8)
	Sound.scene("menu")
	Sound.intensity(0)
	menus.show_screen("home", _menu_state())

## Only after the match, because the log holds every hidden card (REQ-CORE-004).
func _save_replay() -> void:
	if match_flow == null or not match_flow.state.over: return
	var flow := match_flow
	var reply: LumenReply = await collection.host.wait(collection.host.replay())
	if flow != match_flow: return
	if not reply.ok(): return hud.toast(reply.error, "error")
	var bytes: PackedByteArray = reply.value
	var dialog := FileDialog.new()
	dialog.use_native_dialog = true
	dialog.access = FileDialog.ACCESS_FILESYSTEM
	dialog.file_mode = FileDialog.FILE_MODE_SAVE_FILE
	dialog.filters = PackedStringArray(["*.fpreplay ; Replays"])
	dialog.current_file = "lumen-match.fpreplay"
	dialog.title = "Save replay"
	add_child(dialog)
	dialog.file_selected.connect(func(path: String) -> void:
		var file := FileAccess.open(path, FileAccess.WRITE)
		var done := file != null and file.store_buffer(bytes)
		if file: file.close()
		hud.toast("Replay saved." if done else "The replay could not be saved there.", "info" if done else "error"))
	dialog.visibility_changed.connect(func() -> void: if not dialog.visible: dialog.queue_free.call_deferred())
	dialog.popup_centered_ratio(0.7)

## The next game of the match, or a new match after the last one.
func rematch() -> void:
	if match_flow == null: return
	if match_flow.state.series.goes_on():
		_next_game()
		return
	var setup := match_flow.state.setup
	setup.seed += 1
	start(setup)

## await. Every person at the table may change cards, one after the other. Then the next game begins.
func _next_game() -> void:
	var flow := match_flow
	var state := flow.state
	var series := state.series
	var decks := series.decks.duplicate()
	# A computer player always wants to start.
	var first := series.chooser
	var people := range(state.seats.size()).filter(func(i: int) -> bool: return state.seats[i].human)
	for i: int in people:
		var other := state.seats[1 - i].name
		var ask := UiTypes.SideboardRequest.new()
		ask.player = state.seats[i].name
		ask.cover = people.size() > 1
		ask.title = ("%s: before game %d" % [ask.player, series.game + 1]) if ask.cover else "Before game %d" % (series.game + 1)
		ask.score = state.score()
		ask.action = "Start game %d" % (series.game + 1) if i == people[-1] else "Done"
		ask.deck = decks[i]
		ask.original = series.original[i]
		ask.face = collection.pack.printed.bind(null if ask.cover else save.loadout)
		ask.check = func(deck: Dictionary) -> Dictionary: return await collection.inspect_deck(state.setup.format, deck)
		if series.chooser == i: ask.opponent = other
		elif series.chooser < 0: ask.starts = "Chance decides who starts."
		else: ask.starts = "%s lost last and %s." % [other, "chooses who starts" if ask.cover else "goes first"]
		var answer := await hud.sideboard(ask)
		if flow != match_flow: return
		if answer.is_empty(): return leave()
		decks[i] = answer.deck
		if series.chooser == i: first = i if answer.first else 1 - i
	state.setup.seed += 1
	await start(state.setup, series.next_game(decks, first))

func pause_to_menu() -> void:
	if match_flow == null: return
	if match_flow.state.over: return leave()
	match_flow.pause(true)
	hud.close_hud()
	_fly(menu_view.menu(_aspect()), 1.4)
	menus.show_screen("home", _menu_state())

func resume() -> void:
	if match_flow == null: return
	menus.hide_menus()
	hud.open_hud()
	_fly(_match_view(), 1.2)
	match_flow.pause(false)

func _emote(kind: String) -> void:
	world.emote("mine", kind)
	await get_tree().create_timer(1.1).timeout
	world.emote("theirs", {"taunt": "gasp", "gasp": "taunt"}.get(kind, "cheer"))

# ----------------------------------------------------------------------- camera

func _aspect() -> float:
	var room := get_viewport().get_visible_rect().size
	return room.x / maxf(1.0, room.y)
func _match_view() -> CameraView: return table_view.table(_aspect(), match_flow.state.people() > 0)
func _fly(to: CameraView, seconds := 0.0) -> void: stage.fly(to.position, to.target, to.fov, seconds)

func _fit() -> void:
	if match_flow: match_flow.table.reshape(TableLayout.is_tall(_aspect()))
	_fly(_match_view() if match_flow and not menus.visible else menu_view.menu(_aspect()))

## World point behind a portrait, so that arrows and numbers can reach it. It stays on the table, so
## that blows and sparks are in the picture.
func _seat_point(id: String) -> Vector3:
	var at := hud.anchor(id)
	var from := stage.camera.project_ray_origin(at)
	var way := stage.camera.project_ray_normal(at)
	var hit: Variant = Plane(Vector3.UP, 0.6).intersects_ray(from, way)
	return (hit as Vector3).clamp(Vector3(-7.7, 0, -5.3), Vector3(7.7, 1, 5.4)) if hit != null else from + way * 17.0
