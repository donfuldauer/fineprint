# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

"""REQ-NFR-002. Test the C chooser, seat privacy and the shared demo policy."""
import json
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from mode_matrix import DUELS, exercise


def run(exe, *args, commands="", success=True):
    process = subprocess.run(
        [str(exe), *args], input=commands, encoding="utf-8", stdout=subprocess.PIPE
    )
    assert (process.returncode == 0) == success
    return process.stdout.splitlines()


def check_seats(client):
    formats = run(client, "--list")
    assert formats
    for mode in DUELS:
        for seat in (1, 2):
            args = [
                "--random", "--format", mode, "--human", str(seat),
                "--db", "target/demo/demo.fpdb", "--decks", "target/demo/decks.json"
            ]
            lines = run(client, *args, commands='{"keepHand":{"bottom":[]}}\nconcede\n')
            views = [json.loads(line.split("Your view ")[1])
                     for line in lines if "Your view " in line]
            assert len(views) == 2
            for view in views:
                assert view["viewerId"] == f"PLAYER_{seat}"
                hands = view["zones"]["hands"]
                assert all(card["hidden"] for card in hands[f"PLAYER_{3-seat}"])
                assert any(card.get("cardDefId") for card in hands[f"PLAYER_{seat}"])
            result = json.loads(lines[-2].split("Result ")[1])
            assert result["losers"] == [seat] and result["reason"] == "Concede"
            print(mode, seat, lines[-1])
    run(client, "--human", "all", success=False)
    run(client, "--seed", "18446744073709551616", success=False)
    run(client, "--human", "0", success=False)
    run(client, "--format", "unknown", success=False)


def check_game(client, cli):
    expected = run(cli, "--seed", "42")
    actual = run(client, "--seed", "42")
    assert expected[-1].startswith("Hash 0x") and expected[-1] == actual[-1]
    assert json.loads(actual[-2].removeprefix("Result "))["reason"] == "StateBasedAction"
    assert len(actual) > 2 and all(
        json.loads(line.removeprefix("Event "))["type"] for line in actual[:-2]
    )
    print(*actual[-2:], sep="\n")


if __name__ == "__main__":
    exe = Path(sys.argv[1])
    check_seats(exe)
    if len(sys.argv) > 2:
        check_game(exe, Path(sys.argv[2]))

    exercise([str(exe)], "c")
