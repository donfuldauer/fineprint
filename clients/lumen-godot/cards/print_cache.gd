# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PrintCache
extends RefCounted
## Shares textures by key. Users hold them by reference, so a texture lives as long as a card shows
## it. The last ones used stay warm up to a limit.

var _all := {}
var _warm := []
var _limit := 0

func _init(limit: int) -> void:
	_limit = limit

func find(key: Variant) -> Variant:
	var held: WeakRef = _all.get(key)
	var value: Variant = held.get_ref() if held != null else null
	if value != null: _touch(value)
	return value

func keep(key: Variant, value: RefCounted) -> void:
	_all[key] = weakref(value)
	_touch(value)
	if _all.size() < _limit * 8: return
	for old: Variant in _all.keys(): if (_all[old] as WeakRef).get_ref() == null: _all.erase(old)

func clear() -> void:
	_all.clear()
	_warm.clear()

func _touch(value: RefCounted) -> void:
	_warm.erase(value)
	_warm.append(value)
	if _warm.size() > _limit: _warm.pop_front()
