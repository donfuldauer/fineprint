# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## One of the players.

var _keys: Array[String] = []

func _build() -> void:
	title("Choose a player")
	origin()
	for id: int in payload.players: _keys.append(player_key(id))
	var named := names(_keys)
	var box := list("Players")
	for i in _keys.size():
		var o := option(named[_keys[i]], _go.bind(i), _keys[i], "person")
		o.face = null
		box.add_child(row(o))

func _go(i: int) -> void: submit({"submitPlayer": {"player": payload.players[i]}})
func _on_pick(key: String) -> bool:
	if key in _keys: _go(_keys.find(key))
	return key in _keys
func _halos() -> Dictionary:
	var out := {}
	for k in _keys: out[k] = "target"
	return out
