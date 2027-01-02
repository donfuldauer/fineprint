# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Collection
extends RefCounted
## A card database with its decks, ready to play: the engine that loaded it and its formats.

signal advanced(progress: UiTypes.ImportProgress)

const DATABASE := "res://shared/data/lumen.fpdb"
const PACK := "res://shared/data/lumen.json"
const FORMATS: Formats = preload("res://game/data/formats.tres")
const MOST_DATABASE := 256 * 1024 * 1024
const MOST_DECKS := CardPack.MOST_BYTES
const DAMAGED := "The kept files are damaged."
## The first and the last step. The engine's own are between them.
const FILES := "Reading the files"
const DECKS := "Checking your decks"
const WORDS: Dictionary[String, String] = {"VERIFY": "Checking the file", "READ": "Reading the cards", "CHECK": "Checking the cards",
	"TRY": "Trying out the cards", "FINISH": "Adding the cards"}
## Milliseconds that the engine reads before it tells how far it is.
const SLICE := 200
## Questions to the engine between two looks at `cancelled`.
const AT_ONCE := 16

## Why it could not be opened. Empty when all is well.
var problem := ""
var label := ""
var showcase := false
var pack: CardPack
var host: LumenHost
var formats: Array[UiTypes.FormatInfo] = []
## Stops opening as soon as the engine has answered. Everything is closed then.
var cancelled := false
## What CardStore keeps, until `drop_files`.
var database := PackedByteArray()
var texts := ""
## Of the engine, for the next time that it reads this database. Empty when there is none.
var receipt := ""
## Names the saved decks. Updated cards keep the one that they had.
var home := ""
## Cards that this version of the engine can't use without a card update.
var aside := 0
## { replaced, added, current, kept } of the card update that it was opened with, or empty.
var changes := {}
## Names of the engine for its steps.
var _steps: Array = WORDS.keys()
var _table := {}

## await. The cards that come with the game. `parent` holds the engine.
func open_showcase(parent: Node) -> void:
	label = "Showcase set"
	showcase = true
	texts = FileAccess.get_file_as_string(PACK)
	database = FileAccess.get_file_as_bytes(DATABASE)
	if texts == "" or database.is_empty():
		problem = "The cards are missing. Run tools/sync.mjs first."
		return
	await _open(parent)
	drop_files()

## await. Files of the player, which are untrusted. Sizes are checked before anything is read.
func open_files(parent: Node, database_path: String, decks_path: String) -> void:
	label = CardPack.words(database_path.get_file().get_basename()).left(60)
	await _tell_files(parent)
	if cancelled: return
	if not FileAccess.file_exists(database_path) or not FileAccess.file_exists(decks_path): problem = "These files cannot be read."
	elif FileAccess.get_size(database_path) > MOST_DATABASE or FileAccess.get_size(decks_path) > MOST_DECKS: problem = "These files are too large."
	else:
		texts = FileAccess.get_file_as_bytes(decks_path).get_string_from_utf8()
		database = FileAccess.get_file_as_bytes(database_path)
		await _open(parent)

## await. What CardStore kept of an earlier import. It is as untrusted as any file. Answers the receipt
## that was with it.
func open_kept(parent: Node) -> String:
	await _tell_files(parent)
	if cancelled: return ""
	var kept := CardStore.read()
	if kept.is_empty():
		problem = DAMAGED
		return ""
	_take(kept)
	await _open(parent, kept.receipt)
	return kept.receipt

## await. The cards that CardStore keeps, with a card update of the player, which is untrusted.
func open_update(parent: Node, path: String) -> void:
	await _tell_files(parent)
	if cancelled: return
	var kept := CardStore.read()
	if kept.is_empty(): problem = "This device did not keep your cards, so they cannot be updated. Import the whole database instead."
	elif not FileAccess.file_exists(path): problem = "This file cannot be read."
	elif FileAccess.get_size(path) > MOST_DATABASE: problem = "This file is too large."
	else:
		_take(kept)
		await _open(parent, kept.receipt, FileAccess.get_file_as_bytes(path))

func _take(kept: Dictionary) -> void:
	label = kept.label
	texts = kept.texts
	database = kept.database
	home = kept.home

func drop_files() -> void:
	database = PackedByteArray()
	texts = ""

func close() -> void:
	if is_instance_valid(host): host.queue_free()
	host = null

## `given` is the receipt of an earlier import, and only ever comes from CardStore.
func _open(parent: Node, given := "", update := PackedByteArray()) -> void:
	pack = CardPack.parse(texts)
	problem = pack.problem
	if problem: return
	host = LumenHost.new()
	host.name = "Engine"
	parent.add_child(host, true)
	var reply: LumenReply = await host.wait(host.begin_database(database, given))
	if update and reply.ok() and not cancelled: reply = await _update(update)
	if problem: return close()
	while reply.ok() and not cancelled and not reply.value.has("formats"):
		var now: Dictionary = reply.value
		_steps = now.steps
		_tell(WORDS.get(now.step, ""), now.done, now.total, "bytes" if now.step == "VERIFY" else "cards")
		reply = await host.wait(host.work_database(SLICE))
	problem = reply.error
	if problem == "" and not cancelled:
		if reply.value.receipt is String: receipt = reply.value.receipt
		aside = reply.value.aside
		_steps = reply.value.steps
		_tell(DECKS)
		await _find_formats(reply.value.formats)
	if problem or cancelled: close()
	else:
		if home == "": home = CardStore.digest(database)
		pack.load_decks(SaveFile.path + "." + home + ".decks.json")
		await _check_saved()

