# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

"""REQ-TEST-001, REQ-CORE-006. Compare actual C and .NET results to Linux Rust."""
import json
import subprocess
import sys
from pathlib import Path


def verify(case, result):
    if (result["session"] is None or result["drift"] != []
            or result["stateHash"] != case["hash"]
            or result["appliedActions"] != case["actions"] or case["actions"] <= 0):
        raise ValueError(f'{case["name"]} replay mismatch: {result}, expected {case}')


def main(root, c_program, assembly):
    manifest = json.loads((root / "manifest.json").read_bytes())
    cases = manifest["cases"]
    names = ["bot", "bot-max", "timeout-concede", "timeout-deckout"]
    if root.name == "matrix":
        modes = manifest["modes"]
        if not modes or len(set(modes)) != len(modes) or "multiplayer" not in modes:
            raise ValueError("invalid mode registry")
        names = ["play-" + mode for mode in modes] + ["leave-" + str(i) for i in range(1, 5)]
        if sorted(case["name"] for case in cases) != sorted(names):
            raise ValueError("incomplete mode corpus")
    elif [case["name"] for case in cases] != names:
        raise ValueError("unexpected corpus or missing case")
    cards = root / "register.json"
    cards.write_text(json.dumps([manifest["cards"]]), encoding="utf-8")
    for cmd in ([c_program], ["dotnet", assembly]):
        for case in cases:
            replay = root / (case["name"] + ".fpreplay")
            lines = subprocess.check_output([*cmd, cards, replay]).splitlines()
            registration, result, end = map(json.loads, lines)
            if registration["rejected"] or len(registration["accepted"]) != len(manifest["cards"]):
                raise ValueError(registration)
            verify(case, result)
            if root.name == "matrix" and end != {k: case[k] for k in ("winners", "losers", "reason")}:
                raise ValueError(f"{case['name']} terminal result mismatch: {end}")
            print(cmd[0], case["name"], result["stateHash"])


if __name__ == "__main__":
    main(Path(sys.argv[1]), *sys.argv[2:])
