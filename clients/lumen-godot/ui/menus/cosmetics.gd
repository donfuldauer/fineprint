# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends MenuPage
## Table, companion, sleeve and portrait.

const WARE := preload("res://ui/menus/ware.tscn")

func build() -> void:
	var edit := %YourName.get_node(^"%Edit") as LineEdit
	(%YourName as SearchField).setup("Your name", "Your name")
	edit.max_length = 24
	edit.text = state.loadout.name
	var keep := func() -> void: if edit.text.strip_edges() != state.loadout.name: menus.save_loadout({"name": edit.text.strip_edges()})
	edit.focus_exited.connect(keep)
	edit.text_submitted.connect(keep.unbind(1))
	tree_exiting.connect(keep)
	var places: Array[Ware] = [_ware("Match my deck", "The home of the deck you play").with_texture(preload("res://ui/pictures/place_auto.webp")).with_icon("spark")]
	var ids: Array = ["auto"]
	for f in menus.catalog.battlefields:
		places.append(_ware(f.name, f.note).with_texture(f.picture))
		ids.append(f.id)
	_group(%Fields, places, ids, "battlefield", func(v: Variant) -> void: if v != "auto": menus.preview({"battlefield": v}))
	var friends: Array[Ware] = []
	ids = []
	for c in menus.catalog.companions:
		friends.append(_ware(c.name, c.note).shaped(1.0, 80.0, true).with_token(c.icon, c.hue))
		ids.append(c.id)
	friends.append(_ware("None", "Play alone").shaped(1.0, 80.0, true).with_token("close", Color("#8b8896")))
	ids.append("")
	_group(%Companions, friends, ids, "companion", func(v: Variant) -> void: menus.preview({"companion": v}))
	var sleeves: Array[Ware] = []
	ids = []
	for s in menus.catalog.sleeves:
		sleeves.append(_ware(s.name, s.note).shaped(1.4, 128.0).with_texture(s.picture).shining())
		ids.append(s.id)
	_group(%Sleeves, sleeves, ids, "sleeve", func(v: Variant) -> void: menus.preview({"sleeve": v}))
	_portraits()

func _ware(label: String, note := "") -> Ware: return (WARE.instantiate() as Ware).fill(label, note)

## The heroes of the decks and the rare creatures.
func _portraits() -> void:
	var names: Dictionary[String, String] = {}
	for d in state.decks:
		if d.hero == "" or d.hero in names: continue
		var at := state.cards.find_custom(func(c: CardFace) -> bool: return c.art == d.hero)
		names[d.hero] = state.cards[at].name if at >= 0 else d.name
	for c in state.cards: if "LAND" not in c.types and c.rarity in ["mythic", "rare"] and "CREATURE" in c.types and c.art not in names: names[c.art] = c.name
	var wares: Array[Ware] = []
	for slug: String in names: wares.append(_ware(names[slug].get_slice(",", 0)).shaped(1.0, 80.0, true).with_art(slug))
	_group(%Portraits, wares, names.keys(), "avatar", func(_v: Variant) -> void: pass)

func _group(box: WareGroup, wares: Array[Ware], ids: Array, field: String, then: Callable) -> void:
	box.fill(wares, ids.find(state.loadout.get(field)), func(i: int) -> void:
		menus.save_loadout({field: ids[i]})
		then.call(ids[i]))

func fit() -> void:
	super()
	(%Fields as WareGroup).least_width = minf(176.0, size.x * 0.29)
	(%YourName as Control).custom_minimum_size.x = minf(240.0, maxf(90.0, size.x - 240.0))
