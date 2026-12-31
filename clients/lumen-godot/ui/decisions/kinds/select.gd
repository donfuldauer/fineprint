# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ObjectChoice
## Cards from a zone, or permanents. Some choices ask for a total power instead of a count.

## { minimum, powers: { id: power } }, or empty. Null for a rule that makes no sense.
var _rule: Variant = {}

func _layout() -> String:
	var ids: Array = payload.candidates
	return "dock" if ids and ctx.on_table.is_valid() and ids.all(func(id: int) -> bool: return ctx.on_table.call(object_key(id))) else "wide"

func _build() -> void:
	var noun := "permanent" if layout == "dock" else "card"
	title(span(low, high, noun))
	origin()
	var options: Variant = q.get("options")
	_rule = _power_rule(options.get("validator") if options is Dictionary else null)
	if _rule == null:
		_updates.append(func() -> void: fail("Invalid power requirements."))
		return
	if _rule:
		title("Choose creatures")
		note("Their total power must be at least %d." % _rule.minimum)
	var rule := "514.1" if ctx.step == "CLEANUP" and ctx.mine else str((q.get("reason", {}) as Dictionary).get("cr", ""))
	var why := PackedStringArray() if _rule else UiWords.purpose(rule, span(low, high, noun), ctx.about.get("text", "") if layout == "wide" else "", payload.candidates.size() == 1)
	if why:
		title(why[0])
		if why[1]: note(why[1])
	var searching: bool = "701.23a" in rule and not _rule
	sel = Selection.new(_offered() if searching else payload.candidates, low, high)
	if payload.candidates: objects("Cards", (func(id: int) -> String: return "Power %d" % _rule.powers[id]) if _rule else _copies if searching else Callable())
	else: note("There is nothing to choose from.")
	if ctx.beside and layout == "wide":
		var words := UiKit.label("You also see", &"H3", true)
		words.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
		body.add_child(words)
		var named := names(ctx.beside)
		_others = card_box("You also see")
		_others.modulate = Color(0.68, 0.66, 0.7)
		for key: String in ctx.beside: _others.add_child(card(option(named[key], Callable(), key), true))
	if layout == "dock": foldable(payload.candidates.size())

var _others: Container
## How many equal cards stand behind a shown one, by its id.
var _alike := {}
func _copies(id: int) -> String: return "%d copies" % _alike[id] if _alike[id] > 1 else ""

## Copies of one card in a library are the same choice, so only as many are shown as can be taken.
func _offered() -> Array:
	var copies := {}
	for id: int in payload.candidates:
		var face := face_of(object_key(id))
		copies.get_or_add(face.id if face else object_key(id), []).append(id)
	var out := []
	for ids: Array in copies.values():
		for id: int in ids: _alike[id] = ids.size()
		out.append_array(ids.slice(0, maxi(1, high)))
	out.sort_custom(func(a: int, b: int) -> bool:
		var by := str(ctx.label.call(object_key(a))).naturalnocasecmp_to(str(ctx.label.call(object_key(b))))
		return by < 0 or (by == 0 and a < b))
	return out

func _fit() -> void:
	super()
	if _others == null: return
	for node: PickCard in _others.get_children(): node.set_width(clampf(get_viewport_rect().size.y * 0.13, 62.0, 110.0))

## A malformed requirement must not turn into an ordinary choice by count.
func _power_rule(validator: Variant) -> Variant:
	if not validator is Dictionary or not validator.get("rule") is Dictionary or "totalPower" not in validator.rule: return {}
	var rule: Variant = validator.rule.totalPower
	var ids: Array = payload.candidates
	if not rule is Dictionary or not rule.get("minimum") is int or not rule.get("powers") is Array or rule.powers.size() != ids.size(): return null
	var powers := {}
	for i in ids.size():
		var pair: Variant = rule.powers[i]
		if not pair is Array or pair.size() != 2 or not pair[0] is int or not pair[1] is int or pair[0] != ids[i] or (i > 0 and ids[i - 1] >= ids[i]): return null
		powers[ids[i]] = pair[1]
	return {"minimum": rule.minimum, "powers": powers}

func _main() -> Dictionary:
	if _rule == null: return {}
	var hint := "%d of %d" % [sel.chosen.size(), high] if high > 1 else ""
	if _rule: hint = "Total power %d of %d" % [sel.values().reduce(func(sum: int, id: int) -> int: return sum + _rule.powers[id], 0), _rule.minimum]
	if not sel.complete(): return {"text": "Choose a card" if low == 1 and high == 1 else "Choose %d more" % sel.missing(), "hint": hint, "ready": false}
	return {"text": "Confirm" if sel.chosen else "Choose none", "hint": hint, "ready": true}

func _submit() -> void:
	var answer := {"submitObjectSelection": {"objects": sel.values()}}
	if not _rule: return submit(answer)
	# The engine decides. The displayed total alone never authorizes the choice.
	_ask(ctx.legal, answer, _answered.bind(answer))

func _answered(report: Dictionary, answer: Dictionary) -> void:
	if report.get("legal") == true: submit(answer)
	else: fail(refusal(report, "Total power must be at least %d." % _rule.minimum))
