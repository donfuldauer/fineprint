# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Reads synthetic cards and labels of the engine: the mana of lands, the words of triggers, and what a
## viewer may be told.
## Run: godot --headless --path . --script res://tests/ui/reading_test.gd

const CARDS := {
	"test.twin": {"name": "Twin Meadow", "types": ["LAND"], "typeLine": "Land — Forest Plains", "description": "({T}: Add {G} or {W}.)"},
	"test.finder": {"name": "Finder's Path", "types": ["LAND"], "typeLine": "Land", "description": "{T}, Sacrifice this land: Search your library for a green card."},
	"test.prism": {"name": "Prism Vale", "types": ["LAND"], "typeLine": "Land", "description": "{T}: Add one mana of any color."},
	"test.waste": {"name": "Grey Flat", "types": ["LAND"], "typeLine": "Legendary Land", "description": "{T}: Add {C}.\n{T}: Add {U/R}."},
	"test.blank": {"name": "Quiet Ox", "cost": "{1}{G}", "types": ["CREATURE"], "typeLine": "Creature — Ox", "power": 2, "toughness": 2},
	"test.field": {"name": "Plain Field", "types": ["LAND"], "typeLine": "Land", "land": "G"},
	"test.herald": {"name": "Test Herald", "types": ["CREATURE"], "typeLine": "Legendary Creature — Scout",
		"description": "Flying\nWhen this creature enters, draw a card.\nWhenever this creature attacks, you gain 1 life."},
}
var _passed := 0
var _failed := 0

func _initialize() -> void:
	await process_frame
	UiKit.still = true
	_lands()
	_abilities()
	_series()
	_labels()
	_hidden()
	_piles()
	_names()
	_words()
	_pay()
	_card_options()
	_chance()
	_settings()
	_gaps()
	_counts()
	print("%s (%d checks)" % ["FAILED %d" % _failed if _failed else "ALL PASS", _passed + _failed])
	quit(1 if _failed else 0)

func _check(name: String, got: Variant, want: Variant) -> void:
	if var_to_str(got) == var_to_str(want):
		_passed += 1
		return
	_failed += 1
	printerr("FAIL %s: got %s want %s" % [name, var_to_str(got), var_to_str(want)])

func _pack() -> CardPack: return CardPack.parse(JSON.stringify({"cards": CARDS, "decks": [{"name": "Test", "deck": {"main": [{"cardDefId": "test.twin", "count": 60}], "sideboard": []}}]}))
func _colors(id: String) -> String: return "".join(_pack().printed(id).land_colors)

## Every kind of mana that a land makes, and none that it doesn't.
func _lands() -> void:
	_check("two land types", _colors("test.twin"), "WG")
	_check("a search makes no mana", _colors("test.finder"), "")
	_check("any color", _colors("test.prism"), "WUBRG")
	_check("colorless and hybrid", _colors("test.waste"), "URC")
	_check("words", "".join(CardPack.land_colors([], "{T}: Add one red or green mana.")), "RG")
	_check("a color that is not mana", "".join(CardPack.land_colors([], "{T}: Add {B}. A white creature gets +1/+1.")), "B")
	_check("a land without text", _colors("test.field"), "G")
	# Neither text nor a color of mana: the face is still painted.
	var blank := _pack().printed("test.blank")
	_check("a card without text", blank.name if blank else "", "Quiet Ox")
	_check("a card without text makes no mana", _colors("test.blank"), "")
	_check("filter", _pack().printed("test.finder").shown_colors(), PackedStringArray(["C"]))
	# A land that lost its abilities makes what its new type gives, and says so.
	var now := _card(4, "test.prism", ["LAND"], ["Island"], [{"abilityId": "basic", "kind": "ACTIVATED"}])
	_check("present mana", "".join(_pack().face_of(now).land_colors), "U")
	_check("present types", _pack().face_of(now).type_line, "Land — Island")
	_check("supertypes stay", _pack().face_of(_card(5, "test.herald", ["ARTIFACT", "CREATURE"], ["Scout"], [])).type_line, "Legendary Artifact Creature — Scout")

