# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name LaunchOptions
extends RefCounted
## Options after "--" on the command line, equal to those of the web address of the web version:
##   godot --path . -- watch seed=300 decks=1,3 skip=330 quality=low
## `a=1&b=2` in one argument works too, which is how tools/shot.sh passes them.
##
## watch     computer players start at once, with a line on the console for every turn
##          format=, decks=0,1, place=   what they play, and where. best=3 plays the first of up to three games
## seed=     of every match                    skip=n     opens a watched match at its n-th decision
## quality=  not saved                         ratio=     most pixels per point, for slow renderers
## steps=n   the clock runs n times as fast    quit=n     closes the window after n seconds, or
##                                             quit=end when the match is over, or
##                                             quit=turn2 as the second turn begins (with watch)
## warm      prepares as much behind the loading screen as on a first start

var _values: Dictionary[String, String] = {}

static func read(args := OS.get_cmdline_user_args()) -> LaunchOptions:
	var options := LaunchOptions.new()
	for arg in args:
		for pair in arg.split("&", false): options._values[pair.get_slice("=", 0).lstrip("-")] = pair.get_slice("=", 1) if "=" in pair else ""
	return options

func has(name: String) -> bool: return name in _values
func text(name: String, otherwise := "") -> String: return _values.get(name, otherwise)
func number(name: String, otherwise := 0.0) -> float:
	var value: String = _values.get(name, "")
	return value.to_float() if value.is_valid_float() else otherwise
func whole(name: String, otherwise := 0) -> int:
	var value: String = _values.get(name, "")
	return value.to_int() if value.is_valid_int() else otherwise
