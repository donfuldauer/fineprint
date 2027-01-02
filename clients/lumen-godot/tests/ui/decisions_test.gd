# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends SceneTree
## Builds every kind of choice, works it like a player and checks the answers that the engine gets.
## Run: godot --headless --path . --script res://tests/ui/decisions_test.gd

const FOE := {"player": 2}
var _passed := 0
var _failed := 0

class Trial:
	var d: ChoicePanel
	var sent: Array = []
	func press(label: String, nth := 0) -> void:
		var all := UiKit.buttons(d).filter(func(b: BaseButton) -> bool: return label in (b.accessibility_name if b.accessibility_name else (b as Button).text) and not b.disabled)
		if all.size() <= nth: return printerr("FAIL no button " + label + " in " + d.kind)
		(all[nth] as BaseButton).pressed.emit()
	func main() -> void: if not (d.part("Primary") as BaseButton).disabled: d.confirm()
	func label() -> String: return (d.part("Primary") as PrimaryButton).title

func _initialize() -> void:
	UiKit.still = true
	_run.call_deferred()

func _run() -> void:
	_priority()
	_casting()
	_targets()
	_pay()
	_combat()
	_order()
	_short()
	await _objects()
	await _frame()
	print("%s (%d checks)" % ["FAILED %d" % _failed if _failed else "ALL PASS", _passed + _failed])
	quit(1 if _failed else 0)

func _check(name: String, got: Variant, want: Variant) -> void:
	if var_to_str(got) == var_to_str(want):
		_passed += 1
		return
	_failed += 1
	printerr("FAIL %s: got %s want %s" % [name, var_to_str(got), var_to_str(want)])

func _make(kind: String, change := {}) -> Trial:
	var t := Trial.new()
	var ctx: Dictionary = change.get("ctx", (UiSamples.data.samples[kind] as Dictionary).get("ctx", {}))
	return _show(t, UiSamples.request(kind, change), ctx)

func _show(t: Trial, request: Dictionary, ctx := {}) -> Trial:
	t.d = ChoicePanel.create(request, UiSamples.context(func(a: Variant) -> void: t.sent.append(a), ctx), {})
	root.add_child(t.d)
	if t.d.layout == "dock": t.d.size = Vector2(288, 400)
	return t

func _variant(name: String) -> Dictionary: return UiSamples.data.variants[name]
func _o(n: int) -> String: return "OBJ_%d" % n

func _priority() -> void:
	var t := _make("PRIORITY_ACTION")
	_check("priority label", t.label(), "To combat")
	_check("priority confirm", t.d.confirm(), true)
	_check("priority pass", t.sent, ["passPriority"])
	t = _make("PRIORITY_ACTION")
	_check("priority pick", t.d.pick(_o(5)), true)
	_check("priority land", t.sent, [{"playLand": {"object": 5, "face_index": 0}}])
	t = _make("PRIORITY_ACTION")
	t.d.pick(_o(9))
	_check("priority ambiguous waits", t.sent, [])
	_check("priority no pass while choosing", t.d.confirm(), false)
	t.press("Sunfield", 1)
	_check("priority second ability", t.sent, [{"activate": {"object": 9, "ability_id": "a1"}}])
	t = _make("PRIORITY_ACTION", {"ctx": {"stack": 1}})
	_check("priority resolve", t.label(), "Resolve")
	_check("priority foreign", t.d.pick(_o(23)), false)
	_check("priority halos", t.d.halos()["OBJ_7"], "playable")
	t = _make("PRIORITY_ACTION", {"payload": {"canPass": false, "canProposeShortcut": false, "actions": [{"specialAction": {"kind": "TURN_FACE_UP", "object": 2}}]}})
	_check("priority cannot pass", t.d.confirm(), false)
	t.press("Turn face up")
	_check("priority special", t.sent, [{"specialAction": {"kind": "TURN_FACE_UP", "object": 2}}])
	t = _make("PRIORITY_ACTION", {"payload": {"canPass": true, "canProposeShortcut": false, "actions": [{"specialAction": {"kind": "PLAY_FROM_OUTSIDE", "object": 990}}]}})
	t.press("Play a card from outside the game")
	_check("priority outside", t.sent, [{"specialAction": {"kind": "PLAY_FROM_OUTSIDE", "object": 990}}])

