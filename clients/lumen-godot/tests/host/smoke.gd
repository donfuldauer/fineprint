# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## The extension inside Godot: threads, signals, conversion and shutdown. The logic has its own
## tests in rust/. Exits with 0 when all is well.
##   godot --headless --path . --script res://tests/host/smoke.gd

const DATA := "res://shared/data/lumen"
## A busy machine with a debug build needs minutes for a whole match.
const PATIENCE := 1200.0

var _failures := 0
var _host: LumenHost
var _pack := {}

func _initialize() -> void:
	create_timer(PATIENCE).timeout.connect(func() -> void:
		push_error("The smoke test took too long.")
		quit(2))
	_run()

func _run() -> void:
	# JSON turns integers into floats here. The host has to cope with that.
	_pack = JSON.parse_string(FileAccess.get_file_as_string(DATA + ".json"))
	_host = LumenHost.new()
	root.add_child(_host)
	for part: Callable in [_errors, _privacy, _seeds, _bots, _shutdown]:
		print("smoke: ", String(part.get_method()).trim_prefix("_"))
		await part.call()
	print("smoke: ", "ok" if _failures == 0 else "%d failures" % _failures)
	quit(mini(_failures, 1))

func _check(ok: bool, what: String) -> void:
	if ok: return
	_failures += 1
	push_error("FAILED: " + what)

func _ask(id: int) -> Variant:
	var reply: LumenReply = await _host.wait(id)
	_check(reply.ok() and reply.id == id, "request %d: %s" % [id, reply.error])
	return reply.value

func _request(humans: Array[bool], seed: Variant) -> Dictionary:
	var decks: Array[Dictionary] = []
	var seats: Array[Dictionary] = []
	for i in humans.size():
		decks.append(_pack.decks[i].deck)
		seats.append({"human": humans[i], "difficulty": "adept"})
	return {"format": "core-duel", "seed": seed, "decks": decks, "seats": seats, "preferences": {"autoPass": true, "autoTap": true}}

func _errors() -> void:
	var early: LumenReply = await _host.wait(_host.next())
	_check(not early.ok() and early.value == null, "next without a match must fail")
	var stray: LumenReply = await _host.wait(12345)
	_check(not stray.ok(), "waiting for an unknown request must fail")
	var broken: LumenReply = await _host.wait(_host.load_database("junk".to_utf8_buffer()))
	_check(not broken.ok(), "junk is no database")
	var info: Dictionary = await _ask(_host.load_database(FileAccess.get_file_as_bytes(DATA + ".fpdb")))
	_check(info.formats.any(func(f: Dictionary) -> bool: return f.id == "core-duel" and f.min == 2), "formats")
	var request := _request([true, false], 11)
	_check(await _ask(_host.valid("core-duel", request.decks)), "the decks are legal")
	_check(not await _ask(_host.valid("core-duel", [{"main": []}, {}])), "empty decks are not legal")
	request.seats[0].difficulty = Vector2.ZERO
	var odd: LumenReply = await _host.wait(_host.create(request))
	_check(not odd.ok(), "a vector is no difficulty")

func _privacy() -> void:
	var frame: Dictionary = await _settle(await _ask(_host.create(_request([true, false], 11))))
	_check(frame.mode == "human", "a person decides")
	var hands: Dictionary = frame.view.zones.hands
	_check(hands.PLAYER_1.all(func(c: Dictionary) -> bool: return c.has("cardDefId")), "my hand is open")
	_check(not hands.PLAYER_2.any(func(c: Dictionary) -> bool: return c.has("cardDefId") or c.has("objectId")), "their hand is closed")
	_check(typeof(frame.pending.requestId) == TYPE_INT, "integers stay integers")
	var keep := {"keepHand": {"bottom": []}}
	var verdict: Dictionary = await _ask(_host.legal(keep))
	_check(verdict == {"legal": true, "failures": [], "redacted": false, "invalidChoice": false}, "keeping is legal")
	verdict = await _ask(_host.legal(&"passPriority"))
	_check(verdict.legal == false and verdict.invalidChoice == true, "passing is not")
	var report: Dictionary = await _ask(_host.inspect_deck("core-duel", _request([true, false], 11).decks[0]))
	_check(report.valid and report.errors is Array and report.warnings is Array and report.gaps is Dictionary, "a deck report has every part")
	var wrong: LumenReply = await _host.wait(_host.answer("nonsense"))
	_check(not wrong.ok(), "nonsense is refused")
	frame = await _settle(await _ask(_host.answer(keep)))
	_check(frame.pending.choiceType != "MULLIGAN_DECISION", "the match goes on")
	await _ask(_host.preferences({"autoPass": false}))
	frame = await _ask(_host.concede())
	_check(frame.mode == "over" and Array(frame.over.losers) == [1], "conceding ends a duel")
	var log: PackedByteArray = await _ask(_host.replay())
	_check(not log.is_empty(), "there is a replay log")

func _settle(frame: Dictionary) -> Dictionary:
	while frame.mode == "auto": frame = await _ask(_host.next())
	return frame

func _seeds() -> void:
	var hashes := {}
	for seed: Variant in [-1, "18446744073709551615", {"$int": "18446744073709551615"}, 9223372036854775807]:
		var frame: Dictionary = await _ask(_host.create(_request([false, false], seed)))
		hashes[frame.view.stateHash] = true
	_check(hashes.size() == 2, "seeds keep all 64 bits")

## A whole match through the plain signal, while the main thread keeps drawing frames.
func _bots() -> void:
	var tally := {"seq": 0, "events": 0, "error": ""}
	var over := [false]
	var listen := func(_id: int, frame: Variant, error: String) -> void:
		if error != "":
			tally.error = error
			over[0] = true
			return
		_check(frame.seq == tally.seq + 1, "every moment arrives once")
		tally.seq = frame.seq
		tally.events += frame.events.size()
		over[0] = frame.mode == "over"
		if not over[0]: _host.next()
	_host.replied.connect(listen)
	var started := Time.get_ticks_msec()
	# A short match, as they go.
	var request := _request([false, false], "11400714819323198485")
	request.seats[0].difficulty = "apprentice"
	_host.create(request)
	var longest := 0
	while not over[0]:
		var before := Time.get_ticks_usec()
		await process_frame
		longest = maxi(longest, Time.get_ticks_usec() - before)
	_host.replied.disconnect(listen)
	_check(tally.error == "", tally.error)
	_check(tally.seq > 20 and tally.events > 50, "a match has many moments")
	print("smoke: %d moments, %d events, %d ms, longest frame %.1f ms" % [tally.seq, tally.events, Time.get_ticks_msec() - started, longest / 1000.0])

## Frees the host in the middle of its work.
func _shutdown() -> void:
	await _ask(_host.create(_request([false, false], 9)))
	for i in 5: _host.next()
	await process_frame
	var before := Time.get_ticks_msec()
	_host.free()
	_check(Time.get_ticks_msec() - before < 5000, "the host stops soon")
	# One that never worked, and one outside the tree.
	LumenHost.new().free()
	var idle := LumenHost.new()
	idle.next()
	idle.free()
