# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## Matches that are left in the middle, one after another in every place and with every companion,
## with a new window size and quality during play. Nothing may pile up.

const PLACES: Array[String] = ["ziggurat", "neon", "vesper", "meridian"]
const PETS: Array[String] = ["ember", "tock", "pip", "umbra"]
const TIERS: Array[String] = ["low", "high", "medium", "ultra"]
const SIZES: Array[Vector2i] = [Vector2i(1280, 720), Vector2i(720, 1280), Vector2i(1920, 1080), Vector2i(800, 600)]

func test() -> void:
	haste = 8.0
	await open_game()
	# The same four matches again and again, so that fonts, pictures and pools are full before the count.
	for i in 12: await one(i % 4)
	var before := await count()
	for i in 12: await one(i % 4)
	var after := await count()
	# A pool that grows takes some 5 MB at once, at most twice, and then stays. What piles up does so
	# in every round.
	for round in 3:
		if after[4] <= before[4] + 3e6: break
		print("       memory %.1f to %.1f MB, 12 more matches" % [before[4] / 1e6, after[4] / 1e6])
		before[4] = after[4]
		for i in 12: await one(i % 4)
		after = await count()
	print("       nodes %d to %d, objects %d to %d, resources %d to %d, orphans %d to %d, memory %.1f to %.1f MB" % [before[0], after[0], before[1], after[1], before[2], after[2], before[3], after[3], before[4] / 1e6, after[4] / 1e6])
	check(after[0] <= before[0] + 20, "12 more matches leave no nodes behind")
	check(after[3] <= before[3], "and none outside the tree")
	# Godot itself leaves about ten small objects a match, a few for every scene that a thread loads.
	check(after[1] <= before[1] + 250, "no objects but Godot's own")
	check(after[2] <= before[2] + 40, "no resources")
	check(after[4] <= before[4] + 3e6, "and no memory")

	# Scenes that are no longer wanted when they arrive.
	for id: String in PLACES: Sound.scene(id)
	Sound.scene("menu")
	var last := await count()
	check(last[2] <= after[2] + 40 and last[4] <= after[4] + 3e6, "sounds of a place that was left again are gone")

	# As when the program closes, which waits for the mixer.
	Sound.close()
	check(not Sound.is_silent(), "the mixer still holds sounds that just stopped")
	if await until(Sound.is_silent, "silence"): check(true, "and lets go of them")
	Sound.scene("neon")
	check(Sound._asked.is_empty() and Sound._scene_players().is_empty(), "no music after that")

func one(i: int) -> void:
	var setup := setup("core-duel", 20 + i, [i % 4, (i + 1) % 4])
	setup.battlefield = PLACES[i % 4]
	var loadout: UiTypes.Loadout = game.save.loadout.duplicate()
	loadout.companion = PETS[i % 4]
	game._change_loadout(loadout)
	await game.start(setup)
	await wait(12.0)
	get_tree().root.size = SIZES[i % 4]
	game.stage.set_quality(TIERS[i % 4])
	await wait(3.0 + i)
	check(flow().state.view.turn.turnNumber > 0, "match %d in %s, left on turn %d" % [i, setup.battlefield, flow().state.view.turn.turnNumber])
	game.leave()
	await wait(8.0)

## await. At rest in the menu, in the same place.
func count() -> Array:
	get_tree().root.size = SIZES[0]
	game.stage.set_quality("low")
	await game.world.enter("ziggurat")
	# Loads take real time, which runs slower than the clock of the game here.
	while not Sound._asked.is_empty(): await get_tree().process_frame
	await game.world.settle()
	await Cards.settle()
	# Old music fades out.
	await wait(30.0)
	# The mixer lets go of it in real time, late on a busy computer. What stays for good never falls.
	var least := INF
	var since := Time.get_ticks_msec()
	while Time.get_ticks_msec() - since < 3000:
		await get_tree().process_frame
		var now := Performance.get_monitor(Performance.OBJECT_RESOURCE_COUNT)
		if now < least:
			least = now
			since = Time.get_ticks_msec()
	return [Performance.OBJECT_NODE_COUNT, Performance.OBJECT_COUNT, Performance.OBJECT_RESOURCE_COUNT, Performance.OBJECT_ORPHAN_NODE_COUNT, Performance.MEMORY_STATIC].map(func(m: int) -> float: return Performance.get_monitor(m))
