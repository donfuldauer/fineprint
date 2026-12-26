# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ObjectChoice
## Keeps the opening hand, puts cards of it on the bottom, or draws a new one.

func _layout() -> String: return "wide"

func _build() -> void:
	title("Your opening hand")
	var hand: Array = payload.hand
	var down: int = payload.toBottom
	var again: bool = ctx.can_mulligan or advice.get("canMulligan", false)
	note("Choose %s to put on the bottom of your library, in order." % UiKit.plural(down, "card") if down else "Keep these cards, or shuffle them away and draw again." if again else "These are your cards.")
	if payload.get("mulligansTaken", 0) > 0: note(UiKit.plural(payload.mulligansTaken, "mulligan") + " taken")
	sel = Selection.new(hand, down, down)
	numbered = true
	if down: objects("Your hand")
	else:
		# Nothing to choose here, so the cards are pictures and not buttons.
		var named := names(keys_of(hand))
		_box = card_box("Your hand")
		for key in keys_of(hand): _box.add_child(card(option(named[key], Callable(), key), true))
	if again: extra("Mulligan", func() -> void:
		UiKit.sfx("card.shuffle")
		submit("takeMulligan"))

func _main() -> Dictionary:
	var down: int = payload.toBottom
	return {"text": "Keep hand" if sel.complete() else "Choose %d more" % sel.missing(), "hint": "%d to the bottom" % down if down else UiKit.plural(payload.hand.size(), "card"), "ready": sel.complete()}
func _submit() -> void: submit({"keepHand": {"bottom": sel.values()}})
