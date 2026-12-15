# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

"""REQ-NFR-003. Mixed tables in every native demo with the installed engine."""
import json
import re
from pathlib import Path
import subprocess
import sys

DUELS = ("core-duel", "frontier-duel", "open-duel", "heritage-duel", "archive-duel")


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
                partner = f"PLAYER_{((seat - 1) ^ 1) + 1}" if mode == "paired-teams" else None
                for other, hand in hands.items():
                    if other == partner:
                        assert hand and all(card.get("cardDefId") for card in hand)
                    elif other != viewer:
                        assert all(card.get("hidden") and not card.get("cardDefId") for card in hand)
            print(kind, mode, seat, "private response passed")


# The terminal prints Rust Debug results, the C demo prints a JSON result and a
# separate hash, and .NET emits a single JSON envelope with a decision count.
def terminal_outcome(lines):
    assert lines[-2].startswith("Result ") and lines[-1].startswith("Hash ")
    result = lines[-2].removeprefix("Result ")
    decisions = None
    if result.startswith("GameOver "):
        match = re.fullmatch(
            r"GameOver \{ winners: \[(.*?)\], losers: \[(.*?)\], reason: (\w+) \}", result)
        assert match, result
        winners, losers, reason = match.groups()

        def players(group):
            ids = [int(player) for player in re.findall(r"PlayerId\((\d+)\)", group)]
            assert group == ", ".join(f"PlayerId({player})" for player in ids)
            return ids

        result = dict(winners=players(winners), losers=players(losers), reason=reason)
        decisions = sum(json.loads(line.removeprefix("Event "))["type"] == "ChoiceMadeEvent"
                        for line in lines[:-2])
        assert decisions > 0
    else:
        result = json.loads(result)
        assert len(lines) > 2 and all(
            json.loads(line.removeprefix("Event "))["type"] for line in lines[:-2]
        )
    return lines[-1].removeprefix("Hash "), result, decisions


def play(client, mode, collection):
    args = [*client, "--seed", "42"]
    if collection is not None:
        args += ["--format", mode, "--db", str(collection / "matrix.fpdb"),
                 "--decks", str(collection / "decks.json")]
    else:
        # Preserve the original C/Rust smoke test of the default arguments.
        assert mode == "core-duel"
    lines = subprocess.check_output(args, encoding="utf-8").splitlines()
    if client[0] != "dotnet":
        return terminal_outcome(lines)
    game = json.loads(lines[-1])
    assert game["seed"] == 42 and game["decisions"] > 0
    return game["hash"], game["result"], game["decisions"]


def registry(client):
    listing = subprocess.check_output([*client, "--list"], encoding="utf-8")
    names = [line.split()[0] for line in listing.splitlines()]
    assert len(names) == len(set(names)), (client, names)
    return set(names)


def parity(rust, c, dotnet, collection):
    clients = [[rust], [c], ["dotnet", dotnet]]
    # Core Duel uses the packaged collection. Only nondefault autoplay uses
    # the separately generated matrix. Interactive tests above never use it.
    pack = json.loads((collection / "decks.json").read_text(encoding="utf-8"))
    names = set(DUELS) | set(pack["byFormat"])
    assert len(names) >= 18 and pack["formatId"] == "core-duel"
    for client in clients:
        assert registry(client) == names, client
    for mode in sorted(names, key=lambda name: (name != "core-duel", name)):
        selected = None if mode == "core-duel" else collection
        outcomes = [play(client, mode, selected) for client in clients]
        digest, result, decisions = outcomes[0]
        assert result["winners"] and result["reason"] == "StateBasedAction", (mode, result)
        assert re.fullmatch(r"0x[0-9a-f]{64}", digest), (mode, digest)
        assert all(item[:2] == (digest, result) for item in outcomes), (mode, outcomes)
        assert outcomes[1][2] is None and decisions == outcomes[2][2], (mode, outcomes)
        print(mode, decisions, result, digest, flush=True)


if __name__ == "__main__":
    # An explicit path reuses exactly the matrix generated for the browser.
    rust, c, dotnet, *paths = sys.argv[1:]
    if paths:
        [directory] = paths
        matrix = Path(directory)
    else:
        root = Path(__file__).resolve().parents[1]
        subprocess.run(["cargo", "run", "--release", "--locked", "-p", "xtask",
                        "--", "client-matrix"], cwd=root, check=True)
        matrix = root / "target/client-matrix"
    parity(rust, c, dotnet, matrix)
