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

class Settings extends Resource:
	@export var volumes := {"master": 0.8, "music": 0.7, "effects": 0.9, "ambience": 0.7}
	@export var quality := "auto"
	@export var reduced_motion := false
	@export var text_scale := 1.0
	@export var auto_pass := true
	@export var auto_tap := true
	@export var speed := 1.0
	@export var pattern_halos := false
	## borderless, exclusive or window.
	@export var display := "borderless"
	## Of the 3D picture on the full screen, in pixels. 0 leaves it to the quality, -1 takes all of the screen.
	@export var picture_height := 0
	## In pixels, 0 for the usual one.
	@export var window_height := 0

class DeckListing:
	var local := false
	var id := ""
	var name := ""
	var description := ""
	var colors := PackedStringArray()
	var hero := ""
	## As the engine takes it.
	var deck := {}

class FormatInfo:
	var id := ""
	var name := ""
	var blurb := ""
	var min_players := 2
	var max_players := 2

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

class MenuState:
	var decks: Array[DeckListing] = []
	## func(format: String) -> { decks: Array[DeckListing], defaults: PackedInt32Array }
	var decks_for: Callable
	var inspect_deck: Callable
	var import_list: Callable
	var store_deck: Callable
	var formats: Array[FormatInfo] = []
	var cards: Array[CardFace] = []
	var collection := ""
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
	## [{ color, amount }]
	var mana: Array[Dictionary] = []
	var counters := {}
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
	var targets := PackedStringArray()

class HudState:
	var seats: Array[SeatState] = []
	var turn := 0
	var mine := false
	var step := ""
	var stack: Array[StackItem] = []
	var status := ""
	var spectating := false
	var hands := false
	var paused := false
	var can_concede := false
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

## What a decision panel may ask the game. Callables, so that a panel can run without a match.
class DecisionContext:
	## (id: String) -> String. Never invents names of hidden cards.
	var label: Callable
	## (id: String) -> bool. A permanent, so that the table itself can be used to choose.
	var on_table: Callable
	## (id: String) -> CardFace or null.
	var face: Callable
	## (object: String, ability_id: String) -> String.
	var ability: Callable
	## (answer: Variant) -> bool. await it: a dry run in the engine.
	var legal: Callable
	var can_mulligan := false
	var casting := ""
	## Valid while an announced spell can still be taken back.
	var cancel: Callable
	var stack := 0
	var step := ""
	var mine := false
	## (answer: Variant) -> void.
	var send: Callable
