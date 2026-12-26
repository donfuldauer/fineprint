# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Together
extends RefCounted
## Several coroutines at the same time.
##   var all := timeline.together()
##   for card in cards: all.add(move.bind(card))
##   await all.done()

signal one_ended
var open := 0
var _timeline: Timeline

func _init(timeline: Timeline) -> void: _timeline = timeline

## The timeline does the waiting: see there.
func add(work: Callable) -> void: await _timeline.track(self, work)
## await. Returns when all have ended.
func done() -> void: await _timeline.until(self, 0)
## await. Returns when at most `left` are still running.
func down_to(left: int) -> void: await _timeline.until(self, left)
