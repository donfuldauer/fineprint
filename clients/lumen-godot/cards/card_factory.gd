# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardFactory
extends Node
## Everything card shaped: pooled cards, illustrations, printed faces, pictures for the interface and
## glyphs. It is the autoload "Cards". Printing happens once per face, a few faces per frame.

const STYLES: PackedStringArray = ["standard", "borderless", "comic", "glass", "retro"]
## Card backs with their names in the shop window.
const SLEEVES: Array[Dictionary] = [
	{"id": "ember", "name": "Cinderhide", "tagline": "Charred leather that never went out"},
	{"id": "umbral", "name": "Moth Hour", "tagline": "Something flutters behind the dark"},
	{"id": "prism", "name": "Prismfold", "tagline": "Every angle is another color"},
	{"id": "gilded", "name": "High Noon", "tagline": "A sun engraved in soft gold"},
	{"id": "tidal", "name": "Undertow", "tagline": "Light on the floor of a warm sea"},
	{"id": "static", "name": "Ghost Signal", "tagline": "A circuit that dreams in color"},
]
const ART := "res://shared/art/"
## By quality tier.
const INK_WIDTH := {"low": 640, "medium": 768, "high": 896, "ultra": 1024}
const TILE_WIDTH := {"low": 256, "medium": 384, "high": 512, "ultra": 512}
const DEPTH_STEPS := {"low": 1, "medium": 6, "high": 10, "ultra": 16}

## A print was finished and no other work is waiting.
signal settled

@export var card_scene: PackedScene
## Finished cards that are kept for reuse.
@export var pool_size := 40
@export var ink_lanes: Array[PrintLane] = []
@export var tile_lanes: Array[PrintLane] = []
@export var portrait_lane: PortraitLane
@export var painter: PlaceholderLane
@export var generic_cells: Texture2D

## The one factory. It is an autoload, so it is there before every card.
static var main: CardFactory

## Cuts every halo into its own dash pattern, for players who cannot rely on hue.
var halo_patterns := false:
	set(value):
		halo_patterns = value
		RenderingServer.global_shader_parameter_set(&"card_halo_patterns", value)
## Seconds since the start, for the sway of cards.
var time := 0.0
## Clock of the shaders. It slows down for reduced motion.
var clock := 0.0
var reduced_motion := false
var depth_steps := 10
## Counts up when quality changed and everything has to be printed at a new size.
var edition := 0

class Job:
	signal done
	var key: Variant
	var face: CardFace
	var status: CardStatus
	var result: Texture2D

var _pool: Array[CardNode] = []
var _arts := PrintCache.new(40)
var _inks := PrintCache.new(14)
var _tiles := PrintCache.new(40)
var _portraits := PrintCache.new(260)
## Slug to whether there is an illustration.
var _known := {}
static var _reliefs: Dictionary[String, Texture2D] = {}
var _slug := RegEx.create_from_string("^[a-z0-9][a-z0-9_-]{0,63}$")
var _jobs: Array[Dictionary] = [{}, {}]
var _loading := {}
## Files that a thread loads. Every one has to be collected, even before the engine quits.
var _asked: Dictionary[String, bool] = {}
var _busy := 0
var _stage: Stage

func _enter_tree() -> void:
	main = self

func _exit_tree() -> void:
	for file in _asked: ResourceLoader.load_threaded_get(file)
	_asked.clear()
	for card in _pool: card.free()
	_pool.clear()
	for cache: PrintCache in [_arts, _inks, _tiles, _portraits]: cache.clear()
	_reliefs.clear()
	PrintedTexture.close()

func _process(delta: float) -> void:
	time += delta
	clock += delta * (0.3 if reduced_motion else 1.0)
	RenderingServer.global_shader_parameter_set(&"card_time", clock)
	var stage := Stage.of(self)
	reduced_motion = stage != null and stage.reduced_motion
	if stage != _stage:
		_stage = stage
		if stage != null:
			stage.quality_changed.connect(_follow_quality)
			_follow_quality()
	_run(ink_lanes, 0, _inks)
	_run(tile_lanes, 1, _tiles)

