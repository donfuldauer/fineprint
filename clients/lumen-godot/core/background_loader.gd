# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name BackgroundLoader
## Loads files with pictures beside the game. Without a display it loads them when they are taken,
## because the renderer that Godot then has fails when two threads make textures.

static func request(path: String) -> Error: return OK if _bare() else ResourceLoader.load_threaded_request(path)
static func is_busy(path: String) -> bool: return not _bare() and ResourceLoader.load_threaded_get_status(path) == ResourceLoader.THREAD_LOAD_IN_PROGRESS

## The file, once for each request. Waits for it when it is still busy.
static func take(path: String) -> Resource: return load(path) if _bare() else ResourceLoader.load_threaded_get(path)

static func _bare() -> bool: return DisplayServer.get_name() == "headless"
