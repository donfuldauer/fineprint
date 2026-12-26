# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends GameTest
## Every prop and companion of every place answers a click of the mouse, in the menu and in a match.

func test() -> void:
	await open_game()
	await wait(1.0)
	for place: String in SaveFile.BATTLEFIELDS:
		if place == "auto": continue
		await game.start(_watched(place))
		await until(func() -> bool: return flow() != null, "a match")
		flow().pause(true)
		await wait(2.5)
		var things := _things()
		check(things.size() >= 6, "%s has things to click: %s" % [place, ", ".join(things.keys())])
		for thing in things: check(await _answers(thing), "%s: %s answers a click" % [place, thing])

func _watched(place: String) -> UiTypes.MatchSetup:
	var out := setup("core-duel", 7, [0, 1])
	out.battlefield = place
	return out

## Labels with every point of the window that belongs to them.
func _things() -> Dictionary[String, PackedVector2Array]:
	var out: Dictionary[String, PackedVector2Array] = {}
	for y in range(8, 720, 12):
		for x in range(8, 1280, 12):
			var prop := game.world.prop_at(Vector2(x, y))
			if prop: out[prop.label] = out.get(prop.label, PackedVector2Array()) + PackedVector2Array([Vector2(x, y)])
	return out

## Clicks where neither a card nor the interface is in the way, and listens for the answer. Asks
## again, because a bird may be away and a companion may be busy.
func _answers(thing: String) -> bool:
	for attempt in 6:
		var spots := Array(_things().get(thing, PackedVector2Array()))
		# First where the thing is all around, because things sway.
		var inside := func(at: Vector2) -> int:
			var count := 0
			for x in range(-2, 3): for y in range(-2, 3): if at + Vector2(x, y) * 12.0 in spots: count += 1
			return count
		var depth: Dictionary[Vector2, int] = {}
		for spot: Vector2 in spots: depth[spot] = inside.call(spot)
		spots.sort_custom(func(a: Vector2, b: Vector2) -> bool: return depth[a] > depth[b])
		for spot: Vector2 in spots:
			if table().hit(spot): continue
			point_at(spot)
			for frame in 3: await get_tree().process_frame
			if get_tree().root.gui_get_hovered_control() != game.input: continue
			var before := Sound._clock
			await click(spot)
			await wait(1.5)
			if Sound._voices.any(func(v: LumenSoundBoard.Voice) -> bool: return v.start > before): return true
			break
		await wait(1.0)
	return false