func _follow_quality() -> void:
	if _stage == null: return
	depth_steps = DEPTH_STEPS.get(_stage.tier, 10)
	for lane in ink_lanes: lane.size = Vector2i(INK_WIDTH.get(_stage.tier, 896), roundi(INK_WIDTH.get(_stage.tier, 896) * 1.4))
	for lane in tile_lanes: lane.size = Vector2i.ONE * int(TILE_WIDTH.get(_stage.tier, 512))
	_inks.clear()
	_tiles.clear()
	edition += 1

## A card without a face. Add it to the scene, and give it back with recycle(), or free it.
func create() -> CardNode:
	return _pool.pop_back() if _pool else card_scene.instantiate() as CardNode

## Takes a card out of the scene for reuse.
func recycle(card: CardNode) -> void:
	if card.get_parent() != null: card.get_parent().remove_child(card)
	(card as Card).reset()
	if _pool.size() < pool_size: _pool.append(card)
	else: card.queue_free()

## await. Loads illustrations ahead of time.
func preload_art(slugs: PackedStringArray) -> void:
	for slug in slugs: _request(slug)
	for slug in slugs: await _load(slug)

## await. True while there is something to print or to load.
func settle() -> void:
	while _busy > 0 or CardArt.in_work > 0 or not _jobs[0].is_empty() or not _jobs[1].is_empty(): await get_tree().process_frame

## Mana gem for the interface, `size` pixels high. See CardGlyphs.
static func glyph(symbol: String, size: float) -> Texture2D:
	return CardGlyphs.gem(symbol, size)

# --- illustrations

## Slugs come from card data, which is untrusted: only plain file names are opened.
func _legal(slug: String) -> bool:
	if slug not in _known: _known[slug] = _slug.search(slug) != null and ResourceLoader.exists(ART + slug + ".webp") and ResourceLoader.exists(ART + slug + ".d.webp")
	return _known[slug]

func _request(slug: String) -> void:
	if not _legal(slug) or slug in _loading or _arts.find(slug) != null: return
	_request_files(slug)

func _load(slug: String) -> CardArt:
	if not _legal(slug): return null
	var known: CardArt = _arts.find(slug)
	if known != null: return known
	if slug in _loading:
		var other: Job = _loading[slug]
		await other.done
		return _arts.find(slug)
	var job := Job.new()
	_loading[slug] = job
	_busy += 1
	_request_files(slug)
	var made := CardArt.new()
	var files: Array[Texture2D] = []
	for file: String in [slug + ".webp", slug + ".d.webp"]:
		while ResourceLoader.load_threaded_get_status(ART + file) == ResourceLoader.THREAD_LOAD_IN_PROGRESS: await get_tree().process_frame
		files.append(ResourceLoader.load_threaded_get(ART + file))
		_asked.erase(ART + file)
	made.picture = PrintedTexture.copy(files[0], true)
	made.depth = PrintedTexture.copy(files[1])
	var cells := "res://cards/cells/%s.png" % slug
	made.generic_cells = not ResourceLoader.exists(cells)
	made.cells = generic_cells if made.generic_cells else load(cells)
	_arts.keep(slug, made)
	_loading.erase(slug)
	_busy -= 1
	job.done.emit()
	return made

func _request_files(slug: String) -> void:
	for file: String in [slug + ".webp", slug + ".d.webp"]:
		if ART + file in _asked: continue
		ResourceLoader.load_threaded_request(ART + file)
		_asked[ART + file] = true

func _art_key(face: CardFace) -> Variant:
	if _legal(face.art): return face.art
	return [face.art, face.name, CardPalette.hues(face), face.types, face.power, face.toughness, "flying" in face.text.to_lower()]

