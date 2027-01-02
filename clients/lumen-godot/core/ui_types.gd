# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name UiTypes
extends RefCounted
## Data that the game hands to the interface. The interface never touches the engine or the 3D scene.
## Field meanings are those of clients/lumen/src/ui/contract.ts.

const MOST_ENTRIES := 1000

class Loadout extends Resource:
	@export var name := "You"
	@export var battlefield := "auto"
	## "" for none.
	@export var companion := "ember"
	@export var avatar := "ixaru"
	@export var sleeve := "gilded"
	## Card id to style, and card id to true.
	@export var styles := {}
	@export var foils := {}
	@export var deck := 0
	## Games in a match, 1 or 3.
	@export var best_of := 1

class Settings extends Resource:
	@export var volumes := {"master": 0.8, "music": 0.7, "effects": 0.9, "ambience": 0.7}
	@export var quality := "auto"
	@export var reduced_motion := false
	@export var text_scale := 1.0
	@export var auto_pass := true
	@export var auto_tap := true
	## Asks for the order of cards that go to a graveyard together.
	@export var order_graveyard := false
	## Stops while the player's own spell or ability is on top of the stack.
	@export var stop_own_spell := false
	## Stops in every end step.
	@export var stop_end_step := false
	@export var speed := 1.0
	@export var pattern_halos := false
	## borderless, exclusive or window.
	@export var display := "borderless"
	## Of the 3D picture on the full screen, in pixels. 0 leaves it to the quality, -1 takes all of the screen.
	@export var picture_height := 0
	## In pixels, 0 for the usual one.
	@export var window_height := 0
	## Of a card in the deck builder.
	@export var builder_width := 176.0
	## color, value, name or rarity.
	@export var builder_sort := "color"
	## Color buttons leave out cards with other colors.
	@export var builder_only := true
	## type or value.
	@export var builder_grouping := "type"

class DeckListing:
	var local := false
	var id := ""
	var name := ""
	var description := ""
	var colors := PackedStringArray()
	var hero := ""
	## Card id of the picture on the front, for decks from the deck builder.
	var cover := ""
	## Saved before the engine accepts it, so it can't be played yet.
	var unfinished := false
	## Names a saved deck.
	var key := ""
	## As the engine takes it.
	var deck := {}

## Work in the deck builder that is not saved yet. There is one at most.
class DeckDraft:
	var format := ""
	## `key` of the saved deck that it changes, or "".
	var key := ""
	var name := ""
	var cover := ""
	var deck := {}

class FormatInfo:
	var id := ""
	var name := ""
	var blurb := ""
	var min_players := 2
	var max_players := 2
	## Smallest main deck.
	var size := 60

class SeatSetup:
	var human := false
	var deck := 0
	## apprentice, adept, archmage.
	var difficulty := "adept"

class MatchSetup:
	var format := ""
	var seed := 0
	var seats: Array[SeatSetup] = []
	var battlefield := "auto"
	## 1 or 3. Whoever wins more than half of the games wins the match.
	var best_of := 1

## How far opening a card database is.
class ImportProgress:
	## In plain words and in order. Behind the last one when the cards are ready.
	var steps := PackedStringArray()
	var current := 0
	var done := 0
	## 0 while nobody knows.
	var total := 0
	## "cards", "bytes", or "" when nothing is counted.
	var unit := ""
	## All is read, but the cards before stay in use until the player does this, for example "leave the match".
	var waiting := ""

class MenuState:
	var decks: Array[DeckListing] = []
	## func(format: String) -> { decks: Array[DeckListing], defaults: PackedInt32Array }
	var decks_for: Callable
	var inspect_deck: Callable
	var import_list: Callable
	var store_deck: Callable
	## func() -> Dictionary. await it. Legality and status of every card, see LumenHost.card_catalog.
	var card_table: Callable
	## func() -> DeckDraft, or null.
	var draft: Callable
	## func(draft: DeckDraft). Null forgets it. Never fails: a draft that can't be kept is lost with the program.
	var keep_draft: Callable
	## func(ids: PackedStringArray) -> Dictionary. await it. By card id what the engine can't do yet, only
	## for cards that it doesn't fully know.
	var card_gaps: Callable
	## func(format: String, choices: PackedInt32Array) -> Dictionary. The same for the decks of a match.
	var deck_gaps: Callable
	var formats: Array[FormatInfo] = []
	var cards: Array[CardFace] = []
	var collection := ""
	## These are cards that the player imported, so they can take a card update.
	var imported := false
	## How many of them this version of the engine can't use without one.
	var aside := 0
	var loadout: Loadout
	var settings: Settings
	var resumable := false

