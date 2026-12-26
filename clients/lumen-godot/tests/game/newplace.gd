# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## The first start prepares only the menu. Everything else gets ready behind it, and a match that starts
## earlier waits for what it needs. In the end nothing may stay hidden or in front of the game, and the
## place of the menu keeps its light.

func test() -> void:
	WarmUp.always = true
	haste = 4.0
	var parts: Array[String] = []
	await open_game()
	var stage: Backstage = game.backstage
	check(_whole(game.world), "after the first start the menu's place is shown")
	check(stage.missing(["neon", "umbra"] as Array[String]) == (["cards", "neon", "umbra"] as Array[String]), "a match would still wait for cards, place and companion")

	var match_setup := setup("core-duel", 9, [0, 1], [0])
	match_setup.battlefield = "neon"
	game.start(match_setup)
	if not await until(func() -> bool:
		if game._cover != null and game._cover._step.text not in parts: parts.append(game._cover._step.text)
		return game.match_flow != null, "a match in a new place"): return
	var shares := parts.filter(func(text: String) -> bool: return "%" in text).map(func(text: String) -> int: return text.to_int())
	var rising := shares.duplicate()
	rising.sort()
	check(shares.size() > 3 and shares == rising and shares[-1] <= 100, "a screen covers it and counts up: %s" % ", ".join(shares.slice(0, 40)))
	check(_whole(game.world) and game._cover == null and stage.missing(["neon"] as Array[String]).is_empty(), "then the place is complete, uncovered and known")
	check(game.world.battlefield.name == "Neon", "and it is the one that was asked for")
	await wait(3.0)
	check(not _covered(), "the screen is gone")
	var before := stage._jobs.size()
	await wait(3.0)
	check(stage._jobs.size() >= before - 1, "nothing gets ready during a match")
	game.leave()

	# Leaving in the middle.
	WarmUp._known.erase("vesper")
	stage._done.erase("vesper")
	match_setup.battlefield = "vesper"
	game.start(match_setup)
	await until(func() -> bool: return game._cover != null, "the screen again")
	game.leave()
	await wait(3.0)
	check(not _covered() and game.match_flow == null, "leaving early leaves no screen")

	# The rest, while the menu is open.
	if not await until(func() -> bool: return stage._jobs.is_empty() and not stage._busy, "the end of the work behind the menu"): return
	check(stage.missing(["ziggurat", "vesper", "neon", "meridian", "ember", "tock", "pip", "umbra"] as Array[String]).is_empty(), "everything is ready")
	await wait(0.5)
	check(stage.get_child_count() == 0 and _whole(game), "and nothing of it is left or hidden: %s" % [stage.get_children()])
	game.start(match_setup)
	await until(func() -> bool: return game.match_flow != null or game._cover != null, "a match")
	check(game._cover == null, "it starts without a screen")
	WarmUp.always = false

func _whole(root: Node) -> bool:
	return root.find_children("*", "GeometryInstance3D", true, false).all(func(node: GeometryInstance3D) -> bool: return node.layers != 0)

func _covered() -> bool: return not game.find_children("*", "ColorRect", true, false).filter(func(node: Node) -> bool: return node is LoadingScreen).is_empty()
