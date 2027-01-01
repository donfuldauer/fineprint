# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Hud
extends Control
## The interface over the table. `update_state` paints everything that belongs to the state of the
## match; the other methods show single moments.

signal menu_requested
signal concede_requested
signal pause_requested(paused: bool)
signal auto_pass_requested(on: bool)
signal player_pressed(id: String)
## `zone` is library, graveyard, exile or command.
signal zone_pressed(player: String, zone: String)
## "" when the pointer leaves.
signal stack_hovered(key: String)
## hello, cheer, gasp or taunt.
signal emote_requested(kind: String)
## The next player has the device and may see the cards.
signal reveal_requested
signal exit_requested
signal rematch_requested
signal leave_requested
## Save the finished match as a file. Never during one, because the file holds every hidden card.
signal replay_requested

const PLATE := preload("res://ui/hud/plate.tscn")
const TOAST := preload("res://ui/hud/toast.tscn")
const PAUSE := preload("res://ui/sheets/pause.tscn")
const HANDOFF := preload("res://ui/sheets/handoff.tscn")
const GAME_OVER := preload("res://ui/sheets/game_over.tscn")
const SIDEBOARD := preload("res://ui/sheets/sideboard.tscn")
const EMOTES: Array[String] = ["hello", "cheer", "gasp", "taunt"]

var state: UiTypes.HudState

var _plates: Dictionary[String, PlayerPlate] = {}
var _decision: DecisionPanel
var _cover: UiSheet
var _over: UiSheet
var _last_log := -1
var _broken: UiSheet
## The engine has been at work for longer than a moment.
var _thinking := false
var _hush: Tween

func _ready() -> void:
	UiKit.follow(self)
	resized.connect(_fit)
	(%Menu as UiButton).pressed.connect(open_menu)
	(%LogButton as UiButton).pressed.connect(func() -> void: open_log(not (%Log as Control).visible))
	(%Pause as UiButton).pressed.connect(func() -> void: pause_requested.emit(not state.paused))
	(%Auto as UiButton).pressed.connect(func() -> void: auto_pass_requested.emit(not state.auto_pass))
	(%Log as MatchLog).close_pressed.connect(func() -> void:
		open_log(false)
		if UiKit.by_keyboard: (%LogButton as Control).grab_focus())
	(%Emote as UiButton).pressed.connect(func() -> void: open_wheel(not (%Wheel as Control).visible))
	for i in EMOTES.size(): (%Wheel.get_child(i) as UiButton).pressed.connect(func() -> void:
		open_wheel(false)
		emote_requested.emit(EMOTES[i]))
	(%Items as StackColumn).hovered.connect(stack_hovered.emit)
	(%Items as StackColumn).opened.connect(func(item: UiTypes.StackItem) -> void:
		var notes := PackedStringArray([item.controller + " controls this"])
		if item.text: notes.insert(0, "This ability: " + item.text)
		if item.targets: notes.append("Targets " + ", ".join(item.targets))
		if item.face: detail(item.face, notes, item.unread))
	_fit()

# ------------------------------------------------------------------------ input

func _input(event: InputEvent) -> void:
	UiKit.note_input(event)
	if event is InputEventScreenTouch and not event.is_pressed(): _fit.call_deferred()
	if (%Wheel as Control).visible and event is InputEventMouseButton and event.is_pressed() and is_visible_in_tree():
		var at := (event as InputEventMouse).global_position
		if not (%Emote as Control).get_global_rect().has_point(at) and not %Wheel.get_children().any(func(w: Control) -> bool: return w.get_global_rect().has_point(at)): open_wheel(false)

