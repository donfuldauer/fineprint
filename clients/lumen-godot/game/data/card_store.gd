# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardStore
extends RefCounted
## The imported cards that the next start opens again, in a folder beside the settings. Every file is
## named after its content, and the index names the files that belong together. It is written last, so
## what a crash leaves is either the old state or recognizably damaged.

const INDEX := "index.json"
const MOST_INDEX := 16 * 1024
const MOST_RECEIPT := 64 * 1024 * 1024

static func folder() -> String: return SaveFile.path.get_basename() + ".cards"

## Something is remembered, whether or not it can still be read.
static func exists() -> bool: return DirAccess.dir_exists_absolute(folder())

## Remembers a collection instead of the one before. False when there is no room or no permission.
static func keep(collection: Collection) -> bool:
	var receipt := collection.receipt.to_utf8_buffer()
	# Without its receipt a database only takes longer to open.
	if receipt.size() > MOST_RECEIPT: receipt.clear()
	var texts := collection.texts.to_utf8_buffer()
	var index := {"label": collection.label, "database": _digest(collection.database), "decks": _hash(texts), "receipt": _hash(receipt)}
	DirAccess.make_dir_recursive_absolute(folder())
	var done := _write(index.database + ".fpdb", collection.database) and _write(index.decks + ".json", texts) \
		and _write(index.receipt + ".receipt", receipt) and _write(INDEX, JSON.stringify(index).to_utf8_buffer())
	_sweep()
	return done

## { label, database, texts, receipt }, or empty when anything is missing or damaged. The engine checks
## the content of the database itself.
static func read() -> Dictionary:
	var index := _index()
	if index.is_empty(): return {}
	var at := _files(index)
	for i in at.size(): if not FileAccess.file_exists(at[i]) or FileAccess.get_size(at[i]) > [Collection.MOST_DATABASE, Collection.MOST_DECKS, MOST_RECEIPT][i]: return {}
	var database := FileAccess.get_file_as_bytes(at[0])
	var texts := FileAccess.get_file_as_bytes(at[1])
	var receipt := FileAccess.get_file_as_bytes(at[2])
	if _digest(database) != index.database or _hash(texts) != index.decks or _hash(receipt) != index.receipt: return {}
	return {"label": index.label, "database": database, "texts": texts.get_string_from_utf8(), "receipt": receipt.get_string_from_utf8()}

## False when something could not be deleted.
static func forget() -> bool:
	if not exists(): return true
	# The index goes first: without it nothing opens any more.
	DirAccess.remove_absolute(folder().path_join(INDEX))
	for file in DirAccess.get_files_at(folder()): DirAccess.remove_absolute(folder().path_join(file))
	return DirAccess.remove_absolute(folder()) == OK

static func _index() -> Dictionary:
	var path := folder().path_join(INDEX)
	if not FileAccess.file_exists(path) or FileAccess.get_size(path) > MOST_INDEX: return {}
	var reader := JSON.new()
	if reader.parse(FileAccess.get_file_as_string(path)) != OK or not reader.data is Dictionary: return {}
	var data: Dictionary = reader.data
	# These become names of files.
	for key: String in ["database", "decks", "receipt"]: if not data.get(key) is String or data[key].length() != 64 or not data[key].is_valid_hex_number(): return {}
	return {"label": data.label.left(60) if data.get("label") is String else "", "database": data.database, "decks": data.decks, "receipt": data.receipt}

static func _files(index: Dictionary) -> PackedStringArray:
	return [folder().path_join(index.database + ".fpdb"), folder().path_join(index.decks + ".json"), folder().path_join(index.receipt + ".receipt")]

## Deletes what the index doesn't name: an older collection, or what a failed attempt left.
static func _sweep() -> void:
	if not exists(): return
	var index := _index()
	if index.is_empty():
		forget()
		return
	var wanted := _files(index)
	for file in DirAccess.get_files_at(folder()):
		var path := folder().path_join(file)
		if file != INDEX and path not in wanted: DirAccess.remove_absolute(path)

static func _write(name: String, bytes: PackedByteArray) -> bool:
	var path := folder().path_join(name)
	var file := FileAccess.open(path + ".new", FileAccess.WRITE)
	if file == null: return false
	var done := bytes.is_empty() or file.store_buffer(bytes)
	file.close()
	# A full disk may only show after closing.
	return done and FileAccess.get_size(path + ".new") == bytes.size() and DirAccess.rename_absolute(path + ".new", path) == OK

## The digest that a database carries in its head.
static func _digest(database: PackedByteArray) -> String: return database.slice(5, 37).hex_encode()

static func _hash(bytes: PackedByteArray) -> String:
	var context := HashingContext.new()
	context.start(HashingContext.HASH_SHA256)
	if bytes: context.update(bytes)
	return context.finish().hex_encode()