## A card that isn't in the pack, such as a token that an effect defines, has the name that the engine gives.
func _names() -> void:
	var id := "inline." + "c4d3".repeat(16)
	var token := _card(4, id, ["CREATURE"], ["Warrior"], [])
	token.evaluatedCharacteristics.name = "Warrior Token"
	_check("a token of an effect", _pack().face_of(token).name, "Warrior Token")
	_check("in the log", _state({"battlefield": [token]}).spoken("OBJ_4"), "Warrior Token")
	var known := _herald(5)
	known.evaluatedCharacteristics.name = "test.herald"
	_check("the pack comes first", _pack().face_of(known).name, "Test Herald")
	var sample := _card(6, "test.new_scout", ["CREATURE"], ["Scout"], [])
	sample.evaluatedCharacteristics.name = "test.new_scout"
	_check("a sample card", _pack().face_of(sample).name, "New Scout")

func _card(n: int, id: String, types: Array, subtypes: Array, abilities: Array) -> Dictionary:
	return {"objectId": "OBJ_%d" % n, "cardId": "CARD_%d" % n, "cardDefId": id, "ownerId": "PLAYER_1", "controllerId": "PLAYER_1", "counters": {}, "markedDamage": 0,
		"status": {"tapped": false, "flipped": false, "faceDown": false, "phasedOut": false},
		"evaluatedCharacteristics": {"cardTypes": types, "subtypes": subtypes, "colors": [], "manaCost": "", "power": null, "toughness": null, "abilities": abilities}}

func _herald(n: int) -> Dictionary:
	# Not in the order of the text, because the stable id decides.
	return _card(n, "test.herald", ["CREATURE"], ["Scout"], [{"abilityId": "hit", "kind": "TRIGGERED", "textSpan": [12, 20]}, {"abilityId": "fly", "kind": "KEYWORD", "textSpan": [0, 1]},
		{"abilityId": "come", "kind": "TRIGGERED", "textSpan": [2, 11]}, {"abilityId": "lent", "kind": "TRIGGERED", "grantedBy": "OBJ_9"}])

func _state(zones := {}) -> MatchState:
	var out := MatchState.new()
	out.pack = _pack()
	for i in 2:
		var seat := MatchState.Seat.new()
		seat.id = "PLAYER_%d" % (i + 1)
		seat.name = ["Wren", "Tamsin"][i]
		out.seats.append(seat)
	out.viewer = "PLAYER_1"
	out.view = TableView.new({"viewerId": "PLAYER_1", "players": [], "turnInfo": {}, "zones": {"battlefield": [], "stack": [], "command": [], "exile": [], "graveyards": {}, "hands": {}, "libraries": {}}.merged(zones, true)})
	return out

## The same steps as in clients/lumen/tests/host.spec.mjs.
func _series() -> void:
	var names := PackedStringArray(["Wren", "Tamsin"])
	var match_setup := UiTypes.MatchSetup.new()
	match_setup.best_of = 3
	var series := MatchSeries.create(match_setup, [], [{}, {}])
	series.record([])
	_check("a draw counts for nobody", [series.wins, series.chooser, series.goes_on()], [PackedInt32Array([0, 0]), -1, true])
	series.record([0])
	_check("one win", [series.score(names, 0), series.chooser], ["You lead 1–0", 1])
	series.record([])
	_check("the last loser still chooses", series.chooser, 1)
	series.record([1])
	_check("a tie", [series.score(names, -1), series.chooser, series.goes_on()], ["The match is tied 1–1", 0, true])
	series.record([1])
	_check("two wins", [series.score(names, 0), series.goes_on()], ["Tamsin wins the match 2–1", false])
	_check("three players", MatchSeries.create(match_setup, [], [{}, {}, {}]).best_of, 1)

func _abilities() -> void:
	var modal := "Choose one or both:\n• Draw a card.\n• Gain 2 life."
	_check("chosen modes", ", ".join(CardReading.chosen_modes(modal, [[1, 2], [0, 2]])), "Gain 2 life., Draw a card.")
	_check("two lists", ", ".join(CardReading.chosen_modes(modal + "\nVigilance\n• One.\n• Two.", [[0, 2]])), "Option 1")
	var state := _state({"battlefield": [_herald(5)]})
	_check("by id and place", state.ability("OBJ_5", "come"), "When this creature enters, draw a card.")
	_check("not by order", state.ability("OBJ_5", "hit"), "Whenever this creature attacks, you gain 1 life.")
	_check("what another card lends is not printed here", state.ability("OBJ_5", "lent"), "")
	_check("unknown", state.ability("OBJ_7", "come"), "")