func _unhandled_input(event: InputEvent) -> void:
	if not is_visible_in_tree() or not event.is_pressed(): return
	if event.is_action_pressed(&"ui_cancel") and _close_small(): return accept_event()
	if event is InputEventJoypadButton and (event as InputEventJoypadButton).button_index == JOY_BUTTON_START:
		open_menu()
		return accept_event()
	var key := event as InputEventKey
	if key and not key.echo and key.keycode == KEY_L and not key.is_command_or_control_pressed() and not key.alt_pressed:
		open_log(not (%Log as Control).visible)
		return accept_event()
	# Tab or the pad starts at the decision when nothing has the focus yet.
	if get_viewport().gui_get_focus_owner() == null and (event.is_action_pressed(&"ui_focus_next") or (event is InputEventJoypadButton and (event as InputEventJoypadButton).button_index in [JOY_BUTTON_DPAD_UP, JOY_BUTTON_DPAD_DOWN, JOY_BUTTON_DPAD_LEFT, JOY_BUTTON_DPAD_RIGHT])):
		_focus_decision()
		if get_viewport().gui_get_focus_owner() == null: (%Menu as Control).grab_focus()
		accept_event()

func _close_small() -> bool:
	for pair: Array in [[%Wheel, %Emote, open_wheel], [%Log, %LogButton, open_log]]:
		if not (pair[0] as Control).visible: continue
		(pair[2] as Callable).call(false)
		if UiKit.by_keyboard: (pair[1] as Control).grab_focus()
		return true
	return false

func open_log(on: bool) -> void:
	(%Log as Control).visible = on
	(%LogButton as UiButton).set_pressed_no_signal(on)
	if not on: return
	(%Unread as Control).hide()
	(%Ticker as Control).hide()
	(%Log as MatchLog).to_end()
	UiKit.enter(%Log, 0.0, Vector2(-20, 0), 0.4)

func open_wheel(on: bool) -> void:
	(%Wheel as Control).visible = on
	(%Emote as UiButton).set_pressed_no_signal(on)
	if not on: return
	for i in %Wheel.get_child_count():
		var wedge := %Wheel.get_child(i) as UiButton
		if UiKit.still: continue
		wedge.modulate.a = 0.0
		wedge.offset_transform_enabled = true
		wedge.offset_transform_pivot_ratio = Vector2(0.5, 0.5)
		wedge.offset_transform_scale = Vector2.ONE * 0.3
		var t := wedge.create_tween().set_parallel().set_trans(Tween.TRANS_BACK).set_ease(Tween.EASE_OUT)
		t.tween_property(wedge, ^"offset_transform_scale", Vector2.ONE, 0.4).set_delay(i * 0.04)
		t.tween_property(wedge, ^"modulate:a", 1.0, 0.2).set_delay(i * 0.04)
	if UiKit.by_keyboard: (%Wheel.get_child(0) as Control).grab_focus()

func open_menu() -> void:
	if _sheet_open(): return
	var sheet := PAUSE.instantiate() as PauseSheet
	sheet.fill(state)
	sheet.log_requested.connect(open_log.bind(true))
	sheet.menu_requested.connect(menu_requested.emit)
	sheet.exit_requested.connect(exit_requested.emit)
	sheet.auto_pass_changed.connect(auto_pass_requested.emit)
	sheet.concede_requested.connect(func() -> void: AskSheet.ask(self, "Concede this game?" if state.series else "Concede this match?", "Your opponent wins this game. The match goes on unless this decides it." if state.series else "Your opponents win and the match ends now.", "Concede", concede_requested.emit, true))
	sheet.open(self)

func _sheet_open() -> bool: return get_children().any(func(c: Node) -> bool: return c is UiSheet)

# ----------------------------------------------------------------------- layout

