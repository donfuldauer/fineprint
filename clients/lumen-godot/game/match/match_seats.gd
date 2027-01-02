# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name MatchSeats
extends Resource
## Names, sleeves and animals of the computer players. Edit game/match/seats.tres.

@export var rivals: PackedStringArray
## The usual portrait of each of them.
@export var faces: PackedStringArray
## Deck id to sleeve, companion and home of the computer player who holds that deck.
@export var sleeves: Dictionary[String, String] = {}
@export var companions: Dictionary[String, String] = {}
## Sleeves of other decks, by seat.
@export var other_sleeves: PackedStringArray

## Seats of a match from the player ids of the engine.
func assign(ids: Array[String], setup: UiTypes.MatchSetup, series: MatchSeries, loadout: UiTypes.Loadout) -> Array[MatchState.Seat]:
	var out: Array[MatchState.Seat] = []
	var decks := series.listings
	var people := setup.seats.filter(func(s: UiTypes.SeatSetup) -> bool: return s.human).size()
	# The low bits of the seed, which are the same for a negative number.
	var rival := (series.seed & 0xffff) % rivals.size()
	var worn := PackedStringArray([loadout.avatar] if people == 1 else [])
	for i in ids.size():
		var seat := MatchState.Seat.new()
		seat.id = ids[i]
		seat.human = setup.seats[i].human
		if seat.human and people == 1:
			seat.name = loadout.name
			seat.avatar = loadout.avatar
			seat.sleeve = loadout.sleeve
		else:
			seat.name = "Player %d" % (i + 1) if seat.human else rivals[rival % rivals.size()]
			# Imported decks have no face of their own.
			seat.avatar = Portraits.pick_free([decks[i].hero, "" if seat.human else faces[rival % faces.size()]], worn)
			worn.append(seat.avatar)
			rival += int(not seat.human)
			seat.sleeve = sleeves.get(decks[i].id, other_sleeves[i % other_sleeves.size()])
		out.append(seat)
	return out

## The animal of the first computer player. Two of a kind never meet.
func rival_companion(setup: UiTypes.MatchSetup, decks: Array[UiTypes.DeckListing], mine: String) -> String:
	var at := setup.seats.find_custom(func(s: UiTypes.SeatSetup) -> bool: return not s.human)
	var pet: String = companions.get(decks[at if at >= 0 else 1].id, "tock")
	return pet if pet != mine else "pip" if pet == "umbra" else "umbra"
