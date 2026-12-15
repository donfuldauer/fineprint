# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

"""REQ-NFR-002: compare demo outcome with the shared native parity executable."""

import json
from pathlib import Path

reference = json.loads(Path("target/demo/reference.json").read_text(encoding="utf-8"))
events = Path("game.jsonl").read_text(encoding="utf-8").splitlines()
if len(events) < 2 or not all(json.loads(e).get("type") for e in events[:-1]):
    raise SystemExit("Missing event stream")
actual = json.loads(events[-1])
if actual != reference:
    raise SystemExit(f"Expected {reference}, got {actual}")
print(actual)