func _casting() -> void:
	var t := _make("CHOOSE_MODES")
	_check("modes incomplete", t.d.confirm(), false)
	t.press("Draw a card")
	t.press("Create two")
	t.main()
	_check("modes ordered", t.sent, [{"selectModes": {"modes": [2, 0]}}])
	t = _make("CHOOSE_MODES", _variant("CHOOSE_MODES:repeat"))
	for label: String in ["Create a", "Create a", "gain 2", "Undo", "gain 2", "Undo", "Create a"]: t.press(label)
	t.main()
	_check("modes repeat", t.sent, [{"selectModes": {"modes": [0, 0]}}])
	t = _make("CHOOSE_COSTS_AND_X")
	for label: String in ["More: Value of X", "More: Value of X", "Boost", "Symbol 1: U"]: t.press(label)
	t.main()
	_check("costs", t.sent, [{"configureCosts": {"alternative": null, "additional": [0], "x": 2, "symbol_options": [1], "harmonize": null}}])
	t = _make("CHOOSE_COSTS_AND_X", {"payload": {"alternativeCosts": ["Free"], "additionalCosts": [], "xRange": null, "symbolSlots": [], "harmonizeCandidates": [2, 3]}})
	t.press("Free")
	t.press("Bramblehide Cub")
	t.main()
	_check("costs alternative and help", t.sent, [{"configureCosts": {"alternative": 0, "additional": [], "x": null, "symbol_options": [], "harmonize": 3}}])
	t = _make("CHOOSE_COSTS_AND_X")
	_type(t, "99")
	_check("costs out of range", t.d.confirm(), false)
	# REQ-CAST-001: the panel starts from the engine's default answer, and all of it can be changed.
	var own := {"configureCosts": {"alternative": 1, "additional": [1], "x": 3, "symbol_options": [0, 1], "harmonize": 3}}
	var asked := UiSamples.request("CHOOSE_COSTS_AND_X", {"payload": {"alternativeCosts": ["Free", "Trade"], "additionalCosts": ["Boost", "Echo"],
		"xRange": [1, 6], "symbolSlots": [["R", "U"], ["W", "B"]], "harmonizeCandidates": [2, 3]}})
	asked.defaultOnTimeout = own
	t = _show(Trial.new(), asked)
	t.main()
	_check("costs default", t.sent, [own])
	_check("costs default marks", _all(t, "OptionRow").filter(func(r: OptionRow) -> bool: return r.button_pressed).map(func(r: OptionRow) -> String: return r.accessibility_name), ["Trade", "Echo", "Bramblehide Cub"])
	_check("costs default values", [(_all(t, "Stepper")[0] as Stepper).value, (_all(t, "HSlider")[0] as HSlider).value], [3, 2.0])
	_check("costs default halos", t.d.halos(), {"OBJ_2": "target", "OBJ_3": "selected", "OBJ_31": "source"})
	_check("costs default symbols", _all(t, "Segments").map(func(s: Segments) -> Variant: return s.value), [0, 1])
	asked.defaultOnTimeout = "passPriority"
	t = _show(Trial.new(), asked)
	t.main()
	_check("costs default of another form", t.sent, [{"configureCosts": {"alternative": null, "additional": [], "x": 1, "symbol_options": [0, 0], "harmonize": null}}])
	asked.defaultOnTimeout = own
	t = _show(Trial.new(), asked)
	for label: String in ["Free", "Echo", "None", "Less: Value of X", "Symbol 2: W"]: t.press(label)
	t.main()
	_check("costs default changed", t.sent, [{"configureCosts": {"alternative": 0, "additional": [], "x": 2, "symbol_options": [0, 0], "harmonize": null}}])
	t = _make("DIVIDE_VALUE")
	_check("divide incomplete", t.d.confirm(), false)
	t.d.pick("PLAYER_2")
	t.d.pick("PLAYER_2")
	t.press("More: Vesper")
	_check("divide badges", t.d.badges()["PLAYER_2"], 2)
	t.main()
	_check("divide", t.sent, [{"submitDivision": {"assignments": [[{"object": 21}, 1], [{"object": 22}, 2], [FOE, 2]]}}])
	t = _make("DIVIDE_VALUE", {"payload": {"total": 3, "recipients": [[FOE, 1]]}})
	t.main()
	_check("divide single", t.sent, [{"submitDivision": {"assignments": [[FOE, 3]]}}])