## Places everything for the size of the window.
func _fit() -> void:
	if not is_inside_tree(): return
	var phone := UiKit.phone(self)
	var low := UiKit.low(self)
	var small := UiKit.room(self).x <= 1000
	var pad := clampf(size.x * 0.014, 9.6, 22.4)
	# On a tall screen the hand lies along the bottom, so everything there moves up.
	var hand := size.y * 0.19 if phone and state and state.hands else 0.0
	var folded := not _dock_open()
	(%Tools as Control).position = Vector2(pad, pad)
	var crowd := state != null and state.seats.size() > 2
	var under := pad + maxf(38.4, UiKit.finger(self))
	(%Ticker as Control).position = Vector2(pad, pad + (214.0 if crowd else 150.0) if phone else under + 8.0)
	(%Ticker as Control).custom_minimum_size.x = 0
	var log_box := %Log as Control
	log_box.position = Vector2(pad, under + 9.6)
	log_box.size.x = minf(304.0, size.x - 32.0)
	(log_box as MatchLog).most = minf(size.y * 0.56, 480.0)
	var dock := %Dock as Control
	var width := 208.0 if low else minf(201.6, size.x * 0.52) if phone else 232.0 if small else 288.0
	if phone and not folded: width = size.x - pad * 2.0
	dock.offset_right = -pad
	dock.offset_left = -pad - width
	dock.offset_bottom = -pad - hand
	dock.offset_top = dock.offset_bottom
	(%Track as PhaseBar).beat_size = 19.2 if low else 25.6
	var me := %Me as Control
	me.position = Vector2(pad, size.y - pad - hand)
	me.visible = not (phone and not folded)
	var stack := %Stack as Control
	var wide := 200.0 if low else 168.0 if phone else 216.0 if small else 256.0
	stack.size.x = wide
	stack.position = Vector2(size.x - pad - wide, size.y * 0.26 if phone else pad + 3.2)
	(%StackTitle as Control).visible = not low
	(%Toasts as Control).offset_bottom = -size.y * (0.4 if low else 0.34)
	if state: _place_plates()
	if not phone:
		for i in 4:
			var a := deg_to_rad(-112.0 + i * 32.0)
			_wedge(i, 80.0, Vector2(cos(a), sin(a)) * 163.2)
	else: for i in 4: _wedge(i, 70.4, Vector2(i * 75.2 + 12.8, -153.6))

func _wedge(i: int, width: float, at: Vector2) -> void:
	var w := %Wheel.get_child(i) as UiButton
	w.least = Vector2(width, width)
	w.size = Vector2(width, width)
	w.position = at - Vector2(width, width) * 0.5

func _dock_open() -> bool:
	var choice := _decision as ChoicePanel
	return choice != null and choice.layout == "dock" and choice.part("Sheet").visible and not choice.body.get_meta(&"folded", false)

func _place_plates() -> void:
	var phone := UiKit.phone(self)
	var low := UiKit.low(self)
	var foes := %Foes as Container
	var crowd := foes.get_child_count() > 1
	for p: PlayerPlate in foes.get_children(): p.face_size = 56.0 if low else (51.2 if phone else 62.4) if crowd else 80.0
	var pad := clampf(size.x * 0.014, 9.6, 22.4)
	foes.add_theme_constant_override(&"h_separation", int(clampf(size.x * 0.014, 6.4, 20.8)))
	foes.add_theme_constant_override(&"v_separation", 16 if phone else 4)
	foes.custom_minimum_size.x = size.x * 0.96 if phone and crowd else size.x - 420.0 if size.x > 1100 else size.x * 0.6
	foes.size = foes.get_combined_minimum_size()
	foes.position = Vector2((size.x - foes.size.x) * 0.5, pad * 0.7 + (54.4 if phone else 0.0))
	var mine := _home_plate()
	var emote := %Emote as Control
	emote.size = emote.get_combined_minimum_size()
	if mine:
		mine.fit()
		mine.face_size = 70.4 if low else 73.6 if phone else 94.4
		mine.size = mine.get_combined_minimum_size()
		mine.position = Vector2(0, -mine.size.y - (emote.size.y + 8.0 if phone else 0.0))
	var plate_width := mine.size.x if mine else 0.0
	emote.position = Vector2(0, -emote.size.y) if phone else Vector2(plate_width + 8.0, -emote.size.y)
	(%Wheel as Control).position = Vector2(25.6, -25.6) if phone else Vector2(plate_width + 8.0 + emote.size.x - 19.2, -19.2)

