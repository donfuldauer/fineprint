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

const TIMINGS: Dictionary[String, String] = {
	"SORCERY_TIMING": "Only on your turn while nothing is waiting to resolve.",
	"OWN_TURN_STACK_EMPTY": "Only on your turn while nothing is waiting to resolve.",
	"OWN_TURN": "Only on your turn.", "OPPONENT_TURN": "Only on an opponent's turn.", "COMBAT": "Only during combat.",
}
const REASONS: Dictionary[String, String] = {
	"PROHIBITED": "An effect doesn't allow this.",
	"LAND_PLAYS_EXHAUSTED": "You have already played your lands this turn.",
	"FACE_UP": "This card can't be turned face up now.",
	"NO_SUCH_ACTION": "That isn't possible with this card now.",
	"NO_PERMISSION": "Nothing lets you play this from there.",
	"IS_LAND": "Lands are played, not cast.",
	"LIMIT_REACHED": "This has been used as often as it can be.",
	"SUMMONING_SICK": "This creature has to wait a turn.",
	"CONDITION_NOT_MET": "Its condition isn't met.",
}
const COSTS: Dictionary[String, String] = {"TAP_SOURCE": "{T}", "UNTAP_SOURCE": "untap this", "unpayable": "a cost that can't be paid"}
## How a card is cast, when not for its usual cost. Empty for the usual way.
const WAYS: Dictionary[String, String] = {
	"NORMAL": "", "ALTERNATIVE": "For another cost", "WITHOUT_PAYING": "Without paying its mana cost", "CASCADE": "Without paying its mana cost",
	"DISCOVER": "Without paying its mana cost", "SEARCH": "Without paying its mana cost", "ADVENTURE": "As an adventure", "OMEN": "As an omen",
	"WARPED": "From exile", "PLOT": "Plotted, without paying its mana cost", "MORPH": "Face down", "DISGUISE": "Face down",
}
const HAPPENING: Dictionary[String, String] = {
	"ZONE_CHANGE": "A card would move to another zone.", "DRAW": "A card would be drawn.", "DAMAGE": "Damage would be dealt.",
	"LIFE_CHANGE": "A life total would change.", "ADD_COUNTERS": "Counters would be added.", "REMOVE_COUNTERS": "Counters would be removed.",
	"TAP": "Something would become tapped.", "UNTAP": "Something would untap.", "CREATE_TOKEN": "A token would be created.",
	"TURN_BEGINS": "A turn would begin.", "PHASE_BEGINS": "A phase would begin.", "STEP_BEGINS": "A step would begin.",
	"ATTACH": "Something would become attached.", "UNATTACH": "Something would become unattached.", "BECOME_COPY": "Something would become a copy.",
	"TURN_FACE_UP": "A card would be turned face up.", "TURN_FACE_DOWN": "A card would be turned face down.",
}
const ISSUES: Dictionary[String, String] = {
	"INVALID_LEADER": "Leader", "COLOR_IDENTITY": "Color identity", "INVALID_FORMAT_CONFIG": "Rules preset", "INVALID_COUNT": "Number of copies",
	"MAIN_TOO_SMALL": "Smallest main deck", "MAIN_TOO_LARGE": "Largest main deck", "SIDEBOARD_TOO_LARGE": "Largest sideboard",
	"TOO_MANY_COPIES": "Copies per card", "BANNED": "Ban list", "NOT_LEGAL": "Allowed in this format", "BAN_LIST_UNAVAILABLE": "Ban list",
	"DIGITAL_ONLY_CARD": "Digital-only card", "UNKNOWN_CARD": "Card not in the card database", "UNSUPPORTED_CARD": "Rules support",
	"PARTIAL_CARD": "Rules support", "BELOW_MIN_SUPPORT": "Rules support",
}
## An unread text comes from a file that nobody checked.
const LONGEST_GAP := 1000
const ABLE := "One ability needs something that the engine cannot do yet."
const MEGABYTE := 1048576.0
static var _cost_word := RegEx.create_from_string("\\bunpayable\\b|\\b[A-Z]{2,}(_[A-Z]+)*\\b")

## Why the engine refuses an answer, in one line. Empty when it does not.
static func verdict(report: Dictionary) -> String:
	if report.get("legal") == true: return ""
	var said := PackedStringArray()
	for f: Variant in report.get("failures", []):
		var kind := str(f.get("kind")) if f is Dictionary else ""
		var line: String = TIMINGS.get(str(f.get("required")), "Not at this time.") if kind == "TIMING" else REASONS.get(kind, "This isn't available now.")
		if line not in said: said.append(line)
	if said.is_empty() and report.get("invalidChoice") == true: said.append("That choice isn't allowed.")
	if report.get("redacted") == true: said.append("Something hidden also affects this.")
	return " ".join(said)