func _all(t: Trial, type: String) -> Array: return t.d.find_children("*", type, true, false)

func _type(t: Trial, text: String) -> void:
	var edit := t.d.find_children("*", "LineEdit", true, false)[0] as LineEdit
	edit.text = text
	edit.text_changed.emit(text)

func _targets() -> void:
	var t := _make("CHOOSE_TARGETS")
	_check("targets incomplete", t.d.confirm(), false)
	_check("targets pick player", t.d.pick("PLAYER_2"), true)
	_check("targets halo", t.d.halos()["PLAYER_2"], "selected")
	_check("targets source halo", t.d.halos()["OBJ_31"], "source")
	_check("targets link", Array(t.d.links()), [{"from": "OBJ_31", "to": "PLAYER_2", "style": "target"}] as Array[Dictionary])
	t.d.pick(_o(22))
	_check("targets switches", t.d.halos()["PLAYER_2"], "target")
	t.main()
	_check("targets answer", t.sent, [{"selectTargets": {"targets": [[{"object": 22}]]}}])
	# A part of a spell without a target this time is not shown.
	t = _make("CHOOSE_TARGETS", {"payload": {"slots": [{"min": 0, "max": 0, "legal": [], "current": []}, {"min": 1, "max": 1, "legal": [{"object": 21}, {"object": 22}], "current": []}], "mayKeepIllegal": false}})
	_check("one part asks", [t.label(), _all(t, "OptionRow").size(), t.d.badges()], ["Choose a target", 2, {}])
	t.d.pick("OBJ_22")
	t.main()
	_check("the other part stays empty", t.sent, [{"selectTargets": {"targets": [[], [{"object": 22}]]}}])
	t = _make("CHOOSE_TARGETS", {"payload": {"slots": [{"min": 1, "max": 1, "legal": [{"object": 21}, {"object": 22}], "current": []}, {"min": 0, "max": 2, "legal": [{"object": 21}, {"object": 22}, FOE], "current": []}], "mayKeepIllegal": false}})
	for key in ["OBJ_21", "OBJ_22", "PLAYER_2"]: t.d.pick(key)
	_check("targets badges", t.d.badges(), {"OBJ_21": 1, "OBJ_22": 2, "PLAYER_2": 3})
	t.d.pick(_o(22))
	t.main()
	_check("targets slots and undo", t.sent, [{"selectTargets": {"targets": [[{"object": 21}], [FOE]]}}])
	t = _make("CHOOSE_TARGETS", {"payload": {"slots": [{"min": 1, "max": 1, "legal": [{"object": 21}], "current": [{"object": 22}]}], "mayKeepIllegal": true}})
	t.main()
	_check("targets keeps current", t.sent, [{"selectTargets": {"targets": [[{"object": 22}]]}}])
	# REQ-NET-003. One graveyard per slot, with undo to switch groups.
	t = _make("CHOOSE_TARGETS", {"payload": {"slots": [{"min": 0, "max": 2, "legal": [{"object": 21}, {"object": 22}, {"object": 23}], "groups": [[{"object": 21}, {"object": 23}], [{"object": 22}]], "current": []}], "mayKeepIllegal": false}})
	t.d.pick(_o(21))
	_check("other graveyard disabled", t.d.halos().has(_o(22)), false)
	_check("mixed selection ignored", t.d.pick(_o(22)), false)
	t.d.pick(_o(21))
	_check("undo restores other graveyard", t.d.halos().has(_o(22)), true)
	t.d.pick(_o(22))
	t.main()
	_check("one graveyard", t.sent, [{"selectTargets": {"targets": [[{"object": 22}]]}}])
	t = _make("CHOOSE_TARGETS", {"payload": {"slots": [{"min": 2, "max": 2, "legal": [{"object": 21}, {"object": 22}, {"object": 23}], "distinctGroups": true, "groups": [[{"object": 21}, {"object": 23}], [{"object": 22}]], "current": []}], "mayKeepIllegal": false}})
	t.d.pick(_o(21))
	_check("same opponent disabled", t.d.halos().has(_o(23)), false)
	_check("one per opponent", t.d.pick(_o(23)), false)
	t.d.pick(_o(22))
	t.main()
	_check("two opponents", t.sent, [{"selectTargets": {"targets": [[{"object": 21}, {"object": 22}]]}}])
	# REQ-NET-003. A changed anchor invalidates the second selection.
	for relation in ["OWNED_BY", "CONTROLLED_BY"]:
		t = _make("CHOOSE_TARGETS", {"payload": {"slots": [
			{"min": 1, "max": 1, "legal": [{"player": 1}, FOE], "current": []},
			{"min": 1, "max": 1, "legal": [{"object": 21}, {"object": 22}], "previous": relation,
				"groups": [[{"player": 1}, {"object": 21}], [FOE, {"object": 22}]], "current": []}
		], "mayKeepIllegal": false}})
		_check("choose a player first", t.d.pick(_o(21)), false)
		t.d.pick("PLAYER_1")
		_check("unrelated target disabled", t.d.pick(_o(22)), false)
		t.d.pick(_o(21))
		t.d.pick("PLAYER_2")
		_check("switch clears dependent choice", t.d.confirm(), false)
		t.d.pick(_o(22))
		t.main()
		_check("linked choices", t.sent, [{"selectTargets": {"targets": [[FOE], [{"object": 22}]]}}])
	# REQ-CAST-001. Negative contributions can make the set legal.
	t = _make("CHOOSE_TARGETS", {"payload": {"slots": [
		{"min": 0, "max": 2, "legal": [{"object": 21}, {"object": 22}], "current": [],
			"total": {"metric": "POWER", "max": 3, "values": [
				{"target": {"object": 21}, "value": 5}, {"target": {"object": 22}, "value": -2}
			]}}
	], "mayKeepIllegal": false}})
	t.d.pick(_o(21))
	_check("over the total", t.d.confirm(), false)
	t.d.pick(_o(22))
	t.main()
	_check("negative power", t.sent, [{"selectTargets": {"targets": [[{"object": 21}, {"object": 22}]]}}])
	t = _make("CHOOSE_TARGETS", {"payload": {"slots": [
		{"min": 2, "max": 2, "legal": [{"object": 21}, {"object": 22}, {"object": 23}],
		"group": "SHARED_CREATURE_TYPE", "groups": [[{"object": 21}, {"object": 22}], [{"object": 22}, {"object": 23}]], "current": []}
	], "mayKeepIllegal": false}})
	t.d.pick(_o(21))
	_check("no common subtype", t.d.pick(_o(23)), false)
	t.d.pick(_o(22))
	t.main()
	_check("shared subtype", t.sent, [{"selectTargets": {"targets": [[{"object": 21}, {"object": 22}]]}}])
	t = _make("CHOOSE_TARGETS", {"payload": {"slots": [{"min": 1, "max": 1, "legal": [{"object": 9007199254740993}], "current": []}], "mayKeepIllegal": false}})
	t.d.pick("OBJ_9007199254740993")
	t.main()
	_check("targets beyond 2^53", t.sent, [{"selectTargets": {"targets": [[{"object": 9007199254740993}]]}}])

