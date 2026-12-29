# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Collection
extends RefCounted
## A card database with its decks, ready to play: the engine that loaded it and its formats.

const DATABASE := "res://shared/data/lumen.fpdb"
const PACK := "res://shared/data/lumen.json"
const FORMATS: Formats = preload("res://game/data/formats.tres")
const MOST_DATABASE := 256 * 1024 * 1024
const MOST_DECKS := CardPack.MOST_BYTES

## Why it could not be opened. Empty when all is well.
var problem := ""
var label := ""
var showcase := false
var pack: CardPack
var host: LumenHost
var formats: Array[UiTypes.FormatInfo] = []

## await. The cards that come with the game. `parent` holds the engine.
func open_showcase(parent: Node) -> void:
	label = "Showcase set"
	showcase = true
	var texts := FileAccess.get_file_as_string(PACK)
	var database := FileAccess.get_file_as_bytes(DATABASE)
	if texts == "" or database.is_empty():
		problem = "The cards are missing. Run tools/sync.mjs first."
		return
	await _open(parent, texts, database)

## await. Files of the player, which are untrusted. Sizes are checked before anything is read.
func open_files(parent: Node, database: String, decks: String) -> void:
	label = CardPack.words(database.get_file().get_basename()).left(60)
	if not FileAccess.file_exists(database) or not FileAccess.file_exists(decks): problem = "These files cannot be read."
	elif FileAccess.get_size(database) > MOST_DATABASE or FileAccess.get_size(decks) > MOST_DECKS: problem = "These files are too large."
	else: await _open(parent, FileAccess.get_file_as_bytes(decks).get_string_from_utf8(), FileAccess.get_file_as_bytes(database))

func close() -> void:
	if is_instance_valid(host): host.queue_free()
	host = null

func _open(parent: Node, texts: String, database: PackedByteArray) -> void:
	pack = CardPack.parse(texts)
	problem = pack.problem
	if problem: return
	host = LumenHost.new()
	host.name = "Engine"
	parent.add_child(host, true)
	var reply: LumenReply = await host.wait(host.load_database(database))
	problem = reply.error
	if problem == "": await _find_formats(reply.value.formats)
	if problem: close()
	else: pack.load_decks(SaveFile.path + "." + database.slice(5, 37).hex_encode() + ".decks.json")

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
		asked.append(FORMATS.describe(f.id, f.min, f.max))
		lists.append([f.id, pack.seat_decks(f.id, seats)])
	var accepted := await _accepts(lists)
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
	for f in others: pack.fit[f.id] = [] as Array[UiTypes.DeckListing]
	for i in single.size(): if accepted[i]: pack.fit[single[i][0]].append(origin[i])
	formats = ready
	formats.append_array(others)
	if formats.is_empty(): problem = "This card database offers no format."

## await. Asks for all [format, decks] pairs at once and collects the answers.
func _accepts(pairs: Array) -> Array[bool]:
	var answers := {}
	var note := func(id: int, value: Variant, error: String) -> void: answers[id] = error == "" and value == true
	host.replied.connect(note)
	var ids: Array[int] = []
	for pair: Array in pairs: ids.append(host.valid(pair[0], pair[1]))
	if ids: await host.wait(ids[-1])
	host.replied.disconnect(note)
	var out: Array[bool] = []
	for id in ids: out.append(answers.get(id, false))
	return out
