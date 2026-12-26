# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name UiWords
extends RefCounted
## Plain-language help and names for steps. The wording is Lumen's own, not rules text.

const KEYWORDS: Dictionary[String, Array] = {
	"FLYING": ["Flying", "Only creatures with flying or reach can block it."],
	"REACH": ["Reach", "Can block creatures with flying."],
	"VIGILANCE": ["Vigilance", "Attacks without tapping, so it can still block next turn."],
	"TRAMPLE": ["Trample", "Damage beyond what its blockers need carries over to the player."],
	"LIFELINK": ["Lifelink", "Damage it deals also heals its controller by the same amount."],
	"DEATHTOUCH": ["Deathtouch", "Any damage it deals to a creature is enough to destroy it."],
	"FIRST_STRIKE": ["First strike", "Deals its combat damage before creatures without it."],
	"DOUBLE_STRIKE": ["Double strike", "Deals combat damage twice: first early, then with everyone else."],
	"HASTE": ["Haste", "Can attack and tap on the turn it arrives."],
	"INDESTRUCTIBLE": ["Indestructible", "Damage and “destroy” effects do not remove it. Exile still does."],
	"HEXPROOF": ["Hexproof", "Opponents cannot target it with spells or abilities."],
	"DEFENDER": ["Defender", "Cannot attack, but blocks as usual."],
	"MENACE": ["Menace", "Must be blocked by two or more creatures, or not at all."],
	"FLASH": ["Flash", "Can be cast whenever you could cast an instant."],
	"WARD": ["Ward", "Opponents pay extra to target it, or their spell is countered."],
}
## Five beats of a turn. Each lists the engine step or phase ids that belong to it.
const PHASES: Array[Dictionary] = [
	{"name": "Beginning", "icon": "sun", "steps": ["UNTAP", "UPKEEP", "DRAW"]},
	{"name": "Main phase", "icon": "diamond", "steps": ["PRECOMBAT_MAIN"]},
	{"name": "Combat", "icon": "swords", "steps": ["BEGINNING_OF_COMBAT", "DECLARE_ATTACKERS", "DECLARE_BLOCKERS", "COMBAT_DAMAGE", "END_OF_COMBAT"]},
	{"name": "Second main", "icon": "diamond", "steps": ["POSTCOMBAT_MAIN"]},
	{"name": "End", "icon": "moon", "steps": ["END", "CLEANUP"]},
]
const STEP_NAMES: Dictionary[String, String] = {
	"UNTAP": "Untap", "UPKEEP": "Upkeep", "DRAW": "Draw", "PRECOMBAT_MAIN": "Main phase", "MAIN": "Main phase",
	"BEGINNING_OF_COMBAT": "Combat begins", "DECLARE_ATTACKERS": "Attackers", "DECLARE_BLOCKERS": "Blockers",
	"FIRST_STRIKE_DAMAGE": "First strike", "COMBAT_DAMAGE": "Damage", "END_OF_COMBAT": "Combat ends",
	"POSTCOMBAT_MAIN": "Second main", "END": "End step", "CLEANUP": "Cleanup",
}
const NEXT: Dictionary[String, String] = {
	"UPKEEP": "To draw", "DRAW": "To main phase", "PRECOMBAT_MAIN": "To combat", "BEGINNING_OF_COMBAT": "To attackers",
	"DECLARE_ATTACKERS": "To blockers", "DECLARE_BLOCKERS": "To damage", "FIRST_STRIKE_DAMAGE": "To damage",
	"COMBAT_DAMAGE": "End combat", "END_OF_COMBAT": "To second main", "POSTCOMBAT_MAIN": "To end step", "END": "End turn",
}

## Keywords that a face prints. Reads whole words at the start of a clause only.
static func keywords_of(face: CardFace) -> PackedStringArray:
	var out := PackedStringArray()
	var text := face.text.to_lower()
	for id in KEYWORDS:
		if RegEx.create_from_string("(^|[\\n,.;] ?)" + KEYWORDS[id][0].to_lower() + "\\b").search(text): out.append(id)
	return out

static func step_name(step: String) -> String:
	if step in STEP_NAMES: return STEP_NAMES[step]
	return step.left(1) + step.substr(1).to_lower().replace("_", " ") if step else "Setting up"

static func phase_index(step: String) -> int:
	if step in ["FIRST_STRIKE_DAMAGE", "COMBAT"]: return 2
	return PHASES.find_custom(func(p: Dictionary) -> bool: return step in p.steps)

## What passing with an empty stack leads to when everyone else passes too: label and hint.
static func pass_label(step: String, mine: bool) -> PackedStringArray:
	if not mine: return ["Pass", "No response"]
	return [NEXT.get(step, "Pass"), "Pass priority"]