func _home_plate() -> PlayerPlate:
	for c in %Me.get_children(): if c is PlayerPlate and not c.is_queued_for_deletion(): return c
	return null

# ------------------------------------------------------------------------ state

func update_state(next: UiTypes.HudState) -> void:
	var before := state
	var turned := before and accessibility_description != _turn_text(next)
	state = next
	_seat_players(next)
	(%Turn as Label).text = "Turn %d" % next.turn if next.turn > 0 else "Before turn 1"
	(%Now as Label).text = UiWords.step_name(next.step)
	(%Sky as Label).text = {"DAY": "Day", "NIGHT": "Night"}.get(next.day_night, "")
	(%Sky as Control).visible = (%Sky as Label).text != ""
	(%Track as PhaseBar).mine = next.mine
	(%Track as PhaseBar).step = next.step
	accessibility_description = _turn_text(next)
	if turned: (%Announcer as Label).text = accessibility_description
	(%Stack as Control).visible = not next.stack.is_empty() or %Items.get_child_count() > 0
	(%StackTitle as Label).text = "Stack · %d" % next.stack.size() if next.stack.size() > 1 else "Stack"
	(%StackTitle as Control).modulate.a = 0.0 if next.stack.is_empty() else 1.0
	(%Items as StackColumn).show_items(next.stack)
	(%Log as MatchLog).fill(next.log)
	_tick(next.log)
	_wait()
	var pause := %Pause as UiButton
	pause.visible = next.spectating
	pause.symbol = "play" if next.paused else "pause"
	pause.named("Play" if next.paused else "Pause", true)
	(%Auto as UiButton).visible = not next.spectating
	(%Auto as UiButton).set_pressed_no_signal(next.auto_pass)
	(%Emote as Control).visible = not next.spectating
	_fit()

func _turn_text(s: UiTypes.HudState) -> String:
	var who := "Your turn"
	if not s.mine:
		var at := s.seats.find_custom(func(x: UiTypes.SeatState) -> bool: return x.active)
		who = s.seats[at].name if at >= 0 else "Turn %d" % s.turn
	return "%s: %s" % [who, UiWords.step_name(s.step)]

func _seat_players(next: UiTypes.HudState) -> void:
	var at := next.seats.find_custom(func(s: UiTypes.SeatState) -> bool: return s.mine)
	var me: UiTypes.SeatState = next.seats[at] if at >= 0 else next.seats[0] if next.spectating and next.seats else null
	for id: String in _plates.keys():
		if next.seats.any(func(s: UiTypes.SeatState) -> bool: return s.id == id): continue
		_plates[id].queue_free()
		_plates.erase(id)
	var place := 0
	for s in next.seats:
		if s.id not in _plates:
			var fresh := PLATE.instantiate() as PlayerPlate
			fresh.pressed.connect(player_pressed.emit.bind(s.id))
			fresh.zone_pressed.connect(func(zone: String) -> void: zone_pressed.emit(s.id, zone))
			_plates[s.id] = fresh
		var p := _plates[s.id]
		var home: Node = %Me if s == me else %Foes
		if p.get_parent() != home:
			if p.get_parent(): p.get_parent().remove_child(p)
			home.add_child(p)
		p.home = s == me
		p.crowded = s != me and next.seats.size() > 2
		if s == me: home.move_child(p, 0)
		else:
			home.move_child(p, place)
			place += 1
		p.update(s)