## Several parts of a cost read as one line: symbols stay, engine words become plain ones.
static func cost_text(cost: String) -> String:
	var out := ""
	var at := 0
	for found in _cost_word.search_all(cost):
		var word := found.get_string()
		out += cost.substr(at, found.get_start() - at) + COSTS.get(word, word.to_lower().replace("_", " "))
		at = found.get_end()
	return out + cost.substr(at)

## What a choice of cards is for, by the rule behind it, as title and note. `n` is a count such as
## "Choose 2 cards". Empty when the rule tells nothing.
static func purpose(rule: String, n: String, about: String, one: bool) -> PackedStringArray:
	var number := RegEx.create_from_string("\\d{3}\\.\\d+[a-z]*").search(rule)
	var count := n.trim_prefix("Choose ")
	var goes := "If you choose it, it goes to the %s. Otherwise it stays on top%s." if one else "Cards you choose go to the %s. The rest stay on top%s."
	match number.get_string() if number else "":
		"704.5j": return ["Choose which one to keep", "The others go to the graveyard."]
		"401.4": return ["Put on the bottom?", goes % ["bottom of the library", ""]]
		"514.1": return ["Discard " + count, "Your turn ends with at most as many cards as your hand can hold."]
		"701.23a": return ["Search the library", "Choose " + count + "."]
		"701.9b": return ["Choose " + count + " to discard", ""]
		"701.21a": return ["Choose " + count + " to sacrifice", ""]
		"601.2h": return ["Choose " + count + " to pay the cost", ""]
	return ["Put into the graveyard?", goes % ["graveyard", " of the library"]] if RegEx.create_from_string("(?i)\\bsurveil\\b").search(about) else PackedStringArray()

## The event that a replacement effect would change.
static func happening(event: String) -> String: return HAPPENING.get(event, "Something is about to happen.")

## The deck rule behind a finding.
static func issue_rule(code: String) -> String: return ISSUES.get(code, "Deck rule")

## What the engine cannot do yet for a card, one line each.
static func gap_lines(gap: Dictionary) -> PackedStringArray:
	var out := PackedStringArray(["Some of this card does not work yet." if gap.get("status") == "PARTIAL" else "This card does not work yet."])
	# A gap that starts with the place of its ability repeats the printed line below, in the engine's wording.
	var place := RegEx.create_from_string("^f\\d+a\\d+: ")
	var printed: bool = gap.get("residue", []).any(func(r: Variant) -> bool: return r is Dictionary and r.get("text") is String and r.text.strip_edges() != "")
	for g: Variant in gap.get("knownGaps", []):
		var line := place.sub(str(g), "")
		# This ability was read, so no printed line below tells of it.
		if line == "unsupported operations":
			if ABLE not in out: out.append(ABLE)
		elif line == str(g) or not printed: out.append("Known gap: " + line)
	for r: Variant in gap.get("residue", []):
		var said: String = r.text if r is Dictionary and r.get("text") is String else ""
		if said.strip_edges():
			var line := "Not read: “%s”" % (said if said.length() <= LONGEST_GAP else said.left(LONGEST_GAP) + "…")
			# Several parts of one line can be unread.
			if line not in out: out.append(line)
			continue
		var words := PackedStringArray()
		for t: Variant in r.get("tokens", []) if r is Dictionary else []:
			if not t is Dictionary: continue
			for key: String in ["text", "value", "name"]: if t.get(key) != null:
				words.append(str(t[key]))
				break
		if words: out.append("Not understood: “%s”" % " ".join(words))
	for f: Variant in gap.get("faults", []): out.append("Fault: " + str(f))
	return out

## The count of an import, "12,345 of 36,668 cards" or "1.5 of 40.0 MB". Empty when nothing is counted.
static func import_count(progress: UiTypes.ImportProgress) -> String:
	if progress.unit == "bytes": return "%.1f of %.1f MB" % [progress.done / MEGABYTE, progress.total / MEGABYTE]
	if progress.unit == "": return ""
	var most := progress.total if progress.total else progress.done
	return ("%s of %s" % [grouped(progress.done), grouped(most)] if progress.total else grouped(most)) + (" card" if most == 1 else " cards")

## Why an import that is done isn't in use yet.
static func import_waits(progress: UiTypes.ImportProgress) -> String: return "The new cards will be used when you %s." % progress.waiting

## What an import says about the cards that the engine has set aside.
static func aside(n: int) -> String:
	return "%s %s a card update for this version of Lumen. All other cards work as before." % [_count(n, "card"), "needs" if n == 1 else "need"]

## "1,446 cards updated, 3 new cards added."
static func changes(made: Dictionary) -> String:
	var out := PackedStringArray()
	if made.replaced: out.append(_count(made.replaced, "card") + " updated")
	if made.added: out.append(_count(made.added, "new card") + " added")
	return ", ".join(out) + "."

static func _count(n: int, what: String) -> String: return "%s %s%s" % [grouped(n), what, "" if n == 1 else "s"]

static func grouped(n: int) -> String:
	var out := str(n)
	for at in range(out.length() - 3, 0, -3): out = out.insert(at, ",")
	return out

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
