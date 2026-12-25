# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node
## The real game, brought to a certain moment for a picture:
##   tools/shot.sh res://lab/game.tscn out.png 0.1 "watch&seed=300&skip=330" 960x540
## Takes every option of the game (see game/launch_options.gd), and:
##   at=<decision>|human|turn3|attack|stack|over   when the match stops
##   play=0,1       a person with the first deck against the computer (at=human by default)
##   hover=0        raises that card of the hand
##   screen=play    opens another screen of the menus

@export var main: Main

func shot_setup(options: Dictionary) -> void:
	# Software rendering is slow, and nothing of the way there is in the picture.
	RenderingServer.render_loop_enabled = false
	if main.collection == null: await main.started; print("started ", Time.get_ticks_msec())
	if "play" in options: main.start(_person_first(options))
	if "play" in options or "watch" in options:
		var until: String = options.get("at", "human" if "play" in options else "0")
		while not _is_at(until): await get_tree().process_frame
		if until not in ["human", "over"]: main.match_flow.pause(true)
		if "hover" in options: main.match_flow.table.hover(main.match_flow.table.hand[int(options.hover)], Vector2.ZERO)
	elif "screen" in options: main.menus.go(options.screen)
	print("there ", Time.get_ticks_msec())
	await get_tree().create_timer(float(options.get("rest", "1.6"))).timeout
	# Printing needs pictures.
	RenderingServer.render_loop_enabled = true
	await get_tree().process_frame
	await Cards.settle()

func _person_first(options: Dictionary) -> UiTypes.MatchSetup:
	var setup := UiTypes.MatchSetup.new()
	setup.format = options.get("format", "core-duel")
	setup.seed = int(options.get("seed", "7"))
	setup.battlefield = options.get("place", "auto")
	for deck: String in options.play.split(","):
		var seat := UiTypes.SeatSetup.new()
		seat.human = setup.seats.is_empty()
		seat.deck = int(deck)
		setup.seats.append(seat)
	return setup

func _is_at(until: String) -> bool:
	var flow := main.match_flow
	if flow == null or flow.state.view == null: return false
	if flow.state.over: return true
	match until:
		"over": return false
		"human": return flow.decision != null
		"attack": return flow.state.view.battlefield.any(func(c: Dictionary) -> bool: return TableView.attacking(c) != "")
		"stack": return not flow.state.view.stack.is_empty()
	if until.begins_with("turn"): return flow.state.view.turn.turnNumber >= int(until)
	return flow.state.frame.decisions >= int(until)