func _tick(rows: Array[Dictionary]) -> void:
	if rows.is_empty() or rows[-1].id == _last_log: return
	_last_log = rows[-1].id
	if (%Log as Control).visible: return
	(%Unread as Control).show()
	var ticker := %Ticker as Control
	var text := %TickerText as RichTextLabel
	var plain := (rows[-1].text as String)
	var widest := minf(272.0, size.x * (0.7 if UiKit.phone(self) else 0.4)) - 35.0
	UiKit.write(text, plain, 13)
	text.custom_minimum_size.x = minf(widest, text.get_theme_font(&"normal_font").get_string_size(plain, HORIZONTAL_ALIGNMENT_LEFT, -1, 16).x + 4.0)
	text.size.x = text.custom_minimum_size.x
	ticker.show()
	ticker.set_deferred(&"size", Vector2.ZERO)
	ticker.minimum_size_changed.connect(ticker.set_deferred.bind(&"size", Vector2.ZERO), CONNECT_REFERENCE_COUNTED)
	ticker.modulate.a = 1.0
	if _hush: _hush.kill()
	UiKit.enter(ticker, 0.0, Vector2(-10, 0), 0.4)
	_hush = create_tween()
	_hush.tween_interval(4.2)
	_hush.tween_property(ticker, ^"modulate:a", 0.0, 0.01 if UiKit.still else 0.4)
	_hush.tween_callback(ticker.hide)

func _wait() -> void:
	var waiting := %Waiting as Control
	waiting.visible = _decision == null and (_thinking or (state != null and state.status != ""))
	if state == null: return
	(%Status as Label).text = "Thinking…" if _thinking else state.status
	(%Dots as Control).visible = not state.paused

## Says that the engine needs longer than usual.
func thinking(on: bool) -> void:
	if on == _thinking: return
	_thinking = on
	_wait()

## A call to the engine failed. `answer` is func(again: bool): try again, or go back to the menu, which
## is the only way without `can_retry`.
func trouble(reason: String, answer: Callable, can_retry := true) -> void:
	if is_instance_valid(_broken): _broken.dismiss()
	inspect(null)
	var sheet := AskSheet.ask(self, "The rules engine did not answer", reason, "Try again" if can_retry else "Back to menu", answer.bind(can_retry))
	sheet.sticky = true
	var back := sheet.get_node(^"%No") as UiButton
	back.text = "Back to menu"
	back.accessibility_name = "Back to menu"
	back.pressed.connect(answer.bind(false))
	back.visible = can_retry
	_broken = sheet

# --------------------------------------------------------------------- decisions

## Shows the choice, or removes it with null.
func decision(panel: DecisionPanel) -> void:
	var owner_now := _focus_owner()
	var had := _decision != null and owner_now != null and _decision.is_ancestor_of(owner_now)
	if _decision and _decision != panel and is_instance_valid(_decision):
		if _decision is ChoicePanel: (_decision as ChoicePanel).dispose()
		else: _decision.queue_free()
	_decision = panel
	_wait()
	if panel == null: return _fit()
	if panel.get_parent() == null:
		if panel.layout == "wide":
			add_child(panel)
			move_child(panel, (%Toasts as Node).get_index())
		else: %Slot.add_child(panel)
		panel.changed.connect(_fit)
	(panel as ChoicePanel).folded.connect(_fit)
	_fit()
	if not _sheet_open() and (had or (UiKit.by_keyboard and _focus_owner() == null)): _focus_decision()

func _focus_owner() -> Control: return get_viewport().gui_get_focus_owner()

func _focus_decision() -> void:
	var choice := _decision as ChoicePanel
	if choice == null: return
	var primary := choice.part("Primary") as BaseButton
	if primary.is_visible_in_tree() and not primary.disabled: primary.grab_focus()
	else: UiKit.focus_first(choice)

# ----------------------------------------------------------------------- moments

## `tone` is mine, theirs or neutral.
func banner(title: String, subtitle := "", tone := "neutral") -> void: (%Banner as HudBanner).play(title, subtitle, tone)

