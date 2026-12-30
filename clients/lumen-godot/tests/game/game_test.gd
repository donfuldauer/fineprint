# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name GameTest
extends Node
## Base of the tests that drive the real game. tests/game/run.gd starts one and ends with 0 or 1.
## Any error or warning in the log is a failure too.

class Watcher extends Logger:
	var problems: Array[String] = []
	func _log_error(function: String, file: String, line: int, code: String, rationale: String, _editor: bool, _type: int, _traces: Array[ScriptBacktrace]) -> void:
		problems.append("%s:%d %s %s %s" % [file, line, function, code, rationale])

## Messages of a fault in Godot 4.7 without a screen. That renderer keeps meshes, materials and textures
## in lists without a lock (servers/rendering/dummy/storage), so two loading threads sometimes get the
## same entry. The real renderer locks its lists.
const UNLOCKED: Array[String] = ["servers/rendering/dummy/storage/mesh_storage.h", "servers/rendering/dummy/storage/texture_storage.h", "servers/rendering/storage/utilities.h:100 update_end"]

## Seconds that a wait may take. The engine thinks in real time.
var patience := 90.0

var game: Main
var failures := 0
## How many times as fast as the 60 pictures a second the clock runs.
var haste := 1.0
## Lines of the log that a test provokes on purpose.
var expected: Array[String] = []
var _watcher := Watcher.new()

## await. Returns the exit code.
func run() -> int:
	OS.add_logger(_watcher)
	# Without a screen the window is tiny.
	get_tree().root.size = Vector2i(1280, 720)
	SaveFile.path = "user://test_%d.json" % OS.get_process_id()
	# A crashed test may have had the same number.
	CardStore.forget()
	await test()
	await close_game()
	DirAccess.remove_absolute(SaveFile.path)
	CardStore.forget()
	if DisplayServer.get_name() == "headless": expected.append_array(UNLOCKED)
	for problem in _watcher.problems:
		if not expected.any(func(e: String) -> bool: return e in problem): check(false, "nothing in the log, but: " + problem)
	print(get_script().resource_path.get_file(), ": ", "ok" if failures == 0 else "%d failures" % failures)
	return mini(failures, 1)

## A coroutine with the test.
func test() -> void: pass

func check(right: bool, what: String) -> void:
	print("  ok   " if right else "  FAIL ", what)
	failures += int(not right)

## await. A fresh start of the game, as after launching it.
func open_game() -> void:
	game = (load("res://game/main.tscn") as PackedScene).instantiate()
	get_tree().root.add_child(game)
	# The game sets it from its options.
	Engine.time_scale = haste
	Engine.physics_ticks_per_second = roundi(60.0 / haste)
	await game.started

func close_game() -> void:
	if game == null: return
	game.queue_free()
	game = null
	await wait(0.2)

func wait(seconds: float) -> void: await get_tree().create_timer(seconds).timeout

## await. False when it never happens.
func until(what: Callable, name: String) -> bool:
	var end := Time.get_ticks_msec() + int(patience * 1000.0)
	while Time.get_ticks_msec() < end:
		if what.call(): return true
		await get_tree().process_frame
		if OS.has_environment("GAME_TRACE") and Engine.get_process_frames() % 300 == 0:
			var f := flow()
			print(Time.get_ticks_msec(), " ms, frame ", Engine.get_process_frames(), ", ", root_state(f))
	check(false, "waited in vain for: " + name)
	return false

## For GAME_TRACE=1.
func root_state(f: MatchFlow) -> String:
	return "decision %d turn %d %s nodes %d" % [f.state.frame.decisions, f.state.view.turn.turnNumber, f.state.frame.mode, get_tree().get_node_count()] if f and f.state.view else "no match"

func setup(format: String, seed: int, decks: Array[int], people: Array[int] = [], difficulty := "apprentice") -> UiTypes.MatchSetup:
	var out := UiTypes.MatchSetup.new()
	out.format = format
	out.seed = seed
	for i in decks.size():
		var seat := UiTypes.SeatSetup.new()
		seat.human = i in people
		seat.deck = decks[i]
		seat.difficulty = difficulty
		out.seats.append(seat)
	return out

func flow() -> MatchFlow: return game.match_flow
func table() -> Table: return flow().table
func kind() -> String: return flow().decision.kind if flow() and flow().decision else ""

# ----------------------------------------------------------------- real input

func point_at(at: Vector2, buttons := 0) -> void:
	var event := InputEventMouseMotion.new()
	event.position = at
	event.global_position = at
	event.button_mask = buttons
	get_tree().root.push_input(event, true)

func press(at: Vector2, down: bool, button := MOUSE_BUTTON_LEFT, device := 0) -> void:
	var event := InputEventMouseButton.new()
	event.position = at
	event.global_position = at
	event.button_index = button
	event.pressed = down
	event.device = device
	get_tree().root.push_input(event, true)

## await.
func click(at: Vector2, device := 0) -> void:
	point_at(at)
	await wait(0.1)
	press(at, true, MOUSE_BUTTON_LEFT, device)
	await wait(0.05)
	press(at, false, MOUSE_BUTTON_LEFT, device)
	await wait(0.05)

## await.
func drag(from: Vector2, to: Vector2) -> void:
	point_at(from)
	await wait(0.3)
	press(from, true)
	for i in 6:
		point_at(from.lerp(to, (i + 1) / 6.0), MOUSE_BUTTON_MASK_LEFT)
		await wait(0.05)
	press(to, false)
	await wait(0.05)

## await.
func key(code: Key) -> void:
	for down: bool in [true, false]:
		var event := InputEventKey.new()
		event.keycode = code
		event.physical_keycode = code
		event.pressed = down
		get_tree().root.push_input(event)
		await wait(0.05)

# ------------------------------------------------------------------- interface

## The last visible button that shows or is named like this, or null.
func button(text: String) -> BaseButton:
	var found: BaseButton = null
	for b: BaseButton in game.find_children("*", "BaseButton", true, false):
		if b.is_visible_in_tree() and not b.disabled and _words_of(b).containsn(text): found = b
	return found

func _words_of(b: BaseButton) -> String:
	var out: String = b.accessibility_name + "\n" + (b.text if b is Button else "")
	for l: Label in b.find_children("*", "Label", true, false): out += "\n" + l.text
	return out

## Everything that can be read in a part of the interface.
func words(of: Node) -> String:
	var out := ""
	for l: Label in of.find_children("*", "Label", true, false): if l.is_visible_in_tree(): out += l.text + "\n"
	for l: RichTextLabel in of.find_children("*", "RichTextLabel", true, false): if l.is_visible_in_tree(): out += l.get_parsed_text() + "\n"
	return out

## await. A mouse click on a button.
func push(text: String) -> bool:
	if not await until(func() -> bool: return button(text) != null, "button " + text): return false
	# Sheets and panels slide in.
	await wait(0.6)
	var b := button(text)
	if b == null: return false
	await click(b.get_global_rect().get_center())
	return true

## await. Plays the suggested answers with Space until something holds.
func play_until(what: Callable, name: String) -> bool:
	var end := Time.get_ticks_msec() + int(patience * 1000.0)
	while Time.get_ticks_msec() < end:
		if what.call(): return true
		if kind():
			# Discarding has no suggested answer, so the first card goes.
			if kind() == "SELECT_OBJECTS_FROM_ZONE" and not flow().decision.confirm(): flow().decision.pick(table().hand[0])
			else: await key(KEY_SPACE)
		await wait(0.1)
	check(false, "played in vain until: " + name)
	return false

func has_choice() -> bool: return kind() != ""
