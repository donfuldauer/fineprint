# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardStatus
extends RefCounted
## Live state of a card on the table.

var tapped := false
var summoning_sick := false
var damage := 0
## Counter name to amount.
var counters := {}
## Upper-case keyword ids: FLYING, DEATHTOUCH, ...
var keywords := PackedStringArray()
## none, playable, target, selected, attacking, blocking, source, danger.
var halo := "none"
## Order badge for selections and block pairing. 0 hides it.
var badge := 0
var face_down := false
var flipped := false
var phased_out := false
