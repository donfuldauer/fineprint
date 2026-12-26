# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxAct
extends RefCounted
## One running effect: cues, spans and clean-up on the clock of the kit.

signal settled

var kit: VfxKit
var time := 0.0
var dead := false
var _open := true
var _ready_at: float
var _end: float
var _cues: Array[Cue] = []
var _spans: Array[Span] = []
var _last: Array[Callable] = []

class Cue:
	var at: float
	var run: Callable
class Span:
	var a: float
	var b: float
	var run: Callable
	var over := false

## Play may continue at `ready_at`. Afterglow runs until `end`.
func _init(on: VfxKit, ready_at: float, end := 0.0) -> void:
	kit = on
	_ready_at = ready_at
	_end = maxf(ready_at, end)
## Runs once when the clock reaches `when`.
func cue(when: float, run: Callable) -> void:
	var c := Cue.new()
	c.at = when
	c.run = run
	_cues.append(c)
## Runs every step from a to b as run(k, dt) with 0..1 progress. The last call always has k = 1.
func span(a: float, b: float, run: Callable) -> void:
	var s := Span.new()
	s.a = a
	s.b = b
	s.run = run
	_spans.append(s)
## Runs when the act is over or cancelled.
func at_end(run: Callable) -> void:
	_last.append(run)
## Returns when play can go on.
func wait() -> void:
	if _open: await settled

func step(dt: float) -> void:
	if dead: return
	time += dt
	var due := _cues.filter(func(c: Cue) -> bool: return c.at <= time)
	if due:
		_cues = _cues.filter(func(c: Cue) -> bool: return c.at > time)
		due.sort_custom(func(x: Cue, y: Cue) -> bool: return x.at < y.at)
		for c: Cue in due: c.run.call()
	# A cue may add spans. They start in this step.
	for i in _spans.size():
		var s := _spans[i]
		if s.over or time < s.a: continue
		var k := minf(1.0, (time - s.a) / (s.b - s.a)) if s.b > s.a else 1.0
		s.over = k >= 1.0
		s.run.call(k, dt)
	if time >= _ready_at: _settle()
	if time >= _end: stop()
func stop() -> void:
	if dead: return
	dead = true
	for run in _last: run.call()
	# The callables hold this act.
	_cues.clear()
	_spans.clear()
	_last.clear()
	_settle()
func _settle() -> void:
	if not _open: return
	_open = false
	settled.emit()