## REQ-EVENT-002. A label of the engine becomes words, and never shows an id.
func _labels() -> void:
	var state := _state({"battlefield": [_herald(5), _card(6, "test.twin", ["LAND"], ["Forest"], [])]})
	var info := state.trigger("object 5 ability come with who=player 2, what=object 6")
	_check("trigger name", info.name, "Test Herald")
	_check("trigger text", info.text, "When this creature enters, draw a card.")
	_check("what differs", info.differs(), "for Tamsin, for Twin Meadow")
	_check("trigger picture", info.face.id, "test.herald")
	_check("player", state.trigger("player 2 ability upkeep").name, "Tamsin")
	_check("hidden card", state.trigger("hidden card ability cycled").name, CardReading.UNKNOWN)
	_check("unknown object", state.trigger("object 77 ability a1").line(), CardReading.UNKNOWN)
	_check("other text", state.trigger("Begin subgame"), null)
	_check("ids in a text", CardReading.named("object 5 and PLAYER_2", state.label), "Test Herald and Tamsin")

	var ctx := UiSamples.context(func(_a: Variant) -> void: pass)
	ctx.label = state.label
	ctx.trigger = state.trigger
	var request := UiSamples.request("ORDER_SIMULTANEOUS_TRIGGERS", {"payload": {"triggers": ["object 5 ability come with who=player 1", "object 5 ability come with who=player 2", "object 5 ability hit"]}})
	var panel := ChoicePanel.create(request, ctx)
	root.add_child(panel)
	var names := panel.find_children("*", "TriggerRow", true, false).map(func(r: Node) -> String: return (r as Control).accessibility_name)
	_check("rows", names, ["Test Herald: Whenever this creature attacks, you gain 1 life.", "Test Herald: When this creature enters, draw a card.: for Tamsin", "Test Herald: When this creature enters, draw a card.: for Wren"])
	panel.dispose()

## REQ-CORE-004. A card shown to one person has a name in their panel, and never in the log.
func _hidden() -> void:
	var state := _state()
	_check("nothing known", state.label("OBJ_8"), CardReading.UNKNOWN)
	state.frame = {"revealed": {"OBJ_8": _card(8, "test.twin", ["LAND"], ["Forest"], [])}}
	_check("shown to me", state.label("OBJ_8"), "Twin Meadow")
	_check("not to the log", state.spoken("OBJ_8"), CardReading.UNKNOWN)
	var secret := _card(9, "test.herald", ["CREATURE"], [], [])
	secret.status.faceDown = true
	_check("face down", _state({"battlefield": [secret]}).label("OBJ_9"), "A face-down card")

## The engine lists the top card of a graveyard first, and the newest exiled card last.
func _piles() -> void:
	_check("graveyard", TableView.top_of([{"objectId": "OBJ_3"}, {"objectId": "OBJ_1"}]).objectId, "OBJ_3")
	_check("exile", TableView.newest_of([{"objectId": "OBJ_1"}, {"objectId": "OBJ_3"}]).objectId, "OBJ_3")
	_check("empty", TableView.top_of([]), {})

func _words() -> void:
	_check("legal", UiWords.verdict({"legal": true}), "")
	_check("timing", UiWords.verdict({"legal": false, "failures": [{"kind": "TIMING", "required": "OWN_TURN"}], "redacted": true}), "Only on your turn. Something hidden also affects this.")
	_check("lands", UiWords.verdict({"legal": false, "failures": [{"kind": "LAND_PLAYS_EXHAUSTED"}]}), "You have already played your lands this turn.")
	_check("new kind", UiWords.verdict({"legal": false, "failures": [{"kind": "SOMETHING"}]}), "This isn't available now.")
	_check("invalid", UiWords.verdict({"legal": false, "failures": [], "invalidChoice": true}), "That choice isn't allowed.")
	_check("cost", UiWords.cost_text("{1}, TAP_SOURCE"), "{1}, {T}")

## REQ-API-002. An option that stands for a card is shown as one.
func _card_options() -> void:
	_check("card option", CardReading.card_option("3. Test Herald [test.herald] (companion)"), {"name": "Test Herald", "id": "test.herald", "about": "Companion"})
	_check("plain option", CardReading.card_option("Decline"), {})

