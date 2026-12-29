# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Unveil
extends Node
## Shows new things a few at a time. The renderer builds the pipelines of everything that comes into
## the picture before it draws the next one, which can take many seconds for a whole battlefield. Piece
## by piece the picture keeps moving, and `advanced` tells how far it is.

## Share of everything, from 0 to 1.
signal advanced(part: float)

## A picture that takes longer, in milliseconds, was slow because of what was new in it.
const SLOW := 60
## Without someone waiting, a picture that takes longer earns a rest of `REST` times its length.
const SMOOTH := 25
const REST := 6

## Where each call of `reveal` ends, when there are several.
var ends: Array[float] = [1.0]
var _from := 0.0
## Returns whether someone waits for it. Nobody does while the player is in the menu: then it goes
## slowly, so that everything else keeps moving.
var hurried := func() -> bool: return true
## await. Called before the next piece when nobody waits, so that the player is not disturbed.
var yielded := func() -> void: pass
## Its own, so that nothing is left waiting when it is gone.
signal _drew

## What waits, and the layers it had. No layer means that no camera sees it. Scripts use `visible` for
## their own purposes, so that stays as it is.
var _waiting: Array[GeometryInstance3D] = []
var _layers: Array[int] = []

func _ready() -> void: PrintedTexture.drawn().connect(_draw_next)
func _draw_next() -> void: _drew.emit()

## Hides what is visible below `root`. Only useful before its first picture.
func take(root: Node) -> void:
	for node: GeometryInstance3D in root.find_children("*", "GeometryInstance3D", true, false):
		if node.layers == 0 or not node.is_visible_in_tree(): continue
		_waiting.append(node)
		_layers.append(node.layers)
		node.layers = 0

## await. Brings everything back.
func reveal() -> void:
	var end: float = ends.pop_front() if not ends.is_empty() else 1.0
	var done := 0
	# The renderer builds pipelines on all processors at once. Fewer things would leave some idle.
	var least := clampi(OS.get_processor_count(), 4, 12)
	var step := least
	# More can be taken meanwhile.
	while done < _waiting.size():
		var gentle: bool = not hurried.call()
		if gentle:
			step = 1
			await yielded.call()
		for i in range(done, mini(done + step, _waiting.size())): _give_back(i)
		done = mini(done + step, _waiting.size())
		advanced.emit(lerpf(_from, end, float(done) / _waiting.size()))
		var before := Time.get_ticks_msec()
		await _drew
		var took := Time.get_ticks_msec() - before
		if gentle: await _breathe(took)
		step = least if took > SLOW else mini(step * 2, 32)
	_from = end
	_forget()

## Rests for a few pictures, and after a slow one for several times as long as it took.
func _breathe(took: int) -> void:
	for i in 3: await _drew
	var until := Time.get_ticks_msec() + (mini(took * REST, 3000) if took > SMOOTH else 0)
	while Time.get_ticks_msec() < until and not hurried.call(): await _drew

## Whoever goes early leaves nothing hidden.
func _exit_tree() -> void:
	for i in _waiting.size(): _give_back(i)
	_forget()

func _give_back(i: int) -> void:
	# Pieces of a place that was left in the meantime are gone.
	if is_instance_valid(_waiting[i]) and _waiting[i].layers == 0: _waiting[i].layers = _layers[i]

func _forget() -> void:
	_waiting.clear()
	_layers.clear()