func _pay() -> void:
	var t := _make("PAY_MANA_AND_COSTS")
	t.main()
	_check("pay auto", t.sent, [{"payCosts": {"auto_pay": true, "methods": [], "mana_abilities": []}}])
	t = _make("PAY_MANA_AND_COSTS")
	t.d.pick(_o(9))
	t.d.pick(_o(5))
	_check("pay order", t.d.badges(), {"OBJ_9": 1, "OBJ_5": 2})
	t.main()
	_check("pay manual", t.sent, [{"payCosts": {"auto_pay": false, "methods": [], "mana_abilities": [[9, "a0"], [5, "a0"]]}}])
	var full := {"payload": {"lockedTotal": "{2}, TAP_SOURCE", "methods": [["Tap a creature", [2, 3]]], "manaAbilities": [[5, "x"], [5, "y"]], "autoPay": false, "optional": true, "cancellable": true}, "ctx": {}}
	t = _make("PAY_MANA_AND_COSTS", full)
	for n in [5, 5, 3]: t.d.pick(_o(n))
	t.main()
	_check("pay methods and second ability", t.sent, [{"payCosts": {"auto_pay": false, "methods": [[0, [3]]], "mana_abilities": [[5, "y"]]}}])
	t = _make("PAY_MANA_AND_COSTS", full)
	t.press("Decline")
	_check("pay decline", t.sent, ["declineOptionalPayment"])
	t = _make("PAY_MANA_AND_COSTS", full)
	t.press("Cancel")
	_check("pay cancel", t.sent, ["cancelAndRollback"])
	t = _make("PAY_MANA_AND_COSTS")
	t.press("Use mana pool")
	_check("pay from pool", t.sent, [{"payCosts": {"auto_pay": false, "methods": [], "mana_abilities": []}}])

