# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Timeline
extends Node
## Clock of everything scripted at the table. All waits and moves scale with the speed setting.
## A coroutine that never goes on keeps its variables until its object is gone. So those that hold
## cards or each other run here, in a node, and leave with it when a match ends in the middle.

## 0.6 .. 1.6.
var speed := 1.0
var _running: Array[Step] = []

class Step:
	signal done
	var age := 0.0
	var length := 0.0
	var run: Callable

## Several coroutines at the same time.
func together() -> Together: return Together.new(self)

## await. For Together.
func track(group: Together, work: Callable) -> void:
	group.open += 1
	await work.call()
	group.open -= 1
	group.one_ended.emit()

## await. For Together.
func until(group: Together, left: int) -> void: while group.open > left: await group.one_ended

## await. Keeps the spring of a card away while something else drives it.
func hold(actor: CardActor, work: Callable) -> void:
	actor.held += 1
	await work.call()
	actor.held -= 1

func _process(delta: float) -> void:
	delta = Stage.step(delta)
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
