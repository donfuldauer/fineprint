# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Timeline
extends Node
## Clock of everything scripted at the table. All waits and moves scale with the speed setting.

## 0.6 .. 1.6.
var speed := 1.0
var _running: Array[Step] = []
var _groups: Array[Together] = []

class Step:
	signal done
	var age := 0.0
	var length := 0.0
	var run: Callable

## Forgets everyone who waits. Otherwise the waits would keep each other alive for ever.
func _exit_tree() -> void:
	for step in _running: _forget(step.done)
	for group in _groups: _forget(group.one_ended)
	_running.clear()
	_groups.clear()

func _forget(waited: Signal) -> void: for connection in waited.get_connections(): waited.disconnect(connection.callable)

## Several coroutines at the same time.
func together() -> Together:
	var group := Together.new()
	_groups.append(group)
	return group

func _process(delta: float) -> void:
	delta = Stage.step(delta)
	_groups = _groups.filter(func(group: Together) -> bool: return group.is_open())
	for step: Step in _running.duplicate():
		step.age += delta * speed
		var t := minf(1.0, step.age / step.length)
		if step.run.is_valid(): step.run.call(t)
		if t < 1.0: continue
		_running.erase(step)
		step.done.emit()

## await. Calls `what` with 0..1 over some seconds.
func run(seconds: float, what: Callable) -> void:
	var step := Step.new()
	step.length = maxf(seconds, 0.0001)
	step.run = what
	_running.append(step)
	if what.is_valid(): what.call(0.0)
	await step.done

## await.
func wait(seconds: float) -> void: await run(seconds, Callable())

static func ease_out(t: float) -> float: return 1.0 - (1.0 - t) ** 3
static func ease_in(t: float) -> float: return t ** 3
static func ease_both(t: float) -> float: return 4.0 * t ** 3 if t < 0.5 else 1.0 - (-2.0 * t + 2.0) ** 3 / 2.0
## Goes a little too far and comes back.
static func ease_back(t: float) -> float: return 1.0 + 2.4 * (t - 1.0) ** 3 + 1.4 * (t - 1.0) ** 2
