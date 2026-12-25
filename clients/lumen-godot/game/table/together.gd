# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Together
extends RefCounted
## Several coroutines at the same time.
##   var all := Together.new()
##   for card in cards: all.add(move.bind(card))
##   await all.done()

signal one_ended
var _open := 0

func add(work: Callable) -> void:
	# A waiting coroutine does not keep its object alive, but its variables.
	var me := self
	me._open += 1
	await work.call()
	me._open -= 1
	me.one_ended.emit()

func is_open() -> bool: return _open > 0

## await. Returns when all have ended.
func done() -> void: while _open > 0: await one_ended

## await. Returns when at most `left` are still running.
func down_to(left: int) -> void: while _open > left: await one_ended
