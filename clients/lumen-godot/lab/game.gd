# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Node
## The real game, brought to a certain moment for a picture:
##   tools/shot.sh res://lab/game.tscn out.png 0.1 "watch&seed=300&skip=330" 960x540
## Takes every option of the game (see game/launch_options.gd), and:
##   at=<decision>|human|play|arrows|turn3|attack|stack|over
##                  when the match stops; play is when the person can play a card,
##                  arrows when the choice of the person draws one
##   play=0,1       a person, who plays what glows, against the computer (at=human by default)
##   hover=0        raises that card of the hand
##   screen=play    opens another screen of the menus

@export var main: Main
var _since := 0.0

func shot_setup(options: Dictionary) -> void:
	# Software rendering is slow, and nothing of the way there is in the picture.
	get_viewport().disable_3d = true
	if main.collection == null: await main.started
	if "play" in options: main.start(_person_first(options))
	if "play" in options or "watch" in options:
		var until: String = options.get("at", "human" if "play" in options else "0")
		while not _is_at(until):
			await get_tree().process_frame
			if main.match_flow and main.match_flow.decision and main.stage.time - _since > 0.3:
				_since = main.stage.time
				_choose(main.match_flow)
		if until not in ["human", "over"]: main.match_flow.pause(true)
		if "hover" in options: main.match_flow.table.hover(main.match_flow.table.hand[int(options.hover)], Vector2.ZERO)
	elif "screen" in options: main.menus.go(options.screen)
	await get_tree().create_timer(float(options.get("rest", "1.6"))).timeout
	# Cards print themselves in pictures of their own.
	for i in 5: await get_tree().process_frame
	await Cards.settle()
	get_viewport().disable_3d = false

func _process(_delta: float) -> void:
	# A picture now and then, because work for the graphics card piles up without any.
	if get_viewport().disable_3d: RenderingServer.render_loop_enabled = main.stage.time < 1.0 or Engine.get_process_frames() % 40 < 3

## The person plays what glows, attacks with everything and otherwise takes the suggestion.
func _choose(flow: MatchFlow) -> void:
	var panel := flow.decision
	var halos := panel.halos()
	var glows := func(id: String) -> bool: return halos.get(id, "none") in ["playable", "target"]
	var ids: Array = flow.table.hand if panel.kind == "PRIORITY_ACTION" else halos.keys()
	var at := ids.find_custom(glows)
	if panel.kind in ["DECLARE_ATTACKERS", "PRIORITY_ACTION"] and at >= 0 and panel.pick(ids[at]): return
	if not panel.confirm(): panel.pick(ids[at] if at >= 0 else flow.table.hand[0])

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
		"play": return flow.decision != null and _can_play(flow)
		"arrows": return flow.decision != null and not flow.decision.links().is_empty()
		"attack": return flow.state.view.battlefield.any(func(c: Dictionary) -> bool: return TableView.attacking(c) != "")
		"stack": return not flow.state.view.stack.is_empty()
	if until.begins_with("turn"): return flow.state.view.turn.turnNumber >= int(until)
	return flow.state.frame.decisions >= int(until)

func _can_play(flow: MatchFlow) -> bool:
	return flow.decision.kind == "PRIORITY_ACTION" and flow.table.hand.any(func(id: String) -> bool: return flow.decision.halos().get(id, "none") != "none")
