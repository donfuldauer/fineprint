# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SampleHand
extends RefCounted
## Seven random cards of the main deck, and the draws after them.

static func deal(host: Control, deck: Dictionary, cards: DeckCatalog) -> void:
	var all: Array[String] = []
	var leaders: Array = deck.get("commandZone", [])
	# A leader waits in the command zone.
	for row: Dictionary in deck.main: for i in maxi(0, int(row.count) - leaders.count(row.cardDefId)): all.append(row.cardDefId)
	var room := host.get_viewport_rect().size
	var sheet := PopupSheet.show_popup(host, "Sample hand", minf(1180.0, room.x - 48.0))
	var width := floorf(clampf((minf(1180.0, room.x - 48.0) - 120.0) / 7.0, 92.0, 150.0))
	var scroll := ScrollContainer.new()
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	scroll.custom_minimum_size.y = minf(room.y * 0.6, roundf(width * 1.4) * (1.0 if room.x > 900 else 2.0) + 24.0)
	var hand := HFlowContainer.new()
	hand.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	hand.alignment = FlowContainer.ALIGNMENT_CENTER
	hand.add_theme_constant_override(&"h_separation", 10)
	hand.add_theme_constant_override(&"v_separation", 10)
	scroll.add_child(hand)
	sheet.body.add_child(scroll)
	var note := UiKit.label("", &"Hint", true)
	note.set(&"accessibility_live", 1)
	sheet.body.add_child(note)
	var left: Array[String] = []
	var held: Array[String] = []
	var more: Array[UiButton] = []
	var draw := func() -> void:
		if left.is_empty(): return
		var id: String = left.pop_back()
		held.append(id)
		var face := cards.face_of(id)
		var b := UiButton.make("", func() -> void: if face: DetailSheet.show_card(host, face), &"Flat").named("View " + cards.name_of(id))
		b.least = Vector2(width, roundf(width * 1.4))
		b.add_child(CardPicture.new(face, width))
		hand.add_child(b)
	var tell := func() -> void:
		var lands := held.filter(func(id: String) -> bool: return id in cards.entries and cards.entries[id].land).size()
		note.text = "%s, %s · %d left in the deck" % [UiKit.plural(held.size(), "card"), UiKit.plural(lands, "land"), left.size()]
		if more: more[0].disabled = left.is_empty()
	var start := func() -> void:
		left.assign(all)
		left.shuffle()
		held.clear()
		UiKit.clear(hand)
		for i in 7: draw.call()
		tell.call()
		UiKit.sfx("card.shuffle")
	sheet.offer("Close")
	more.append(sheet.offer("Draw a card", func() -> void:
		draw.call()
		tell.call(), true))
	sheet.offer("New hand", start, true)
	start.call()
