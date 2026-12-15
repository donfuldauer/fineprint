# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

"""REQ-API-002, REQ-NET-002, REQ-NET-003. From repo root after cargo xtask demo-db."""
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mode_matrix import DUELS, exercise


def cli(*args, commands=""):
    return subprocess.run(
        [sys.argv[1], *args], input=commands, stdout=subprocess.PIPE,
        encoding="utf-8", check=True
    ).stdout


def seats():
    for mode in DUELS:
        for seat, own, other in [(1, 121, 128), (2, 128, 121)]:
            output = cli(
                "--human", str(seat), "--format", mode,
                "--db", "target/demo/demo.fpdb", "--decks", "target/demo/decks.json",
                commands=f"inspect {other}\ninspect OBJ_{own}\nexplain-legality 0\nview\n0\nconcede\n",
            )
            assert f"PLAYER_{seat} • Your hand" in output
            assert f"PLAYER_{3-seat} • Your hand" not in output
            assert "Inspection: None" in output and "Inspection: Some(" in output
            assert "legal: true" in output
            assert '"viewerId": "PLAYER_' + str(seat) + '"' in output
            assert '"type":"ChoiceMadeEvent","playerId":"PLAYER_' + str(seat) + '"' in output
            assert f"losers: [PlayerId({seat})], reason: Concede" in output
            print(mode, seat, "ok")


if __name__ == "__main__":
    seats()
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp) / "match.replay"
        game = cli("--seed", "42", "--save", path)
        assert "Event " in game and "reason: StateBasedAction" in game
        replay = cli("--load", path)
        assert game.splitlines()[-2:] == replay.splitlines()[-2:]
        print(*game.splitlines()[-2:], sep="\n")

    exercise([sys.argv[1]], "rust")
