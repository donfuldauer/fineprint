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
	title(span(low, high, "card"))
	origin()
	var options: Variant = q.get("options")
	_rule = _power_rule(options.get("validator") if options is Dictionary else null)
	if _rule == null:
		_updates.append(func() -> void: fail("Invalid power requirements."))
		return
	if _rule:
		title("Choose creatures")
		note("Their total power must be at least %d." % _rule.minimum)
	if ctx.step == "CLEANUP" and ctx.mine:
		title("Discard " + span(low, high, "card").to_lower().trim_prefix("choose "))
		note("Your turn ends with at most as many cards as your hand can hold.")
	sel = Selection.new(payload.candidates, low, high)
	if payload.candidates: objects("Cards", (func(id: int) -> String: return "Power %d" % _rule.powers[id]) if _rule else Callable())
	else: note("There is nothing to choose from.")
	if layout == "dock": foldable(payload.candidates.size())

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
