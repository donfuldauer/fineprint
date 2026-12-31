# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MatchSeries
extends RefCounted
## A match of one or more games between the same players. The same rules as clients/lumen/src/game/series.ts.

## Whoever wins more than half of them wins the match.
var best_of := 1
## Seed of the first game. The names of the computer players follow it.
var seed := 0
## What each seat chose, for names and pictures.
var listings: Array[UiTypes.DeckListing] = []
## The decks at the start of the match, and as they are now after sideboarding.
var original: Array[Dictionary] = []
var decks: Array[Dictionary] = []
## Games won by each seat.
var wins := PackedInt32Array()
## Number of the game on the table, from 1.
var game := 1
## Seat that decides who starts the next game: the loser of the last one that had a winner. -1 for none.
var chooser := -1
## Seat that starts the game on the table. -1 leaves it to chance.
var first := -1

## Only two seats can play more than one game.
static func create(setup: UiTypes.MatchSetup, listings_: Array[UiTypes.DeckListing], decks_: Array[Dictionary]) -> MatchSeries:
	var out := MatchSeries.new()
	out.best_of = setup.best_of if decks_.size() == 2 else 1
	out.seed = setup.seed
	out.listings = listings_
	out.original = decks_
	out.decks = decks_.duplicate()
	out.wins.resize(decks_.size())
	return out

## Another game follows. A drawn game counts for nobody and is played again.
func goes_on() -> bool: return best_of > 1 and maxi(wins[0], wins[1]) * 2 < best_of

## Notes the end of a game.
func record(winners: PackedInt32Array) -> void:
	if best_of == 1 or winners.size() != 1: return
	wins[winners[0]] += 1
	chooser = 1 - winners[0]

func next_game(decks_: Array[Dictionary], first_: int) -> MatchSeries:
	var out := MatchSeries.new()
	for name: String in ["best_of", "seed", "listings", "original", "wins", "chooser"]: out.set(name, get(name))
	out.game = game + 1
	out.decks = decks_
	out.first = first_
	return out

## The score in words. `me` is the seat of the only person at the table, or -1.
func score(names: PackedStringArray, me: int) -> String:
	if wins[0] == wins[1]: return "The match is tied %d–%d" % [wins[0], wins[1]]
	var lead := 0 if wins[0] > wins[1] else 1
	var mine := lead == me
	var verb := "lead" if goes_on() else "win"
	return "%s %s %d–%d" % ["You" if mine else names[lead], (verb if mine else verb + "s") + ("" if goes_on() else " the match"), wins[lead], wins[1 - lead]]
