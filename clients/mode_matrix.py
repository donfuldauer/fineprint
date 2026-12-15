# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

"""REQ-NFR-003. Mixed tables in every native demo with the installed engine."""
import json
from pathlib import Path
import subprocess
import sys

DUELS = ("standard", "pioneer", "modern", "legacy", "vintage")


def modes(client):
    listing = subprocess.check_output([*client, "--list"], encoding="utf-8")
    ids = [line.split()[0] for line in listing.splitlines()]
    assert set(DUELS) <= set(ids)
    pack = json.loads(Path("target/demo/decks.json").read_text(encoding="utf-8"))
    return {mode: len(pack["byFormat"].get(mode, pack["decks"]))
            for mode in ids if mode not in DUELS}


def exercise(client, kind):
    """Submit the opening decision, then inspect the next decision for each seat.

    Intentional EOF at the second prompt avoids playing a full bot match with
    a disconnected human. Full-match parity is separate from this input test.
    """
    for mode, count in modes(client).items():
        for seat in range(1, count + 1):
            command = [*client, "--human", str(seat), "--format", mode, "--players", str(count)]
            result = subprocess.run(command, input="\n" if kind == "c" else "view\n\nview\n",
                                    capture_output=True, encoding="utf-8")
            assert result.returncode != 0, (mode, seat)
            if kind == "c":
                assert "Missing or too long response" in result.stderr, result.stderr
            elif kind == "rust":
                assert "input closed" in result.stderr, result.stderr
            else:
                assert "input closed" in result.stderr.lower(), result.stderr
            delimiter = "Your view " if kind == "c" else "> "
            records = [json.JSONDecoder().raw_decode(chunk)[0]
                       for chunk in result.stdout.split(delimiter) if chunk.startswith("{")]
            # .NET emits an event on the answer prompt's line before the next view.
            views = [record for record in records if "viewerId" in record or "zones" in record]
            assert all(record in views or (kind == "dotnet" and record.get("type"))
                       for record in records)
            assert len(views) == 2, (mode, seat, result.stdout[-500:])
            for view in views:
                viewer = f"PLAYER_{seat}"
                assert len(view["players"]) == count and view["viewerId"] == viewer
                hands = view["zones"]["hands"]
                assert hands[viewer] and all(card.get("cardDefId") for card in hands[viewer])
                assert set(hands) == {f"PLAYER_{index}" for index in range(1, count + 1)}
                # CR 810.5 allows the partner in each adjacent pair to review this hand.
                partner = f"PLAYER_{((seat - 1) ^ 1) + 1}" if mode == "two-headed-giant" else None
                for other, hand in hands.items():
                    if other == partner:
                        assert hand and all(card.get("cardDefId") for card in hand)
                    elif other != viewer:
                        assert all(card.get("hidden") and not card.get("cardDefId") for card in hand)
            print(kind, mode, seat, "private response passed")


def play(client, mode):
    output = subprocess.check_output([*client, "--format", mode, "--seed", "42"],
                                     encoding="utf-8").splitlines()
    if output[-1].startswith("Hash 0x"):
        assert output[-2].startswith("Result ")
        return output[-1][5:]
    result = json.loads(output[-1])
    assert result["decisions"] > 0 and result["result"]["reason"]
    return result["hash"]


if __name__ == "__main__":
    # Full-game parity across three installed native front ends.
    rust, c, dotnet = sys.argv[1:]
    for mode in modes([rust]):
        expected = play([rust], mode)
        assert play([c], mode) == expected == play(["dotnet", dotnet], mode)
        print(mode, expected)
