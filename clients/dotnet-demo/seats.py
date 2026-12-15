# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

"""REQ-NFR-002. Exercise both private seats through the installed demo."""
import json
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mode_matrix import DUELS, exercise

demo = ["dotnet", sys.argv[1]]
for mode in DUELS:
    for seat in (1, 2):
        output = subprocess.run(
            [*demo, "--human", str(seat), "--format", mode],
            input="view\n\nconcede\n", text=True, capture_output=True, check=True,
            timeout=60,
        ).stdout.splitlines()
        view = json.loads(next(line.split("> ", 1)[1] for line in output if "> {" in line))
        me = f"PLAYER_{seat}"
        hands = view["zones"]["hands"]
        assert view["viewerId"] == me and hands[me]
        assert all(not card["hidden"] for card in hands[me])
        other = hands[f"PLAYER_{3 - seat}"]
        assert other and all(card["hidden"] and not card.get("cardDefId") for card in other)
        outcome = json.loads(output[-1].split("> ")[-1])
        assert outcome["result"]["losers"] == [seat] and outcome["decisions"] > 2
        print(mode, me, "private hand, keep and concede passed")

exercise(demo, "dotnet")