class SeatState:
	var id := ""
	var name := ""
	var avatar := ""
	var mine := false
	var human := false
	var life := 0
	var hand := 0
	var library := 0
	var graveyard := 0
	var exile := 0
	var command := 0
	## [{ color, amount, restricted }]. Restricted mana pays for certain things only.
	var mana: Array[Dictionary] = []
	var counters := {}
	## What else the table should show, for example "Lands 1/1" or "No hand limit".
	var marks := PackedStringArray()
	var active := false
	var priority := false
	var lost := false
	var halo := "none"

class StackItem:
	var key := ""
	var title := ""
	## spell, activated, triggered.
	var kind := "spell"
	var controller := ""
	var mine := false
	var face: CardFace
	## The words of the ability. Empty for a spell, or when they are not known.
	var text := ""
	var targets := PackedStringArray()
	## What the engine did not read of the card.
	var unread := PackedStringArray()

class HudState:
	var seats: Array[SeatState] = []
	var turn := 0
	var mine := false
	var step := ""
	## DAY, NIGHT or "".
	var day_night := ""
	var stack: Array[StackItem] = []
	var status := ""
	var spectating := false
	var hands := false
	var paused := false
	var can_concede := false
	## More games can follow this one.
	var series := false
	var auto_pass := true
	## [{ id, text, tone }] with tone mine, theirs or system.
	var log: Array[Dictionary] = []

class GameOver:
	## 1 won, -1 lost, 0 neither.
	var result := 0
	var title := ""
	var reason := ""
	var turns := 0
	var hash := ""
	## [[label, value]]
	var stats: Array[PackedStringArray] = []
	## Only in a match of several games: the score, and whether another game follows.
	var score := ""
	var goes_on := false

## What a player sees between two games.
class SideboardRequest:
	var player := ""
	## Several people share the device, so the deck stays covered until its owner confirms.
	var cover := false
	var title := ""
	var score := ""
	## Label of the button that goes on.
	var action := ""
	var deck := {}
	## The deck at the start of the match.
	var original := {}
	## (id: String) -> CardFace.
	var face: Callable
	## (deck: Dictionary) -> Dictionary. await it: the report of the engine on a deck.
	var check: Callable
	## Name of the other player when this one decides who starts, or "".
	var opponent := ""
	## Who starts, when somebody else decides.
	var starts := ""

## A waiting trigger in words.
class TriggerInfo:
	## Card or player it comes from.
	var name := ""
	## Its printed line, or "".
	var text := ""
	var face: CardFace
	## What tells it apart from an equal one, by name.
	var about := PackedStringArray()
	## All of it in one line.
	func line() -> String:
		var parts := PackedStringArray([name, text, differs()])
		return ": ".join(Array(parts).filter(func(s: String) -> bool: return s != ""))
	func differs() -> String: return ", ".join(Array(about).map(func(n: String) -> String: return "for " + n))

## What a decision panel may ask the game. Callables, so that a panel can run without a match.
class DecisionContext:
	## (id: String) -> String. Never invents names of hidden cards.
	var label: Callable
	## (id: String) -> bool. A permanent, so that the table itself can be used to choose.
	var on_table: Callable
	## (id: String) -> CardFace or null.
	var face: Callable
	## (id: String) -> String. The illustration of a player's portrait, or "".
	var avatar: Callable
	## (object: String, ability_id: String) -> String.
	var ability: Callable
	## (label: String) -> TriggerInfo, or null when the text is something else.
	var trigger: Callable
	## (label: String) -> PackedStringArray of the name and the words of a replacement effect.
	var effect: Callable
	## The card or ability that asks, and what it says: { name, text }, or empty.
	var about := {}
	## (label: String, object: String) -> PackedStringArray. Words of an extra or another cost, for the
	## given card or, with "", for the spell being cast. Two for "this or else that".
	var cost: Callable
	## (object: String, index: int) -> String. Name of one side of a card with two, or "".
	var side: Callable
	## Ids of cards that lie beside the candidates but can't be chosen.
	var beside: Array = []
	## (object: String, labels: Array, at: int) -> String. The words of a mode.
	var mode: Callable
	## () -> PackedStringArray. The names of the loaded cards.
	var card_names: Callable
	## (answer: Variant) -> Dictionary: { legal, failures, redacted, invalidChoice }. await it: a dry run
	## in the engine.
	var legal: Callable
	## Taps that would pay the cost, { answer, sources }, or empty.
	var preview := {}
	var can_mulligan := false
	var casting := ""
	## Valid while an announced spell can still be taken back.
	var cancel: Callable
	## Valid while the player may propose to pass until their turn ends.
	var pass_turn: Callable
	## (id: String) -> CardFace or null. Printed face of a loaded card, by its card id.
	var card: Callable
	## Printed words of subtypes that the engine knows by other names.
	var kinds: Dictionary[String, String] = {}
	var stack := 0
	var step := ""
	var mine := false
	## (answer: Variant) -> void.
	var send: Callable
