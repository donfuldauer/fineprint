# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## The first start and the first match in a place show things piece by piece. In the end nothing may
## stay hidden, and nothing may stay in front of the game.

func test() -> void:
	WarmUp.always = true
	haste = 4.0
	var parts: Array[String] = []
	await open_game()
	check(_whole(), "after the first start everything is shown")
	check(not WarmUp.is_new("ziggurat"), "and its place is known") if game.world.battlefield.name == "Ziggurat" else null
	check(WarmUp.is_new("neon"), "another place is not")

	var match_setup := setup("core-duel", 9, [0, 1], [0])
	match_setup.battlefield = "neon"
	game.start(match_setup)
	if not await until(func() -> bool:
		if game._cover != null and game._cover._step.text not in parts: parts.append(game._cover._step.text)
		return game.match_flow != null, "a match in a new place"): return
	check(parts.size() > 3 and "%" in parts[-1], "a screen covers it and counts: %s" % ", ".join(parts))
	check(_whole() and game._cover == null and not WarmUp.is_new("neon"), "then the place is complete, uncovered and known")
	await wait(3.0)
	check(not _covered(), "the screen is gone")
	game.leave()

	# In the menu it builds up by itself.
	game._preview({"battlefield": "vesper", "screen": "table"})
	await until(func() -> bool: return game.world.battlefield.name == "Vesper" and game.world.unveil == null, "a preview of a new place")
	check(_whole() and WarmUp.is_new("vesper"), "a preview shows everything, but its first match still gets ready")

	# Leaving in the middle.
	match_setup.battlefield = "vesper"
	game.start(match_setup)
	await until(func() -> bool: return game._cover != null and game.world.unveil != null, "the screen again")
	game.leave()
	await until(func() -> bool: return game.world.unveil == null, "its end")
	await wait(3.0)
	check(_whole() and not _covered() and game.match_flow == null, "leaving early leaves nothing hidden and no screen")
	WarmUp.always = false

func _whole() -> bool:
	return game.find_children("*", "GeometryInstance3D", true, false).all(func(node: GeometryInstance3D) -> bool: return node.layers != 0)

func _covered() -> bool: return not game.find_children("*", "ColorRect", true, false).filter(func(node: Node) -> bool: return node is LoadingScreen).is_empty()