func _combat() -> void:
	var t := _make("DECLARE_ATTACKERS")
	_check("attack none label", t.label(), "No attack")
	t.d.pick(_o(1))
	t.d.pick(_o(3))
	_check("attack label", t.label(), "Attack with 2")
	_check("attack halo", t.d.halos()["OBJ_1"], "attacking")
	t.main()
	_check("attack", t.sent, [{"submitAttackers": {"attacks": [[1, FOE], [3, FOE]]}}])
	t = _make("DECLARE_ATTACKERS")
	t.press("All attack")
	t.press("Hold back")
	t.main()
	_check("attack held", t.sent, [{"submitAttackers": {"attacks": []}}])
	t = _make("DECLARE_ATTACKERS", _variant("DECLARE_ATTACKERS:many"))
	for key in ["OBJ_1", "PLAYER_3", "OBJ_2"]: t.d.pick(key)
	t.press("Countess", 1)
	t.main()
	_check("attack split", t.sent, [{"submitAttackers": {"attacks": [[1, {"player": 3}], [2, FOE]]}}])
	t = _make("DECLARE_BLOCKERS")
	_check("block none", t.label(), "No blocks")
	t.d.pick(_o(2))
	_check("block candidate halo", t.d.halos()["OBJ_22"], "target")
	for n in [21, 22, 8]: t.d.pick(_o(n))
	t.press("Block Cathedral Gargoyle with Gilded")
	_check("block links", t.d.links().size(), 3)
	_check("block badges", t.d.badges(), {"OBJ_21": 1, "OBJ_2": 1, "OBJ_22": 2, "OBJ_8": 3, "OBJ_23": 3})
	t.main()
	_check("block", t.sent, [{"submitBlockers": {"blocks": [[2, [21]], [8, [22, 23]]]}}])
	t = _make("DECLARE_BLOCKERS")
	for n in [2, 21, 2, 22]: t.d.pick(_o(n))
	t.press("Undo")
	t.main()
	_check("block switch and undo", t.sent, [{"submitBlockers": {"blocks": [[2, [21]]]}}])
	t = _make("DECLARE_BLOCKERS")
	_check("block no pair", [t.d.pick(_o(2)), t.d.pick(_o(23)), t.d.links().size()], [true, true, 0])
	t.d.confirm()
	_check("block empty", t.sent, [{"submitBlockers": {"blocks": []}}])

func _key(control: Control, action: StringName) -> void:
	var event := InputEventAction.new()
	event.action = action
	event.pressed = true
	control.gui_input.emit(event)

func _order() -> void:
	var t := _make("ORDER_SIMULTANEOUS_TRIGGERS")
	# REQ-EVENT-002. The rows stand in resolving order, and the engine's last one resolves first.
	_check("untouched order is reversed", _places(t), ["Signal Thief", "Umbral Refractor", "Mossveil Caller"])
	t.press("Move up: Mossveil")
	t.main()
	_check("triggers", t.sent, [{"orderTriggers": {"order": [1, 0, 2]}}])
	t = _make("ORDER_SIMULTANEOUS_TRIGGERS")
	t.main()
	_check("confirming alone changes nothing", t.sent, [{"orderTriggers": {"order": [0, 1, 2]}}])
	t = _make("ORDER_SIMULTANEOUS_TRIGGERS")
	_key(t.d.find_children("*", "TriggerRow", true, false)[1], &"ui_up")
	t.main()
	_check("triggers by key", t.sent, [{"orderTriggers": {"order": [0, 2, 1]}}])
	t = _make("ORDER_CARDS")
	t.press("Move later: Verdant")
	t.press("Put Gilded Antlerking in: Bottom")
	t.main()
	_check("cards", t.sent, [{"submitOrdering": {"top": [7, 6, 5], "bottom": [8], "graveyard": []}}])
	t = _make("ORDER_CARDS", {"payload": {"cards": [6, 7], "destinations": ["Graveyard", "Top"]}})
	t.press("Put Verdant Surge in: Top")
	t.main()
	_check("cards to top", t.sent, [{"submitOrdering": {"top": [6], "bottom": [], "graveyard": [7]}}])

