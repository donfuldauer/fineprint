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
	# Every place and companion once, because fonts, pictures and pools fill up on first use.
	for i in 4: await one(i)
	var before := await count()
	for i in 10: await one(i)
	var after := await count()
	print("       nodes %d to %d, objects %d to %d, resources %d to %d, orphans %d to %d, memory %.1f to %.1f MB" % [before[0], after[0], before[1], after[1], before[2], after[2], before[3], after[3], before[4] / 1e6, after[4] / 1e6])
	check(after[0] <= before[0] + 20, "10 more matches leave no nodes behind")
	check(after[3] <= before[3], "and none outside the tree")
	check(after[1] <= before[1] + 300, "no objects")
	check(after[2] <= before[2] + 60, "no resources")
	check(after[4] <= before[4] + 8e6, "and no memory")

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
	await wait(20.0)
	await Cards.settle()
	return [Performance.OBJECT_NODE_COUNT, Performance.OBJECT_COUNT, Performance.OBJECT_RESOURCE_COUNT, Performance.OBJECT_ORPHAN_NODE_COUNT, Performance.MEMORY_STATIC].map(func(m: int) -> float: return Performance.get_monitor(m))
