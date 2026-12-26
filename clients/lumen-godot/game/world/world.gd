# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name World
extends Node3D
## The place and the two companions. Swaps them without blocking play: scenes load in a thread.
## A scene that doesn't exist yet falls back to the first place, or to no companion.

## Physics layer of everything that reacts to a click.
const PROPS := 4
const FALLBACK := "ziggurat"
## Moments with a place on the table that companions look at.
const VISIBLE: Array[String] = ["enter", "impact", "death", "life", "sweep"]

@export var catalog: UiCatalog
@export_group("Spots of the companions")
## In the menus my companion sits in front of the camera.
@export var menu_spot: Marker3D
@export var my_spot: Marker3D
@export var their_spot: Marker3D

## Something on the scenery under the pointer.
class Scenery:
	var label := ""
	var _poke: Callable
	func poke() -> void: _poke.call()

var battlefield: Battlefield
## Hides what arrives until it is revealed. Null when that isn't needed.
var unveil: Unveil
var _wanted := ""
## "mine" or "theirs" to a companion, and to the id that was asked for last.
var _companions := {}
var _invited := {"mine": "", "theirs": ""}
var _lounging := true
var _loading: Array[String] = []

func _exit_tree() -> void:
	# Every threaded load has to be collected before the engine quits.
	for path in _loading: ResourceLoader.load_threaded_get(path)
	_loading.clear()

## await.
func enter(id: String) -> void:
	if not ResourceLoader.exists("res://battlefields/%s/%s.tscn" % [id, id]): id = FALLBACK
	if _wanted == id: return
	_wanted = id
	var scene := await fetch("res://battlefields/%s/%s.tscn" % [id, id])
	# The visitor may have moved on while this one was loading.
	if _wanted != id or scene == null: return
	if battlefield: battlefield.queue_free()
	battlefield = scene.instantiate()
	add_child(battlefield)
	if unveil != null: unveil.take(battlefield)
	var stage := Stage.of(self)
	stage.apply_mood(battlefield.mood)
	stage.flash(0.25)
	UiKit.set_accents(battlefield.mood.accent_a, battlefield.mood.accent_b)

## await. Side is "mine" or "theirs". "" sends the companion away.
func invite(side: String, id: String) -> void:
	if _invited[side] == id: return
	_invited[side] = id
	var path := "res://companions/%s/%s.tscn" % [id, id]
	var scene: PackedScene = await fetch(path) if id and ResourceLoader.exists(path) else null
	if _invited[side] != id: return
	if side in _companions:
		_companions[side].queue_free()
		_companions.erase(side)
	if scene == null: return
	var next: Companion = scene.instantiate()
	next.set_meta(&"label", UiCatalog.find(catalog.companions, id).name)
	add_child(next)
	if unveil != null: unveil.take(next)
	_companions[side] = next
	seat(_lounging)
	next.emote("hello")

## await. Loads a scene beside the game.
func fetch(path: String) -> PackedScene:
	if path not in _loading:
		if ResourceLoader.load_threaded_request(path) != OK: return load(path)
		_loading.append(path)
	while path in _loading and ResourceLoader.load_threaded_get_status(path) == ResourceLoader.THREAD_LOAD_IN_PROGRESS: await get_tree().process_frame
	if path not in _loading: return load(path)
	_loading.erase(path)
	return ResourceLoader.load_threaded_get(path)

## await. Returns when everything that was asked for has come.
func settle() -> void: while _loading: await get_tree().process_frame

## In a match both companions sit at their corners.
func seat(lounging: bool) -> void:
	_lounging = lounging
	for side: String in _companions:
		var spot := their_spot if side == "theirs" else menu_spot if lounging else my_spot
		(_companions[side] as Companion).transform = spot.transform

func emote(side: String, kind: String) -> void: if side in _companions: _companions[side].emote(kind)

func react(event: StageEvent) -> void:
	if battlefield: battlefield.react(event)
	# Each companion knows from its place whose side it is on.
	for c: Companion in _companions.values():
		c.react(event)
		if event.type in VISIBLE: c.look_toward(event.at)

## What a click on the scenery at a point of the viewport would touch, or null.
func prop_at(at: Vector2) -> Scenery:
	var camera := get_viewport().get_camera_3d()
	var from := camera.project_ray_origin(at)
	var hit := get_world_3d().direct_space_state.intersect_ray(PhysicsRayQueryParameters3D.create(from, from + camera.project_ray_normal(at) * 200.0, PROPS))
	if hit.is_empty(): return null
	var node: Node = hit.collider
	var out := Scenery.new()
	while node and node != self:
		if out.label == "" and node.has_meta(&"label"): out.label = node.get_meta(&"label")
		if not out._poke.is_valid() and node.has_method(&"poke"): out._poke = Callable(node, &"poke").bind(hit.position)
		node = node.get_parent()
	return out if out._poke.is_valid() else null