func _places(t: Trial) -> Array:
	var rows := t.d.find_children("*", "TriggerRow", true, false)
	_check("only the first row resolves first", rows.map(func(r: Node) -> bool: return (r.get_node(^"%First") as Control).visible), [true, false, false])
	return rows.map(func(r: Node) -> String: return (r as Control).accessibility_name.get_slice(":", 0))

func _short() -> void:
	var t := _make("CHOOSE_OPTIONAL_TRIGGER")
	t.main()
	_check("optional yes", t.sent, ["yes"])
	t = _make("CHOOSE_OPTIONAL_TRIGGER")
	t.press("No")
	_check("optional no", t.sent, ["no"])
	t = _make("CHOOSE_OPTIONAL_TRIGGER", {"options": {"enumerated": ["no"]}})
	t.main()
	_check("optional only no", t.sent, ["no"])
	t = _make("CHOOSE_REPLACEMENT_EFFECT")
	_check("replacement no confirm", t.d.confirm(), false)
	t.press("Return it")
	_check("replacement", t.sent, [{"selectReplacement": {"index": 1}}])
	t = _make("CHOOSE_PLAYER")
	t.d.pick("PLAYER_3")
	_check("player", t.sent, [{"submitPlayer": {"player": 3}}])
	t = _make("CHOOSE_OPTION_OR_VALUE")
	t.press("Red")
	_check("option", t.sent, [{"submitChoiceValue": {"value": {"text": "Red"}}}])
	t = _make("CHOOSE_OPTION_OR_VALUE", {"payload": {"optionType": "creature type", "allowed": ["Angel", "Kin001", "Kin002", "Scout"]}, "ctx": {"kinds": {"Kin002": "Bramblekin"}}})
	_check("kinds in the words of the cards", _all(t, "OptionRow").map(func(r: OptionRow) -> String: return r.accessibility_name), ["Angel", "Bramblekin", "Scout"])
	t.press("Bramblekin")
	_check("kind", t.sent, [{"submitChoiceValue": {"value": {"text": "Kin002"}}}])
	t = _make("CHOOSE_OPTION_OR_VALUE", {"min": 1, "max": 99, "payload": {"optionType": "NUMBER", "allowed": null}})
	t.press("More")
	t.main()
	_check("number", t.sent, [{"submitChoiceValue": {"value": {"number": 2}}}])
	t = _make("CHOOSE_OPTION_OR_VALUE", {"min": 0, "max": 9223372036854775807, "payload": {"optionType": "NUMBER", "allowed": null}})
	_type(t, "9007199254740993")
	t.main()
	_check("number beyond 2^53", t.sent, [{"submitChoiceValue": {"value": {"number": 9007199254740993}}}])
	t = _make("CHOOSE_CARD_NAME")
	_check("name empty", t.d.confirm(), false)
	_type(t, "Facet Golem")
	t.main()
	_check("name", t.sent, [{"submitCardName": {"name": "Facet Golem"}}])
	t = _make("SHORTCUT_RESPONSE")
	_check("shortcut choices", t.d.find_children("*", "OptionRow", true, false).size(), 2)
	t.press("Go to combat")
	_check("shortcut keeps positions", t.sent, [{"shorten": {"at_index": 3}}])
	t = _make("SHORTCUT_RESPONSE")
	t.main()
	_check("shortcut accept", t.sent, ["accept"])