func _chance() -> void:
	var name := func(id: String) -> String: return {"PLAYER_1": "First", "PLAYER_2": "Second"}.get(id, "")
	_check("die", Narrator._result({"type": "DieRolledEvent", "playerId": "PLAYER_1", "sides": 20, "natural": 12, "result": 14}, name), "First rolls 12 on a 20-sided die, which counts as 14.")
	_check("coin", Narrator._result({"type": "CoinFlippedEvent", "playerId": "PLAYER_2", "heads": true, "won": false}, name), "Second flips a coin: heads, and loses the flip.")
	_check("vote for a player", Narrator._result({"type": "VoteCastEvent", "playerId": "PLAYER_1", "targetId": "PLAYER_2", "label": null}, name), "First votes for Second.")
	_check("vote for a word", Narrator._result({"type": "VoteCastEvent", "playerId": "PLAYER_2", "targetId": null, "label": "MERCY"}, name), "Second votes for mercy.")

## Saved settings from before the new stops load with them off.
func _settings() -> void:
	var save := SaveFile.new()
	save._read_settings({"stop_end_step": true})
	_check("new settings", [save.settings.order_graveyard, save.settings.stop_own_spell, save.settings.stop_end_step], [false, false, true])

## REQ-ING-008, REQ-CORE-004. The lines that the engine did not read, word for word, and never of a
## face-down card.
func _gaps() -> void:
	var line := "[b]Draw[/b] {G}\nand a second line"
	var gap := {"status": "PARTIAL", "knownGaps": [], "faults": [], "residue": [{"line": 0, "text": line, "tokens": [{"text": "Draw"}]}, {"line": 0, "text": line}, {"tokens": [{"text": "old"}, {"value": 2}]}, 7]}
	_check("unread lines", UiWords.gap_lines(gap), PackedStringArray(["Some of this card does not work yet.", "Not read: “%s”" % line, "Not understood: “old 2”"]))
	# The engine's own wording of a printed line is left out, everything else stays.
	var repeated := gap.merged({"knownGaps": ["f0a1: This creature's second line.", "No token art"]}, true)
	_check("a repeated line", UiWords.gap_lines(repeated).slice(0, 3), PackedStringArray(["Some of this card does not work yet.", "Known gap: No token art", "Not read: “%s”" % line]))
	_check("an ability that was read", UiWords.gap_lines(gap.merged({"knownGaps": ["f0a0: Draw", "f0a2: unsupported operations"]}, true))[1], "One ability needs something that the engine cannot do yet.")
	_check("a line without its text", UiWords.gap_lines(repeated.merged({"residue": []}, true)), PackedStringArray(["Some of this card does not work yet.", "Known gap: This creature's second line.", "Known gap: No token art"]))
	var label := UiKit.gap_list(UiWords.gap_lines(gap)).get_child(1) as Label
	_check("no markup", label.text, "Not read: “%s”" % line)
	label.get_parent().free()
	var state := _state()
	state.gaps = {"test.herald": gap}
	var card := _herald(5)
	_check("an open card", state.unread(card).size(), 3)
	_check("a fully read card", state.unread(_card(6, "test.twin", ["LAND"], [], [])).size(), 0)
	card.status.faceDown = true
	_check("a face-down card", state.unread(card).size(), 0)
	_check("a hidden card", state.unread({"cardId": "CARD_9"}).size(), 0)

## REQ-NFR-003.
func _counts() -> void:
	var now := UiTypes.ImportProgress.new()
	now.unit = "cards"
	now.done = 12345
	_check("cards without a total", UiWords.import_count(now), "12,345 cards")
	now.total = 36668
	_check("cards", UiWords.import_count(now), "12,345 of 36,668 cards")
	now.unit = "bytes"
	now.done = 1572864
	now.total = 41943040
	_check("bytes", UiWords.import_count(now), "1.5 of 40.0 MB")
	now.unit = ""
	_check("nothing counted", UiWords.import_count(now), "")
	_check("small numbers", UiWords.grouped(999), "999")
	_check("large numbers", UiWords.grouped(1234567), "1,234,567")

func _pay() -> void:
	var sent: Array = []
	var ctx := UiSamples.context(func(a: Variant) -> void: sent.append(a))
	var answer := {"payCosts": {"auto_pay": true, "methods": [], "mana_abilities": [[5, "a0"]]}}
	ctx.preview = {"answer": answer, "sources": ["OBJ_5"]}
	var panel := ChoicePanel.create(UiSamples.request("PAY_MANA_AND_COSTS"), ctx)
	root.add_child(panel)
	_check("lands of the preview", panel.halos().OBJ_5, "target")
	_check("nothing is sent by itself", sent, [])
	for b in UiKit.buttons(panel): if (b as Button).text == "Tap these lands and pay": b.pressed.emit()
	_check("preview", sent, [answer])
	panel.dispose()