## await. Changes the database before the engine reads it. Answers where the import stands.
func _update(update: PackedByteArray) -> LumenReply:
	var reply: LumenReply = await host.wait(host.update_database(update))
	if not reply.ok() or cancelled: return reply
	changes = reply.value.update
	if changes.replaced + changes.added == 0:
		problem = "This update is for other versions of your cards, so nothing was changed." if changes.kept else "Your cards already have this update."
		return reply
	var bytes: LumenReply = await host.wait(host.pending_database())
	if not bytes.ok(): return bytes
	database = bytes.value
	return reply

## await. The engine may think otherwise than when a deck was saved.
func _check_saved() -> void:
	var pairs: Array = []
	var saved := pack.saved_decks()
	for row in saved: pairs.append([row[0], [row[1].deck]])
	var accepted := await _accepts(pairs)
	for i in accepted.size(): saved[i][1].unfinished = not accepted[i]

## await. Tells it before the game stops for the files.
func _tell_files(parent: Node) -> void:
	_tell(FILES)
	for i in 2: await parent.get_tree().process_frame
	# The game was closed meanwhile.
	if not is_instance_valid(parent) or not parent.is_inside_tree(): cancelled = true

func _tell(step: String, done := 0, total := 0, unit := "") -> void:
	if cancelled: return
	var out := UiTypes.ImportProgress.new()
	out.steps.append(FILES)
	for id: String in _steps: if id in WORDS: out.steps.append(WORDS[id])
	out.steps.append(DECKS)
	out.current = maxi(out.steps.find(step), 0)
	out.done = done
	out.total = total
	out.unit = unit
	advanced.emit(out)

## await. What the engine can't do yet, by card id, for those of the cards that it doesn't fully know.
func card_gaps(ids: PackedStringArray) -> Dictionary:
	if host == null or ids.is_empty(): return {}
	var reply: LumenReply = await host.wait(host.card_gaps(ids))
	return reply.value if reply.ok() else {}

## await. The same for every card of the decks of a match.
func deck_gaps(format: String, choices: PackedInt32Array) -> Dictionary: return await gaps_of(pack.seat_decks(format, choices))

func gaps_of(decks: Array[Dictionary]) -> Dictionary:
	var ids := {}
	for deck in decks:
		for c: Dictionary in deck.main + deck.get("sideboard", []): ids[c.cardDefId] = true
		for id: String in deck.get("commandZone", []): ids[id] = true
	return await card_gaps(PackedStringArray(ids.keys()))

## await. Learns what the cards call the subtypes that the engine knows by other names.
func learn_kinds() -> void:
	if pack.kinds or host == null: return
	var samples := pack.kind_samples()
	if samples.is_empty(): return
	var reply: LumenReply = await host.wait(host.card_kinds(samples))
	if reply.ok(): pack.kinds.assign(reply.value)

## await. Legality and status of every card. Empty when the engine can't tell.
func card_table() -> Dictionary:
	if _table.is_empty() and host != null:
		var reply: LumenReply = await host.wait(host.card_catalog())
		if reply.ok(): _table = reply.value
	return _table

func inspect_deck(format: String, deck: Dictionary) -> Dictionary:
	var reply: LumenReply = await host.wait(host.inspect_deck(format, deck))
	if reply.error: return {"error": reply.error}
	return reply.value

func import_list(text: String) -> Dictionary:
	return host.parse_deck_list(text, JSON.stringify(pack.cards))

## Lists every format, those that take the supplied decks first. The others keep only the decks that
## fit, and may start without any.
func _find_formats(offered: Array) -> void:
	var asked: Array[UiTypes.FormatInfo] = []
	var lists: Array = []
	for f: Dictionary in offered:
		# A computer match in this mode runs for thousands of decisions with the showcase decks.
		if showcase and f.id == "subgame": continue
		var found := pack.decks_for(f.id)
		var seats := PackedInt32Array()
		for i: int in f.min: seats.append(found.defaults[i] if i < found.defaults.size() else i % (found.decks as Array).size())
		asked.append(FORMATS.describe(f.id, f.min, f.max, f.size))
		lists.append([f.id, pack.seat_decks(f.id, seats)])
	var accepted := await _accepts(lists)
	if cancelled: return
	var ready: Array[UiTypes.FormatInfo] = []
	var others: Array[UiTypes.FormatInfo] = []
	var single: Array = []
	var origin: Array = []
	for i in asked.size():
		var id := asked[i].id
		if not accepted[i]:
			others.append(asked[i])
			for d: UiTypes.DeckListing in pack.decks_for(id).decks:
				single.append([id, [d.deck]])
				origin.append(d)
		elif id == pack.format_id: ready.push_front(asked[i])
		else: ready.append(asked[i])
	accepted = await _accepts(single)
	if cancelled: return
	for f in others: pack.fit[f.id] = [] as Array[UiTypes.DeckListing]
	for i in single.size(): if accepted[i]: pack.fit[single[i][0]].append(origin[i])
	formats = ready
	formats.append_array(others)
	if formats.is_empty(): problem = "This card database offers no format."

## await. Asks for many [format, decks] pairs at once and collects the answers.
func _accepts(pairs: Array) -> Array[bool]:
	var answers := {}
	var note := func(id: int, value: Variant, error: String) -> void: answers[id] = error == "" and value == true
	host.replied.connect(note)
	var ids: Array[int] = []
	for pair: Array in pairs:
		ids.append(host.valid(pair[0], pair[1]))
		if ids.size() % AT_ONCE and ids.size() < pairs.size(): continue
		await host.wait(ids[-1])
		if cancelled: break
	host.replied.disconnect(note)
	var out: Array[bool] = []
	for id in ids: out.append(answers.get(id, false))
	return out
