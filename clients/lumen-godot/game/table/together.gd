# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Together
extends RefCounted
## Several coroutines at the same time.
##   var all := Together.new()
##   for card in cards: all.add(move.bind(card))
##   await all.done()

signal _one_ended
var _open := 0

func add(work: Callable) -> void:
	_open += 1
	await work.call()
	_open -= 1
	_one_ended.emit()

## await. Returns when all have ended.
func done() -> void: while _open > 0: await _one_ended

## await. Returns when at most `left` are still running.
func down_to(left: int) -> void: while _open > left: await _one_ended