## The illustration of a face when it is in memory, or null.
func art_now(face: CardFace) -> CardArt:
	return _arts.find(_art_key(face))

## await. The illustration of a face. Cards without one get a small painting in their colors.
func art(face: CardFace) -> CardArt:
	var known := art_now(face)
	if known != null: return known
	if _legal(face.art): return await _load(face.art)
	_busy += 1
	var made := await painter.paint(face)
	made.cells = generic_cells
	made.generic_cells = true
	_arts.keep(_art_key(face), made)
	_busy -= 1
	return made

# --- printing

static func _ink_key(face: CardFace) -> Array:
	return [face.name, face.cost, face.colors, face.types, face.text, face.flavor, face.type_line, face.has_stats, face.power, face.toughness, face.base_power, face.base_toughness,
		face.loyalty, face.rarity, face.style, face.land_color, face.token]

## Both print and look the same.
static func same(a: CardFace, b: CardFace) -> bool:
	return a.art == b.art and a.foil == b.foil and _ink_key(a) == _ink_key(b)

static func tile_key(face: CardFace, status: CardStatus) -> Array:
	return [face.name, face.colors, face.land_color, face.types, face.has_stats, face.power, face.toughness, face.base_power, face.base_toughness,
		face.loyalty, face.token, status.damage, status.keywords, status.counters]

## await. Frame, text and symbols of the full card.
func ink(face: CardFace) -> Texture2D:
	return await _print(0, _inks, _ink_key(face), face, null)

## await. Name, numbers and marks of the battlefield tile.
func tile(face: CardFace, status: CardStatus) -> Texture2D:
	return await _print(1, _tiles, tile_key(face, status), face, status)

func _print(queue: int, cache: PrintCache, key: Array, face: CardFace, status: CardStatus) -> Texture2D:
	var known: Texture2D = cache.find(key)
	if known != null: return known
	key = key.duplicate(true)
	var job: Job = _jobs[queue].get(key)
	if job == null:
		job = Job.new()
		job.key = key
		job.face = face
		job.status = CardStatus.new()
		if status != null:
			job.status.damage = status.damage
			job.status.keywords = status.keywords.duplicate()
			job.status.counters = status.counters.duplicate()
		_jobs[queue][key] = job
	await job.done
	return job.result

func _run(lanes: Array[PrintLane], queue: int, cache: PrintCache) -> void:
	for lane in lanes:
		if lane.busy: continue
		for job: Job in _jobs[queue].values():
			if job.result != null or job.key == null: continue
			var key: Variant = job.key
			job.key = null
			_finish(lane, queue, cache, key, job)
			break

func _finish(lane: PrintLane, queue: int, cache: PrintCache, key: Variant, job: Job) -> void:
	job.result = await lane.print_face(job.face, job.status)
	cache.keep(key, job.result)
	_jobs[queue].erase(key)
	job.done.emit()
	if _busy == 0 and _jobs[0].is_empty() and _jobs[1].is_empty(): settled.emit()

## Height, metal and frosted glass of a frame.
static func relief(face: CardFace) -> Texture2D:
	var name := "%s_%s" % [face.style if face.style in STYLES else "standard", PrintSheet.layout_of(face)]
	if name not in _reliefs: _reliefs[name] = load("res://cards/relief/%s.png" % name)
	return _reliefs[name]

# --- pictures for the interface

## await. A whole card as a flat picture, drawn by the shader that the table uses.
func portrait(face: CardFace, width: int) -> Texture2D:
	width = clampi(width, 32, 1024)
	var key := [width, face.art, face.foil, _ink_key(face)]
	var known: Texture2D = _portraits.find(key)
	if known != null: return known
	key = key.duplicate(true)
	var shown := await art(face)
	if face.style == "glass": await shown.cut_glass()
	var printed := await ink(face)
	known = _portraits.find(key)
	if known != null: return known
	var made := await portrait_lane.shoot(face, width, shown, printed)
	_portraits.keep(key, made)
	return made
