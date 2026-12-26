# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Uses cards the way a game does and checks what comes back:
##   godot --headless --path . --script res://cards/tools/check_cards.gd
## Also prints what a full table costs per frame in scripts.

var _failed := 0

func _initialize() -> void:
	await process_frame
	var cards := CardFactory.main
	_expect(cards != null, "the autoload Cards is there")
	# Everything can be set before the card enters the tree.
	var card := cards.create() as Card
	card.set_mode("tile", true)
	card.set_sleeve("tidal")
	card.set_flash(0.5)
	card.set_dissolve(0.2, Color.RED)
	card.set_face(CardSamples.make("ixaru"))
	root.add_child(card)
	await cards.settle()
	await process_frame
	_expect(_value(card, &"tile_map") != null, "a tile is printed")
	_expect(_value(card, &"ink_map") == null, "a tile does not hold a printed card")
	_expect(_value(card, &"art_map") != null, "the illustration is there")
	_expect(card.hit_body().get_meta(&"card") == card and card.hit_body().collision_layer == 2, "the body leads to the card")
	_expect((card.get_node(^"Hit/CardShape") as CollisionShape3D).disabled, "the body has the shape of the tile")

	card.set_mode("card")
	for i in 60: await process_frame
	await cards.settle()
	_expect(_value(card, &"ink_map") != null, "the card is printed again")
	_expect(is_zero_approx(_value(card, &"morph")), "the card is a card again")

	var twin := cards.create()
	twin.set_face(CardSamples.make("ixaru"))
	root.add_child(twin)
	await cards.settle()
	await process_frame
	_expect(is_same(_value(card, &"ink_map"), _value(twin, &"ink_map")), "equal cards share one print")

	var status := CardStatus.new()
	card.set_mode("tile", true)
	card.set_status(status)
	await cards.settle()
	await process_frame
	var before: Texture2D = _value(card, &"tile_map")
	status.damage = 2
	card.set_status(status)
	await cards.settle()
	await process_frame
	_expect(not is_same(before, _value(card, &"tile_map")), "damage prints the tile again, also when the status changed in place")

	# A card may leave while it is being printed.
	for how in 2:
		var gone := cards.create()
		var face := CardSamples.make("overvolt")
		face.name = "Gone %d" % how
		face.art = "no_such_picture_%d" % how
		gone.set_face(face)
		root.add_child(gone)
		await process_frame
		if how == 0: cards.recycle(gone)
		else: gone.free()
	await cards.settle()
	_expect(cards.create() != null, "cards come from the pool")

	for art: String in ["../../project", "ixaru/../ixaru", "", "UPPER"]:
		var face := CardSamples.make("overvolt")
		face.art = art
		_expect((await cards.art(face)) != null, "\"%s\" gets a painting" % art)
	var picture := await cards.portrait(CardSamples.make("countess_orsolya", "glass"), 210)
	_expect(picture.get_size() == Vector2(210, 294), "a portrait has its size")
	_expect(is_same(picture, await cards.portrait(CardSamples.make("countess_orsolya", "glass"), 210)), "portraits are kept")
	for symbol: String in ["{W}", "T", "2/W", "12", "<b>", "../x", "é", ""]: _expect(CardFactory.glyph(symbol, 24).get_size() == Vector2(24, 24), "glyph %s" % symbol)

	var stage := Stage.new()
	stage.tier = "low"
	stage.add_to_group(&"stage")
	root.add_child(stage)
	for i in 3: await process_frame
	await cards.settle()
	await process_frame
	_expect(cards.tile_lanes[0].size.x == 256 and (_value(card, &"tile_map") as Texture2D).get_width() == 256, "quality changes the size of prints")
	_expect(_value(card, &"depth_steps") == 1, "quality changes the depth of illustrations")
	stage.free()
	await process_frame

	card.free()
	twin.free()
	var table: Array[Card] = []
	var slugs := CardSamples.slugs()
	for i in 60:
		var c := cards.create() as Card
		c.set_mode("tile", true)
		c.set_face(CardSamples.make(slugs[i % slugs.size()]))
		root.add_child(c)
		table.append(c)
	var camera := Camera3D.new()
	root.add_child(camera)
	await cards.settle()
	for i in 30: await process_frame
	var start := Time.get_ticks_usec()
	for i in 100: for c in table: c._process(1.0 / 60)
	print("60 tiles cost %.2f ms per frame" % ((Time.get_ticks_usec() - start) / 100000.0))
	print("%d checks failed" % _failed)
	quit(1 if _failed else 0)

func _value(card: CardNode, name: StringName) -> Variant:
	return ((card.get_node(^"Inner/Front") as MeshInstance3D).material_override as ShaderMaterial).get_shader_parameter(name)

func _expect(good: bool, what: String) -> void:
	if good: return
	_failed += 1
	push_error("Not so: " + what)