func _objects() -> void:
	var t := _make("SELECT_OBJECTS_FROM_ZONE")
	t.d.pick(_o(8))
	t.press("Bramblehide")
	t.press("Ziggurat")
	_check("select limit", t.d.halos()["OBJ_42"], "target")
	t.main()
	_check("select", t.sent, [{"submitObjectSelection": {"objects": [8, 3]}}])
	var ok := [false]
	var power := _variant("SELECT_OBJECTS_FROM_ZONE:power").merged({"ctx": {"legal": func(_a: Variant) -> Dictionary: return {"legal": ok[0], "failures": [], "redacted": false, "invalidChoice": not ok[0]}}})
	t = _make("SELECT_OBJECTS_FROM_ZONE", power)
	t.d.pick(_o(8))
	t.d.pick(_o(2))
	t.main()
	await create_timer(0.2).timeout
	_check("power refused", t.sent, [])
	_check("power says why", (t.d.part("Alert") as Label).text, "Total power must be at least 5.")
	ok[0] = true
	t.main()
	await create_timer(0.2).timeout
	_check("power accepted", t.sent, [{"submitObjectSelection": {"objects": [8, 2]}}])
	t = _make("SELECT_OBJECTS_FROM_ZONE", power.merged({"options": {"validator": {"rule": {"totalPower": {"minimum": 1, "powers": [[2, 1]]}}}}}, true))
	_check("power malformed", [t.d.confirm(), t.d.pick(_o(2))], [false, false])
	_check("power malformed says so", (t.d.part("Alert") as Label).visible, true)
	t = _make("CHOOSE_UNTAP_SET", {"min": 0, "max": 3})
	t.d.pick(_o(9))
	t.main()
	_check("untap", t.sent, [{"submitSet": {"objects": [5, 2]}}])
	t = _make("MULLIGAN_DECISION")
	t.main()
	_check("keep", t.sent, [{"keepHand": {"bottom": []}}])
	t = _make("MULLIGAN_DECISION")
	t.press("Mulligan")
	_check("mulligan", t.sent, ["takeMulligan"])
	t = _make("MULLIGAN_DECISION", _variant("MULLIGAN_DECISION:bottom").merged({"ctx": {"canMulligan": false}}))
	_check("bottom incomplete", t.d.confirm(), false)
	t.d.pick(_o(8))
	t.d.pick(_o(5))
	_check("bottom badges", t.d.badges(), {"OBJ_8": 1, "OBJ_5": 2})
	t.main()
	_check("bottom", t.sent, [{"keepHand": {"bottom": [8, 5]}}])
	_check("no mulligan offered", UiKit.buttons(t.d).any(func(b: BaseButton) -> bool: return (b as Button).text == "Mulligan"), false)
	t = _make("PREGAME_ACTION")
	t.d.pick(_o(1))
	t.main()
	_check("pregame", t.sent, [{"submitPregame": {"objects": [1]}}])
	t = _make("PREGAME_ACTION")
	t.main()
	_check("pregame none", t.sent, [{"submitPregame": {"objects": []}}])

func _frame() -> void:
	var t := _make("CHOOSE_TARGETS")
	var n := [0]
	t.d.changed.connect(func() -> void: n[0] += 1)
	t.d.pick(_o(21))
	_check("changed fires", n[0] > 0, true)
	t.main()
	t.main()
	_check("no double send", t.sent.size(), 1)
	t.d.dispose()
	_check("dead after dispose", [t.d.pick(_o(22)), t.d.confirm()], [false, false])
	# JSON that went through a parser with floats only gives the same answers.
	var sent := []
	var float_request: Dictionary = JSON.parse_string(JSON.stringify(UiSamples.request("CHOOSE_PLAYER")))
	var d := ChoicePanel.create(float_request, UiSamples.context(sent.append))
	root.add_child(d)
	d.pick("PLAYER_2")
	_check("integers stay integers", sent, [{"submitPlayer": {"player": 2}}])
	_check("twenty kinds", ChoicePanel.KINDS.size(), 20)
	for kind in ChoicePanel.KINDS:
		t = _make(kind)
		await process_frame
		var bare := UiKit.buttons(t.d).filter(func(b: BaseButton) -> bool: return b.is_visible_in_tree() and b.accessibility_name == "" and (b as Button).text == "")
		bare.append_array(t.d.find_children("*", "LineEdit", true, false).filter(func(e: LineEdit) -> bool: return e.accessibility_name == ""))
		_check("labelled " + kind, bare.map(func(c: Control) -> String: return str(c.get_path())), [])
		_check("named " + kind, t.d.accessibility_name != "", true)
		if t.d.confirm() or t.sent: _check("json " + kind, JSON.parse_string(JSON.stringify(t.sent)) != null, true)
	# Text from cards never becomes markup.
	var line := UiKit.rich("[b]x[/b] {G} [img]res://icon.svg[/img]", &"RichHint")
	root.add_child(line)
	_check("no markup", line.get_parsed_text().begins_with("[b]x[/b] "), true)
