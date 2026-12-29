# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Backstage
extends Node3D
## Gets everything that a match can show ready for the graphics card while the player is in the menu:
## the cards and effects, all places and all companions. It happens far away from the game, before a
## small camera of its own. A match that starts earlier waits only for what it needs.

signal advanced(part: float)
## Its own, so that nothing is left waiting when the game closes.
signal _drew
signal _finished(job: String)

## Beyond the sight of the camera of the game.
const AWAY := Vector3(4000, 0, 0)
## Cards and effects, which every match needs. Everything else is named by its id.
const CARDS := "cards"
## Milliseconds without a move, a held button or a key, after which the player counts as at rest.
const CALM := 500

var stage: Stage
var world: World
var vfx: Vfx
var pack: CardPack
var view: CameraView
## A match is being played, which should not share the graphics card.
var paused := false

var _jobs: Array[String] = []
var _wanted: Array[String] = []
var _done: Array[String] = []
var _busy := false
## When the player last did something, in milliseconds.
var _stirred := 0
## Number of jobs of the last `hurry`.
var _total := 1
## Keeps what was built. The renderer throws it away with the last user of a shader.
var _shaders: Dictionary[Shader, bool] = {}

func _ready() -> void:
	position = AWAY
	PrintedTexture.drawn().connect(_draw_next)

func _draw_next() -> void: _drew.emit()

func _input(event: InputEvent) -> void:
	if event is InputEventMouse or event is InputEventKey or event is InputEventScreenTouch or event is InputEventScreenDrag or event is InputEventJoypadButton: _stirred = Time.get_ticks_msec()

## await. Until the player rests. Whoever waits for something ends this at once, and so does a match:
## what has begun by then should not stay half done.
func _calm() -> void:
	while _wanted.is_empty() and not paused and (Input.get_mouse_button_mask() != 0 or Time.get_ticks_msec() - _stirred < CALM): await _drew

## Starts with these. Later calls add what is missing.
func begin(first: Array[String]) -> void:
	if not WarmUp.matters(): return
	for job: String in ([CARDS] as Array[String]) + first + Array(SaveFile.BATTLEFIELDS) + Array(SaveFile.COMPANIONS):
		if job not in ["", "auto"] and job not in _jobs and job not in _done: _jobs.append(job)
	if not _busy: _work()

## This is ready already.
func skip(job: String) -> void: _done.append(job)

## What a match with these would still have to wait for.
func missing(ids: Array[String]) -> Array[String]:
	var out: Array[String] = []
	for id: String in [CARDS] + ids: if id != "" and id not in out and id not in _done and WarmUp.is_new(id): out.append(id)
	return out

## await. Does these now, without pauses. `advanced` tells how far it is.
func hurry(ids: Array[String]) -> void:
	_wanted = ids.duplicate()
	_total = maxi(ids.size(), 1)
	for id in ids:
		if id not in _jobs: _jobs.append(id)
	if not _busy: _work()
	while _wanted: await _finished
	advanced.emit(1.0)

func _work() -> void:
	_busy = true
	while _jobs:
		# Not in the first moments of the menu, and not during a match.
		if _wanted.is_empty(): await _rest(20)
		while paused and _wanted.is_empty(): await _drew
		await _calm()
		var job: String = _wanted[0] if _wanted else _jobs[0]
		await _prepare(job)
		_jobs.erase(job)
		_wanted.erase(job)
		_done.append(job)
		WarmUp.remember(job)
		_finished.emit(job)
	_busy = false

func _prepare(job: String) -> void:
	var eyes: Array[Node] = [Rehearsal.beside(stage, view, AWAY), Rehearsal.of(stage, view, AWAY)]
	for eye in eyes: if eye != null: add_child(eye)
	var unveil := Unveil.new()
	add_child(unveil)
	unveil.hurried = func() -> bool: return not _wanted.is_empty()
	unveil.yielded = _calm
	unveil.advanced.connect(func(part: float) -> void: if job in _wanted: advanced.emit((_total - _wanted.size() + part) / _total))
	if job == CARDS:
		unveil.ends = [0.7, 1.0]
		var warm_up := WarmUp.new()
		add_child(warm_up)
		await warm_up.run(vfx, pack, world.catalog.sleeves, AWAY + view.target, unveil)
	else: await _show_scene(job, unveil)
	unveil.queue_free()
	for eye in eyes: if eye != null: eye.queue_free()

func _show_scene(id: String, unveil: Unveil) -> void:
	var is_place := id in SaveFile.BATTLEFIELDS
	var scene := await world.fetch(("res://battlefields/%s/%s.tscn" if is_place else "res://companions/%s/%s.tscn") % [id, id])
	if scene == null: return
	var node: Node3D = scene.instantiate()
	if is_place: (node as Battlefield).backstage = true
	# Companions would talk.
	else: node.process_mode = Node.PROCESS_MODE_DISABLED
	add_child(node)
	unveil.take(node)
	_keep_shaders(node)
	await _compiled()
	await unveil.reveal()
	node.queue_free()

## await. The renderer builds pipelines on other threads as soon as something exists, seen or not. Whoever
## waits for that sees no pause when it is shown.
func _compiled() -> void:
	var before := -1
	var since := Time.get_ticks_msec()
	while _wanted.is_empty() and Time.get_ticks_msec() - since < 700:
		var now := int(Performance.get_monitor(Performance.PIPELINE_COMPILATIONS_MESH) + Performance.get_monitor(Performance.PIPELINE_COMPILATIONS_SURFACE))
		if now != before: since = Time.get_ticks_msec()
		before = now
		await _drew

func _rest(count: int) -> void:
	for i in count:
		if _wanted: return
		await _drew

func _keep_shaders(root: Node) -> void:
	for node: GeometryInstance3D in root.find_children("*", "GeometryInstance3D", true, false):
		var materials: Array[Material] = [node.material_override, node.material_overlay]
		var meshes: Array[Mesh] = []
		if node is MeshInstance3D:
			meshes.append(node.mesh)
			for i in node.get_surface_override_material_count(): materials.append(node.get_surface_override_material(i))
		elif node is MultiMeshInstance3D and node.multimesh: meshes.append(node.multimesh.mesh)
		elif node is GPUParticles3D: for i in node.draw_passes: meshes.append(node.get_draw_pass_mesh(i))
		for mesh in meshes: if mesh: for i in mesh.get_surface_count(): materials.append(mesh.surface_get_material(i))
		for material in materials:
			while material:
				if material is ShaderMaterial and material.shader: _shaders[material.shader] = true
				material = material.next_pass