## `tone` is info or error.
func toast(text: String, tone := "info") -> void:
	%Toasts.add_child((TOAST.instantiate() as HudToast).fill(text, tone))
	while %Toasts.get_child_count() > 3: %Toasts.get_child(0).free()
	if tone == "error": UiKit.sfx("ui.error")

## Enlarges a card next to a point of the viewport. Null hides it.
func inspect(face: CardFace, at := Vector2.INF, notes := PackedStringArray(), unread := PackedStringArray()) -> void:
	if face == null: return (%Inspect as CardInspector).close()
	(%Inspect as CardInspector).open(face, at if at.is_finite() else size * 0.5, notes, unread)

func detail(face: CardFace, notes := PackedStringArray(), unread := PackedStringArray()) -> void:
	inspect(null)
	DetailSheet.show_card(self, face, notes, [], 0, false, func(_face: CardFace) -> PackedStringArray: return unread)

## `unread` is func(face: CardFace) -> PackedStringArray. `plays` has one entry per face, valid when a
## click plays the card.
func zone(title: String, faces: Array[CardFace], unread := Callable(), plays: Array[Callable] = []) -> void:
	inspect(null)
	ZoneSheet.show_zone(self, title, faces, unread, plays)

## Covers everything until the named player has the device. "" removes the cover.
func handoff(name_of_player: String) -> void:
	if is_instance_valid(_cover): _cover.dismiss()
	_cover = null
	if name_of_player == "": return
	inspect(null)
	var sheet := HANDOFF.instantiate() as HandoffSheet
	sheet.fill(name_of_player)
	sheet.accepted.connect(reveal_requested.emit)
	_cover = sheet
	sheet.open(self)

## Null removes it.
func game_over(result: UiTypes.GameOver) -> void:
	if is_instance_valid(_over): _over.dismiss()
	_over = null
	if result == null: return
	inspect(null)
	var sheet := GAME_OVER.instantiate() as GameOverSheet
	sheet.fill(result)
	sheet.rematch.connect(rematch_requested.emit)
	sheet.left.connect(leave_requested.emit)
	sheet.replay_requested.connect(replay_requested.emit)
	_over = sheet
	sheet.open(self)

## await. Lets a player change cards between two games. Answers { deck, first }, or {} when the player
## leaves the match or the table closes.
func sideboard(request: UiTypes.SideboardRequest) -> Dictionary:
	inspect(null)
	if request.cover:
		var cover := HANDOFF.instantiate() as HandoffSheet
		cover.fill(request.player)
		(cover.get_node(^"%Ready") as PrimaryButton).title = "Show my deck"
		cover.open(self)
		await cover.closed
		if not visible: return {}
	var sheet := SIDEBOARD.instantiate() as SideboardSheet
	sheet.fill(request)
	sheet.open(self)
	await sheet.closed
	return sheet.answer

func open_hud() -> void: show()
## Also closes every sheet.
func close_hud() -> void:
	hide()
	inspect(null)
	open_log(false)
	open_wheel(false)
	for c in get_children(): if c is UiSheet: (c as UiSheet).dismiss()

# -------------------------------------------------------------- for the 3D table

## Middle of a player's portrait, in viewport units. For arrows and effects.
func anchor(player: String) -> Vector2:
	var p: PlayerPlate = _plates.get(player)
	return p.center() if p and p.is_visible_in_tree() else size * 0.5

## Room that a docked choice covers, in viewport units: { top, right, bottom, left }.
func insets() -> Dictionary:
	var out := {"top": 0.0, "right": 0.0, "bottom": 0.0, "left": 0.0}
	if _decision == null or _decision.layout == "wide" or not is_visible_in_tree(): return out
	var r := _decision.get_global_rect()
	# On a narrow screen the panel spans the bottom, otherwise it takes a corner on the right.
	if r.size.x > size.x * 0.7: out.bottom = roundf(size.y - r.position.y)
	elif r.size.x > 0: out.right = roundf(size.x - r.position.x)
	return out
