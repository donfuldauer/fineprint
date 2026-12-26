# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name StageEvent
extends RefCounted
## A moment that the match announces. Battlefields, companions and sound react to it.

## turn, cast, enter, attack, impact, death, life, sweep, gameover.
var type := ""
var mine := false
var at := Vector3.ZERO
var colors := PackedStringArray()
## turn: number. attack: attackers. impact: power. life: change.
var amount := 0
## enter: signature id. sweep: sweep id.
var id := ""
## gameover: 1 won, -1 lost, 0 neither.
var result := 0

static func make(kind: String, values := {}) -> StageEvent:
	var event := StageEvent.new()
	event.type = kind
	for key: String in values: event.set(key, values[key])
	return event
