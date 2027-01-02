#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Working side of the define-cards skill: finds unread card lines, splits them into batches for
agents, compiles and checks what the agents write, and merges it into one readings file.

Everything it reads and writes besides this program is card data, so the work folder must lie
outside the repository. Standard library only. See ../SKILL.md for the process and
../references/format.md for the format of an answer."""

import argparse
import collections
import copy
import difflib
import gzip
import json
import math
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
ENGINE = REPO / "target/release/examples/card_definitions"
KINDS = ("Creature", "Instant", "Sorcery", "Artifact", "Enchantment", "Land", "Luminary", "Battle")
# Records that are no cards of a deck.
NOT_CARDS = {"token", "double_faced_token", "emblem", "art_series", "front_card", "vanguard",
             "scheme", "planar"}
NUMBERS = {w: str(i) for i, w in enumerate(
    "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen "
    "fifteen sixteen seventeen eighteen nineteen twenty".split())}
KEY = ("sourceId", "face", "ability", "textHash")


class Refused(Exception):
    """An answer that can't be used, with the reason for its writer."""


# --- small helpers -----------------------------------------------------------------------------

def rows(path):
    if not Path(path).exists():
        return []
    out = []
    for n, line in enumerate(Path(path).read_text(encoding="utf-8").split("\n"), 1):
        if not line.strip():
            continue
        try:
            row = json.loads(line)
        except ValueError as e:
            sys.exit(f"{path}: line {n} is not JSON ({e}); each answer is one line")
        if not isinstance(row, dict) or "id" not in row:
            sys.exit(f"{path}: line {n} needs an id")
        out.append(row)
    return out


def save(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    part = path.with_name(f"{path.name}.{os.getpid()}.part")
    part.write_text(value if isinstance(value, str) else json.dumps(value), encoding="utf-8")
    part.replace(path)


def engine(args, text=None):
    if not ENGINE.exists():
        sys.exit("build the engine side first: cargo build --release -p fineprint-ingest "
                 "--example card_definitions")
    done = subprocess.run([str(ENGINE), *map(str, args)], input=text, capture_output=True,
                          text=True, encoding="utf-8")
    if done.returncode:
        sys.exit(f"card_definitions: {done.stderr.strip()}")
    return [json.loads(line) for line in done.stdout.split("\n") if line]


def read(pairs):
    """What the grammar makes of (card type, text) pairs: the nodes, or None."""
    pairs = list(pairs)
    if not pairs:
        return []
    text = "\n".join(json.dumps({"type": t, "text": w}) for t, w in pairs)
    out = []
    for row in engine(["lines"], text + "\n"):
        nodes = row["ast"]
        bad = row["unsupported"] or not nodes or any(n is None for n in nodes)
        out.append(None if bad else clean(nodes))
    return out


def clean(lines):
    """One list of nodes with ids that start with `@` and without places in the text."""
    nodes = [node for line in lines for node in line]
    extra = 0

    def visit(x, top):
        nonlocal extra
        if isinstance(x, dict):
            x.pop("textSpan", None)
            if "abilityId" in x:
                extra += 1
                x["abilityId"] = "@" if top == 0 else f"@.x{extra}"
            for v in x.values():
                visit(v, None)
        elif isinstance(x, list):
            for v in x:
                visit(v, None)
    for i, node in enumerate(nodes):
        visit(node, i)
    return nodes


def kind(face):
    types = sum(face["types"], [])
    return "Creature" if "Creature" in types else next((t for t in types if t in KINDS), "Artifact")


def plain(line, name):
    """The line without reminders, with `~` for the card."""
    s = re.sub(r" ?\([^()]*\)", "", line)
    for n in (name, name.split(",")[0]):
        s = s.replace(n, "~")
    return re.sub(r"\b[Tt]his (creature|artifact|enchantment|land|Aura|Equipment|Vehicle|Saga|"
                  r"Class|luminary|Case|permanent|spell|card)\b", "~", s).strip()


def compact(x):
    """Nodes in few characters, for people and models."""
    def show(x):
        if isinstance(x, dict):
            if set(x) == {"ref"}:
                return "@" + str(x["ref"])
            if set(x) == {"LITERAL"}:
                return str(x["LITERAL"])
            return "{" + " ".join(f"{k}:{show(v)}" for k, v in x.items() if k not in (
                "abilityId", "textSpan") and not (k == "functionsIn" and v == ["BATTLEFIELD"])
            ) + "}"
        if isinstance(x, list):
            return "[" + ", ".join(map(show, x)) + "]"
        return str(x)
    return show(x)


# --- an answer becomes nodes -------------------------------------------------------------------

HOLE = re.compile(r"\[(do|if|n|when) (\w+)\]")


def shift(x, by):
    if isinstance(x, dict):
        if x.get("ref") == "TARGET":
            x["slot"] = x.get("slot", 0) + by
        for v in x.values():
            shift(v, by)
    elif isinstance(x, list):
        for v in x:
            shift(v, by)


def fill(text, holes, card_type):
    """Reads a text with holes and puts the given nodes in their places."""
    names = []

    def stand_in(m):
        if m[2] not in holes:
            raise Refused(f"no value for hole {m[2]}")
        if m[2] not in names:
            names.append(m[2])
        n = 7000 + names.index(m[2])
        return {"do": f"you gain {n} life", "if": f"you have {n} or more life", "n": str(n),
                "when": f"a creature named Hole{n} attacks"}[m[1]]
    words = HOLE.sub(stand_in, text)
    words = re.sub(r"(^|[.] |\n|— )you gain", lambda m: m[1] + "You gain", words)
    nodes = read([(card_type, words)])[0]
    if nodes is None:
        raise Refused(f"not read: {words}")
    left = set(holes)

    def number(x):
        n = x.get("LITERAL") if isinstance(x, dict) else x
        ok = isinstance(n, int) and not isinstance(n, bool) and 7000 <= n < 7000 + len(names)
        return names[n - 7000] if ok else None

    def give(name):
        left.discard(name)
        return copy.deepcopy(holes[name])

    def visit(x):
        if isinstance(x, list):
            out = []
            for v in x:
                name = number(v.get("amount")) if isinstance(v, dict) and v.get(
                    "op") == "GAIN_LIFE" else None
                if name and isinstance(holes[name], list):
                    out += give(name)
                else:
                    out.append(visit(v))
            return out
        if isinstance(x, dict):
            if x.get("pred") == "COMPARE" and number(x.get("rhs")) and isinstance(
                    holes[number(x["rhs"])], dict) and x.get("cmp") == "GE":
                return give(number(x["rhs"]))
            if x.get("mode") == "EVENT":
                m = re.search(r"Hole(\d+)", json.dumps(x["event"]))
                if m:
                    event = give(number(int(m[1])))
                    if x["event"].get("bind"):
                        event["bind"] = {**x["event"]["bind"], **event.get("bind", {})}
                    return {**x, "event": event}
            if set(x) == {"LITERAL"} and number(x):
                value = give(number(x))
                return {"LITERAL": value} if isinstance(value, int) else value
            return {k: visit(v) for k, v in x.items()}
        return give(number(x)) if number(x) else x
    nodes = visit(nodes)
    if left:
        raise Refused(f"unused hole {sorted(left)}")
    return nodes


def edit(nodes, change):
    """Applies one edit: `at` is a JSON pointer; `to` a value, `add` items for a list, `drop`."""
    at = change.get("at", "")
    way = [p for p in ("to", "add", "drop") if p in change]
    if len(way) != 1 or not at.startswith("/"):
        raise Refused("an edit needs at (like /0/effect/1) and one of to, add, drop")
    steps = [s.replace("~1", "/").replace("~0", "~") for s in at[1:].split("/")]
    place = nodes
    try:
        for s in steps[:-1]:
            place = place[int(s)] if isinstance(place, list) else place[s]
        last = int(steps[-1]) if isinstance(place, list) else steps[-1]
        if way == ["to"]:
            place[last] = change["to"]
        elif way == ["drop"]:
            del place[last]
        else:
            place[last].extend(change["add"])
    except (KeyError, IndexError, ValueError, TypeError, AttributeError):
        raise Refused(f"no place {at}") from None


def join(texts, card_type):
    """Reads texts with the same start and puts their instructions one after another."""
    parts = read([(card_type, t) for t in texts])
    for text, nodes in zip(texts, parts):
        if nodes is None:
            raise Refused(f"not read: {text}")
        if len(nodes) != 1 or "effect" not in nodes[0]:
            raise Refused(f"join needs one ability with instructions: {text}")
    head = parts[0][0]
    for (node,) in parts[1:]:
        by = len(head.get("targets", []))
        shift(node["effect"], by)
        for target in node.get("targets", []):
            shift(target, by)
            target["slot"] = target.get("slot", 0) + by
            head.setdefault("targets", []).append(target)
        head["effect"] += node["effect"]
        bind = node.get("trigger", {}).get("event", {}).get("bind")
        if bind:
            head["trigger"]["event"].setdefault("bind", {}).update(bind)
    return [head]


FIELDS = {"id", "does", "words", "join", "fill", "edits", "abilities", "skip", "sure", "from"}


def compile_answer(row, line):
    """The fields of a readings entry, and the nodes it stands for."""
    extra = set(row) - FIELDS
    if extra:
        raise Refused(f"unknown field {sorted(extra)}")
    if not str(row.get("does", "")).strip():
        raise Refused("does is missing: write down first what the line does")
    ways = [w for w in ("words", "join", "abilities") if w in row]
    if len(ways) != 1:
        raise Refused("give exactly one of words, join, abilities, skip")
    face, card_type = line["card"], line["type"]
    if ways == ["words"]:
        tries = row["words"] if isinstance(row["words"], list) else [row["words"]]
        if row.get("fill"):
            nodes = None
            why = Refused("no words")
            for text in tries:
                try:
                    nodes = fill(text, copy.deepcopy(row["fill"]), card_type)
                    break
                except Refused as e:
                    why = e
            if nodes is None:
                raise why
        else:
            found = read([(card_type, t) for t in tries])
            good = next((i for i, n in enumerate(found) if n is not None), None)
            if good is None:
                raise Refused("not read. " + stops([(card_type, t) for t in tries]))
            nodes = found[good]
            if not row.get("edits"):
                return {"words": tries[good].replace("~", face)}, nodes
    elif ways == ["join"]:
        nodes = join(row["join"], card_type)
    else:
        nodes = copy.deepcopy(row["abilities"])
        if not isinstance(nodes, list) or not all(isinstance(n, dict) for n in nodes):
            raise Refused("abilities must be a list of nodes")
    for change in row.get("edits", []):
        edit(nodes, copy.deepcopy(change))
    for i, node in enumerate(nodes):
        if not str(node.get("abilityId", "")).startswith("@"):
            node["abilityId"] = f"@.x{i}" if i else "@"
    return {"abilities": nodes}, nodes


def pieces(text):
    return re.split(r"(?<=[.])(?= )|(?=\n)", text)


def without(text):
    """(piece, the text with that piece replaced by a plain one) for every sentence."""
    parts = pieces(text)
    for i, part in enumerate(parts):
        head = re.match(r"^((?: |\n• )?(?:(?:When|Whenever|At the beginning|If|As long as)\b[^,]*, "
                        r"|[^\".]*?: |[IVX, ]+ — )*)", part)[1]
        body = "you gain 1 life." if head.rstrip().endswith(",") else "You gain 1 life."
        other = "".join([*parts[:i], head + body, *parts[i + 1:]])
        if other != text:
            yield part[len(head):].strip(), other


def stops(pairs):
    """Which sentence keeps each text from being read."""
    jobs = [(i, part, t, other) for i, (t, w) in enumerate(pairs) for part, other in without(w)]
    ok = read([(t, other) for _, _, t, other in jobs])
    found = collections.defaultdict(list)
    for (i, part, _, _), nodes in zip(jobs, ok):
        if nodes is not None:
            found[i].append(part)
    out = []
    for i in range(len(pairs)):
        out.append(f"{i + 1}: only this part isn't read: «{found[i][0]}»" if found[i]
                   else f"{i + 1}: the start or more than one sentence isn't read")
    return " ".join(out)


# --- what the catalog teaches ------------------------------------------------------------------

def atoms(x, out):
    """The words of the definition language in a node, as `field=value`, field names and sets of
    fields that stand together."""
    if isinstance(x, dict):
        head = next((f"{k}={x[k]}" for k in ("op", "pred", "cost", "type", "ref", "kind", "mode")
                     if isinstance(x.get(k), str)), "")
        for k, v in x.items():
            if k in ("abilityId", "textSpan", "prompt", "bind", "var", "key", "id", "linkId",
                     "slot", "abilityWord", "rememberAs"):
                if isinstance(v, (dict, list)):
                    atoms(v, out)
                continue
            out.add(f"{head}|{k}")
            if isinstance(v, (str, bool)) or (isinstance(v, int) and k != "LITERAL"):
                out.add(f"{k}={v}")
            elif isinstance(v, int):
                out.add(f"#{v}")
            else:
                atoms(v, out)
                if isinstance(v, list):
                    out.update(f"{k}={i}" for i in v if isinstance(i, str))
    elif isinstance(x, list):
        for v in x:
            atoms(v, out)
    return out


def grams(text):
    """Words, pairs and triples of a line in lower case, numbers as digits."""
    s = text.lower().replace("—", " — ")
    w = [NUMBERS.get(t, t) for t in re.findall(r"\{[^}]*\}|[+-]?[0-9x*]+/[+-]?[0-9x*]+|[+-]?\d+"
                                               r"|~|[a-z][a-z'-]*|[:•]", s)]
    out = set(w)
    out.update(" ".join(w[i:i + 2]) for i in range(len(w) - 1))
    out.update(" ".join(w[i:i + 3]) for i in range(len(w) - 2))
    return out


def learn(catalog):
    """Rules from the lines that the grammar reads: a phrase and what nearly always stands in the
    definition with it, and a part of the language and the phrases that call for it."""
    texts, nodes = collections.Counter(), collections.Counter()
    pairs = collections.defaultdict(collections.Counter)
    data = [(grams(c["text"]), atoms(c["ast"], set())) for c in catalog]
    for g, a in data:
        texts.update(g)
        nodes.update(a)
    texts = {g: n for g, n in texts.items() if n >= 20}
    for g, a in data:
        for t in g:
            if t in texts:
                pairs[t].update(a)
    total = len(data)
    needs = {}
    for t, found in pairs.items():
        n = texts[t]
        # Two exceptions in a hundred are allowed; what most lines have anyway says nothing.
        got = sorted((a for a, k in found.items() if k >= 0.985 * n and nodes[a] < 0.3 * total
                      and "|" not in a), key=lambda a: nodes[a])
        if got:
            needs[t] = got[:3]
    # A longer phrase that asks for no more than its own words is dropped.
    for t in sorted(needs, key=len, reverse=True):
        parts = t.split(" ")
        if len(parts) > 1:
            inner = set()
            for size in range(1, len(parts)):
                for i in range(len(parts) - size + 1):
                    inner.update(needs.get(" ".join(parts[i:i + size]), ()))
            needs[t] = [a for a in needs[t] if a not in inner]
    needs = {t: a for t, a in needs.items() if a}
    calls = {}
    where = collections.defaultdict(list)
    for i, (_, a) in enumerate(data):
        for x in a:
            if "|" not in x and not x.startswith("#") and 20 <= nodes[x] < 0.3 * total:
                where[x].append(i)
    for x, at in where.items():
        left, chosen = set(at), []
        while len(chosen) < 8 and len(left) > 0.015 * len(at):
            count = collections.Counter()
            for i in left:
                count.update(t for t in data[i][0] if " " not in t or texts.get(t, 0) >= 12)
            # A phrase explains the part best when it is common with it and rare without it.
            best = max(count, key=lambda t: (count[t] * min(1, 3 * pairs[t][x] / texts[t]), t)
                       if t in texts else (0, t), default=None)
            if best is None or best not in texts or count[best] < 2:
                break
            chosen.append(best)
            left = {i for i in left if best not in data[i][0]}
        if len(left) <= 0.015 * len(at):
            calls[x] = chosen
    return {"known": sorted(nodes), "needs": needs, "calls": calls}


def sentences(text):
    """How many sentences a line has, without reminders and quoted abilities."""
    s = re.sub(r'"[^"]*"', "q", re.sub(r"\([^()]*\)", "", text))
    return sum(1 for part in re.split(r"(?<=[.!?])\s+|\n", s) if part.strip())


def slot_lists(x):
    """Every `targets` array in the nodes."""
    if isinstance(x, dict):
        if isinstance(x.get("targets"), list):
            yield x["targets"]
        for v in x.values():
            yield from slot_lists(v)
    elif isinstance(x, list):
        for v in x:
            yield from slot_lists(v)


def doubts(text, nodes, lore, words=None):
    """Places where a definition doesn't look like its text. Empty is good, not proof. `words`
    is the rewording that the nodes were read from, if they were."""
    g, a = grams(text), atoms(nodes, set())
    out = []
    known = lore["known"]
    for x in sorted(a - known):
        value = x.split("=", 1)[-1].lower().replace("_", " ")
        if x.startswith(("name=", "with=")) and value in text.lower():
            continue
        if x.startswith("#") or re.search(r"(power|toughness|amount|mana|base\w*|count|from|to|n)=",
                                          x) or re.fullmatch(r"\w+=-?\d+", x):
            continue
        out.append(f"no readable card uses {x}: the engine may ignore it")
    lost = {}
    for t in g:
        for x in lore["needs"].get(t, ()):
            if x not in a:
                lost.setdefault(x, []).append(t)
    for x, ts in sorted(lost.items()):
        out.append(f"«{min(ts, key=len)}» in the text, but no {x} in the definition")
    for x in sorted(a):
        phrases = lore["calls"].get(x)
        if phrases and not any(t in g for t in phrases):
            out.append(f"{x} in the definition, but none of {phrases[:4]} in the text")
    s = json.dumps(nodes).lower()
    for n in sorted({t for t in g if re.fullmatch(r"\d+", t)}):
        if not re.search(rf"(?<!\d){n}(?!\d)", s) and n != "1":
            out.append(f"the number {n} is missing")
    said = text.lower()
    asks = re.search(r"\btargets?\b(?! of|s? for the copy)", said)
    if asks and not re.search(r'"targets"|"TARGET|BECOMES_TARGET|"ENCHANT', json.dumps(nodes)):
        out.append("the text has a target, the definition has none")
    if not asks and '"targets"' in json.dumps(nodes):
        out.append("the definition has a target, the text has none")
    if words is not None and sentences(words) < sentences(text):
        out.append("the words have fewer sentences than the text: check that nothing is left out")
    if re.search(r"\btargets?\b.*\b(?:other|another) (?:[a-z-]+ ){0,2}targets?\b", said, re.S) and any(
            "previous" not in slot and "SAME_AS" not in json.dumps(slot)
            for slots in slot_lists(nodes) for slot in slots[1:]):
        out.append('«another target» after a target, but the later one has no "previous"')
    if re.search(r'"action\.linked\.exiled\.shared\.[^"]*f\d+a\d+', json.dumps(nodes)):
        out.append('a linkId bound to one line: write "action.linked.exiled.shared"')
    return out


class Finder:
    """Readable lines that resemble a text."""

    def __init__(self, catalog):
        self.catalog = catalog
        self.where = collections.defaultdict(list)
        for i, c in enumerate(catalog):
            for t in grams(c["text"]):
                self.where[t].append(i)

    def like(self, text, n):
        score = collections.Counter()
        for t in grams(text):
            at = self.where.get(t, ())
            if at and len(at) < 4000:
                worth = math.log(len(self.catalog) / len(at))
                for i in at:
                    score[i] += worth
        best = [i for i, _ in score.most_common(40)]
        best.sort(key=lambda i: -score[i] / (12 + len(self.catalog[i]["text"])) ** 0.35)
        out = {}
        for i in best:
            out.setdefault(self.catalog[i]["text"], self.catalog[i])
        return list(out.values())[:n]


# --- commands ----------------------------------------------------------------------------------

class Work:
    def __init__(self, folder):
        self.dir = Path(folder).resolve()
        if REPO == self.dir or REPO in self.dir.parents:
            sys.exit("the work folder holds card data and must lie outside the repository")

    def load(self, name):
        path = self.dir / name
        if not path.exists():
            sys.exit(f"{path} is missing; run scan first")
        return json.loads(path.read_text(encoding="utf-8"))

    def catalog(self):
        path = self.dir / "catalog.jsonl"
        return [json.loads(x) for x in path.read_text(encoding="utf-8").split("\n") if x]

    def lore(self):
        lore = self.load("lore.json")
        lore["known"] = set(lore["known"])
        return lore

    def lines(self):
        """Every unread line by its short id `card.face.line`."""
        out = {}
        for i, card in enumerate(self.load("unread.json")):
            for line in card["unread"]:
                face = card["faces"][line["face"]]
                out[f"{i}.{line['face']}.{line['ability']}"] = {
                    **line, "card": face["name"], "type": kind(face), "of": i,
                    "text": plain(line["line"], face["name"])}
        return out

    def batches(self, only=None):
        names = sorted(p.stem for p in (self.dir / "batches").glob("*.json"))
        if only:
            missing = set(only) - set(names)
            if missing:
                sys.exit(f"no batch {sorted(missing)}")
            names = [n for n in names if n in only]
        return names


def source(cache):
    """The raw records of the local cache: a gzip file of lines or one array."""
    data = (Path(cache) / "scryfall/oracle-cards.json").read_bytes()
    if data[:2] == b"\x1f\x8b":
        for line in gzip.decompress(data).splitlines():
            if line.strip():
                yield json.loads(line)
    else:
        yield from json.loads(data)


def archive(work):
    """Sets the batches of the last scan aside, because ids are places in its list."""
    old = [work.dir / n for n in ("batches", "answers", "checks") if (work.dir / n).exists()]
    if not old:
        return
    n = 1 + sum(1 for _ in work.dir.glob("round-*"))
    place = work.dir / f"round-{n:02}"
    place.mkdir()
    for folder in [*old, work.dir / "unread.json"]:
        folder.rename(place / folder.name)
    print(f"the batches of the last scan are in {place}")


def left(work):
    """Lines that earlier rounds gave up, by key, with the reason."""
    path = work.dir / "left.json"
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def key(line):
    return "/".join(str(line[k]) for k in KEY)


def in_a_format(card):
    return any(v != "not_legal" for v in card.get("legalities", {}).values())


def related(card):
    """The names of the cards that the card data links with this one, tokens left out."""
    return [p["name"] for p in card.get("all_parts") or () if p.get("component") == "combo_piece"]


def scan(work, args):
    cache = Path(args.cache).resolve()
    with ThreadPoolExecutor(2) as pool:
        raw = pool.submit(lambda: list(source(cache)))
        cards = engine(["cards", cache, *([Path(args.readings).resolve()] if args.readings else [])])
        raw = raw.result()
    by_id = {r.get("oracle_id"): r for r in raw}

    # A legend that specializes is playable only with all of its versions, which are legal nowhere.
    versions = {name for r in raw if in_a_format(r) and "Specialize" in r.get("keywords", ())
                for name in related(r)}

    def wanted(card):
        r = by_id.get(card["id"], {})
        played = in_a_format(r) or r.get("digital") and r.get("name") in versions
        deck = any(t in KINDS for f in card["faces"] for t in f["types"][1])
        return deck and card["layout"] not in NOT_CARDS and (played or args.all)
    unread, catalog, seen = [], [], set()
    playable = 0
    for card in cards:
        usable = wanted(card)
        playable += usable
        lines = card.pop("lines")
        for line in lines:
            if line["ast"]:
                text = plain(line["line"], card["faces"][line["face"]]["name"])
                sort = kind(card["faces"][line["face"]])
                if text and (sort, text) not in seen:
                    seen.add((sort, text))
                    catalog.append({"type": sort, "text": text, "ast": clean([line["ast"]])})
        gone = [{k: line[k] for k in (*KEY, "line")} for line in lines if not line["ast"]]
        if usable and gone:
            unread.append({**card, "unread": gone})
    unread.sort(key=lambda c: (by_id.get(c["id"], {}).get("edhrec_rank") or 10**9, c["id"]))
    ids = {c["id"] for c in unread}
    # The engine checks a card only together with the cards that it conjures or specializes into.
    users = collections.defaultdict(set)
    for r in raw:
        if r.get("oracle_id") in ids:
            for name in related(r):
                users[name].add(r["oracle_id"])
    small = [json.dumps({**r, "usedBy": sorted(users.get(r.get("name"), ()))}) for r in raw
             if r.get("oracle_id") in ids or r.get("name") in users
             or "token" in r.get("layout", "")]
    path = work.dir / "small/scryfall/oracle-cards.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(gzip.compress("\n".join(small).encode(), 1))
    archive(work)
    save(work.dir / "unread.json", unread)
    save(work.dir / "catalog.jsonl", "\n".join(map(json.dumps, catalog)))
    save(work.dir / "lore.json", learn(catalog))
    one = sum(len(c["unread"]) == 1 for c in unread)
    print(f"{playable - len(unread)} of {playable} playable cards read fully; {len(unread)} cards "
          f"with {sum(len(c['unread']) for c in unread)} unread lines, {one} of them with one")


def split(work, args):
    cards = work.load("unread.json")
    lines = work.lines()
    folder = work.dir / "batches"
    taken = {i for n in work.batches() for i in json.loads((folder / f"{n}.json").read_text())}
    skipped = set(Path(args.without).read_text().split()) if args.without else set()
    if not args.again:
        given_up = left(work)
        skipped |= {i for i, line in lines.items() if key(line) in given_up}
    notes = {}
    if args.failed:
        chosen, notes = failed(work)
    else:
        order = list(enumerate(cards))
        if args.last:
            order.reverse()
        chosen = []
        count = 0
        for i, card in order[args.start:]:
            ids = [f"{i}.{u['face']}.{u['ability']}" for u in card["unread"]]
            if count == args.cards:
                break
            if args.card and card["name"] not in args.card:
                continue
            if (len(ids) > args.lines and not args.card) or any(x in taken or x in skipped for x in ids):
                continue
            count += 1
            chosen.append(ids)
        # Cards that resemble each other go to the same agent: one solution serves several.
        chosen.sort(key=lambda ids: (lines[ids[0]]["type"], lines[ids[0]]["text"].lower()))
    if not chosen:
        print("nothing left")
        return
    finder = Finder(work.catalog())
    hint = {}
    todo = [i for ids in chosen for i in ids]
    jobs = [(i, part, other) for i in todo for part, other in without(lines[i]["text"])]
    for (i, part, _), ok in zip(jobs, read([(lines[i]["type"], o) for i, _, o in jobs])):
        if ok is not None:
            hint.setdefault(i, part)
    first = 1 + max((int(n) for n in work.batches() if n.isdigit()), default=0)
    made = []
    for at in range(0, len(chosen), args.size):
        name = f"{first + at // args.size:03}"
        group = chosen[at:at + args.size]
        out = [f"# Batch {name}: {len(group)} cards, {sum(map(len, group))} lines\n"]
        for ids in group:
            card = cards[int(ids[0].split(".")[0])]
            faces = {lines[i]["face"] for i in ids}
            for f in sorted(faces):
                face = card["faces"][f]
                stats = "/".join(s for s in face["stats"] if s)
                out.append(f"## {face['name']} | {' '.join(sum(face['types'], []))} | "
                           f"{face['cost'] or '-'} {stats}\n{face['text']}\n")
            for i in ids:
                out.append(f"- **{i}** {json.dumps(lines[i]['text'], ensure_ascii=False)}")
                if i in hint:
                    out.append(f"  - only this part isn't read: «{hint[i]}»")
                if i in notes:
                    out.append(f"  - earlier try: {notes[i]}")
                for n, c in enumerate(finder.like(hint.get(i, "") + " " + lines[i]["text"], 3)):
                    out.append(f"  - reads: {json.dumps(c['text'], ensure_ascii=False)[:300]}")
                    if n == 0 and len(compact(c["ast"])) < 700:
                        out.append(f"    `{compact(c['ast'])}`")
            out.append("")
        save(folder / f"{name}.md", "\n".join(out))
        save(folder / f"{name}.json", [i for ids in group for i in ids])
        made.append(name)
    print(f"{len(chosen)} cards in {len(made)} batches: {made[0]} to {made[-1]}")


def answers(work, name):
    """The last answer to each line of a batch."""
    ids = json.loads((work.dir / f"batches/{name}.json").read_text())
    given = {str(r["id"]): r for r in rows(work.dir / f"answers/{name}.jsonl")}
    return ids, given


def judge(name, given, ids, lines, lore):
    """(id, state, readings entry, nodes, notes) for each line of a batch."""
    for i in ids:
        row = given.get(i)
        if row is None:
            yield i, "MISSING", None, None, ["no answer"]
        elif "skip" in row:
            yield i, "SKIP", None, None, [str(row["skip"])]
        else:
            try:
                entry, nodes = compile_answer(row, lines[i])
            except Refused as e:
                yield i, "FAIL", None, None, [str(e)]
                continue
            except (AttributeError, KeyError, TypeError, ValueError) as e:
                yield i, "FAIL", None, None, [f"malformed answer: {type(e).__name__} {e}"]
                continue
            notes = doubts(lines[i]["text"], nodes, lore, entry.get("words"))
            state = "OK" if not notes else "DOUBT"
            entry = {**{k: lines[i][k] for k in KEY}, **entry}
            yield i, state, entry, nodes, notes


def trial(work, entries):
    """Loads and runs the cards of the entries in the engine: id -> problems."""
    if not entries:
        return {}
    path = work.dir / f"trial/{os.getpid()}"
    ids = {e["sourceId"] for e in entries}
    small = work.dir / "small/scryfall/oracle-cards.json"
    keep = [x for x in gzip.decompress(small.read_bytes()).split(b"\n")
            if b'token"' in x[:4000] or any(i.encode() in x for i in ids)]
    (path / "scryfall").mkdir(parents=True, exist_ok=True)
    (path / "scryfall/oracle-cards.json").write_bytes(gzip.compress(b"\n".join(keep), 1))
    save(path / "readings.json", {"version": 1, "lines": entries})
    out = {}
    for row in engine(["check", path, path / "readings.json"]):
        why = [str(x)[:300] for x in row["issues"]]
        if row["status"] is None:
            why.append("the card has no definition")
        out[row["id"]] = (row["status"] == "AutoParsed", why, row["gaps"] or [])
    for f in ("scryfall/oracle-cards.json", "readings.json"):
        (path / f).unlink()
    (path / "scryfall").rmdir()
    path.rmdir()
    return out


def try_batch(work, args):
    lines, lore = work.lines(), work.lore()
    ids, given = answers(work, args.batch)
    unknown = set(given) - set(ids)
    if unknown:
        print(f"ids that aren't in this batch: {sorted(unknown)}")
    found = list(judge(args.batch, given, ids, lines, lore))
    ran = trial(work, [e for _, _, e, _, _ in found if e])
    count = collections.Counter()
    for i, state, entry, nodes, notes in found:
        if entry:
            fine, why, gaps = ran.get(entry["sourceId"], (True, [], []))
            spot = f"f{entry['face']}a{entry['ability']}"
            why = why or [g for g in map(str, gaps) if spot in g]
            if not fine and why:
                state, notes = "FAIL", [*why, *notes]
        sure = given.get(i, {}).get("sure")
        if state == "DOUBT" and sure:
            state = "SURE"
        count[state] += 1
        if args.all or state not in ("OK", "SKIP", "SURE"):
            print(f"{state} {i}")
            for note in notes[:6]:
                print(f"   - {note}")
            if nodes is not None and state != "OK" and "words" not in entry:
                print(f"   = {compact(nodes)[:900]}")
    print(", ".join(f"{n} {s}" for s, n in sorted(count.items())))


def review(work, args):
    """The sheet for the checker: the printed text and what the definition does, without the
    writer's own words about it."""
    lines, lore = work.lines(), work.lore()
    cards = work.load("unread.json")
    ids, given = answers(work, args.batch)
    out = [f"# Check batch {args.batch}\n"]
    n = 0
    for i, state, entry, nodes, notes in judge(args.batch, given, ids, lines, lore):
        if not entry:
            continue
        n += 1
        face = cards[lines[i]["of"]]["faces"][lines[i]["face"]]
        out.append(f"## {i} | {' '.join(sum(face['types'], []))}\n"
                   f"TEXT {lines[i]['line']}")
        if "words" in entry:
            out.append(f"WORDS {plain(entry['words'], lines[i]['card'])}")
        out.append(f"DEFINITION {compact(nodes)}")
        out += [f"DOUBT {note}" for note in notes[:4]]
        out.append("")
    save(work.dir / f"checks/{args.batch}.md", "\n".join(out))
    print(f"{n} definitions to check in {work.dir / f'checks/{args.batch}.md'}")


def verdicts(work, name):
    return {str(r["id"]): r for r in rows(work.dir / f"checks/{name}.jsonl")}


def final(row):
    """A skip that no better writer changes, because the engine lacks what the line needs."""
    return str(row.get("skip", "")).lower().startswith("engine")


def failed(work):
    """Lines without a good definition, grouped by card, and what went wrong."""
    lines, lore = work.lines(), work.lore()
    last = {}
    for name in work.batches():
        ids, given = answers(work, name)
        seen = verdicts(work, name)
        for i, _, entry, _, notes in judge(name, given, ids, lines, lore):
            verdict = seen.get(i, {})
            if entry and verdict.get("ok") is True:
                last[i] = None
            elif final(given.get(i, {})):
                last[i] = None
            else:
                last[i] = "; ".join([str(verdict["why"])] if verdict.get("why") else notes[:2])
    notes = {i: why or "no verdict" for i, why in last.items() if why is not None}
    group = collections.defaultdict(list)
    for i in notes:
        group[i.split(".")[0]].append(i)
    return list(group.values()), notes


def merge(work, args):
    lines, lore = work.lines(), work.lore()
    out = {}
    if args.readings:
        for e in json.loads(Path(args.readings).read_text(encoding="utf-8"))["lines"]:
            out[tuple(e[k] for k in KEY)] = e
    old, given_up = len(out), left(work)
    fresh, count = {}, collections.Counter()
    for name in work.batches(args.batches):
        ids, given = answers(work, name)
        seen = verdicts(work, name)
        for i, state, entry, _, notes in judge(name, given, ids, lines, lore):
            verdict = seen.get(i, {})
            if verdict.get("ok") is False or state in ("SKIP", "FAIL"):
                given_up[key(lines[i])] = str(verdict.get("why") or "; ".join(notes[:2]))
            if not entry:
                count["skipped" if state == "SKIP" else "not usable"] += 1
                fresh.pop(i, None) if state != "SKIP" else None
            elif verdict.get("ok") is True:
                fresh[i] = entry
                given_up.pop(key(lines[i]), None)
            else:
                fresh.pop(i, None)
                count["wrong" if i in seen else "not checked"] += 1
    ran = trial(work, list(fresh.values()))
    refused = 0
    for i, entry in fresh.items():
        fine, why, gaps = ran[entry["sourceId"]]
        spot = f"f{entry['face']}a{entry['ability']}"
        if fine or not (why or any(spot in str(g) for g in gaps)):
            out[tuple(entry[k] for k in KEY)] = entry
        else:
            refused += 1
            given_up[key(lines[i])] = "refused by the engine"
            print(f"refused by the engine: {i} {(why or gaps)[:1]}")
    save(work.dir / "left.json", given_up)
    save(args.out, json.dumps({"version": 1, "lines": [out[k] for k in sorted(out)]}, indent=0))
    whole = sum(fine for fine, _, _ in ran.values())
    print(f"{old} lines before, {len(out)} now; {whole} of {len(ran)} new cards read fully; "
          f"{refused} refused by the engine" + "".join(f", {n} {s}" for s, n in sorted(count.items())))


def like(work, args):
    text = " ".join(args.text)
    catalog = work.catalog()
    if args.node:
        found = sorted((c for c in catalog if re.search(args.node, compact(c["ast"]))),
                       key=lambda c: len(compact(c["ast"])))[:args.n]
    else:
        found = Finder(catalog).like(text, args.n)
    for c in found:
        print(f"{c['type']}: {c['text']}\n   {compact(c['ast'])[:1200]}")
    if not found and args.node:
        near = difflib.get_close_matches(args.node, work.load("lore.json")["known"], 5, 0.4)
        print(f"nothing; close parts: {near}")


def show(work, args):
    """Nodes as JSON for the texts, one per line, to copy pieces from."""
    del work
    for text, nodes in zip(args.text, read([(args.type, t.replace("\\n", "\n")) for t in args.text])):
        print(text if nodes else f"NOT READ {text}")
        print(f"   {json.dumps(nodes)}" if nodes else "   " + stops([(args.type, text)]))


def status(work, args):
    total = collections.Counter()
    for name in work.batches():
        ids, given = answers(work, name)
        seen = verdicts(work, name)
        good = sum(seen.get(i, {}).get("ok") is True for i in ids)
        bad = sum(seen.get(i, {}).get("ok") is False for i in ids)
        if args.skips:
            for i in ids:
                if "skip" in given.get(i, {}):
                    print(f"{i} {given[i]['skip']}")
            continue
        done = {"lines": len(ids), "answered": sum(i in given for i in ids),
                "skipped": sum("skip" in given.get(i, {}) for i in ids), "good": good, "wrong": bad}
        total.update(done)
        print(name, ", ".join(f"{v} {k}" for k, v in done.items()))
    if not args.skips:
        print("all", ", ".join(f"{v} {k}" for k, v in total.items()))


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--work", default=os.environ.get("CARD_WORK"),
                   help="work folder outside the repository (or CARD_WORK)")
    sub = p.add_subparsers(dest="command", required=True)
    c = sub.add_parser("scan", help="read the cache: unread lines, readable examples, rules")
    c.add_argument("--cache", required=True)
    c.add_argument("--readings", help="definitions that exist already")
    c.add_argument("--all", action="store_true", help="also cards that no format allows")
    c.set_defaults(run=scan)
    c = sub.add_parser("split", help="make batches, most played cards first")
    c.add_argument("--cards", type=int, default=200)
    c.add_argument("--card", action="append", help="only the card of this name")
    c.add_argument("--size", type=int, default=12, help="cards for each batch")
    c.add_argument("--lines", type=int, default=2, help="leave out cards with more unread lines")
    c.add_argument("--start", type=int, default=0, help="leave out this many cards first")
    c.add_argument("--last", action="store_true", help="least played cards first")
    c.add_argument("--without", help="file with ids of lines to leave out")
    c.add_argument("--again", action="store_true", help="also lines that earlier rounds gave up")
    c.add_argument("--failed", action="store_true", help="what earlier batches got wrong")
    c.set_defaults(run=split)
    for name, run, text in (("try", try_batch, "compile, check and run the answers of a batch"),
                            ("review", review, "write the sheet for the checker of a batch")):
        c = sub.add_parser(name, help=text)
        c.add_argument("batch")
        c.set_defaults(run=run)
        if name == "try":
            c.add_argument("--all", action="store_true", help="print good answers too")
    c = sub.add_parser("merge", help="put the checked definitions into one file")
    c.add_argument("--readings", help="definitions that exist already")
    c.add_argument("--out", required=True)
    c.add_argument("--batches", nargs="*")
    c.set_defaults(run=merge)
    c = sub.add_parser("like", help="readable lines that resemble a text, with their nodes")
    c.add_argument("text", nargs="*")
    c.add_argument("--node", help="pattern to find in the nodes instead")
    c.add_argument("-n", type=int, default=4)
    c.set_defaults(run=like)
    c = sub.add_parser("show", help="the nodes of texts as JSON")
    c.add_argument("--type", default="Creature", choices=KINDS)
    c.add_argument("text", nargs="+")
    c.set_defaults(run=show)
    c = sub.add_parser("status", help="progress of every batch")
    c.add_argument("--skips", action="store_true", help="list the skipped lines and why")
    c.set_defaults(run=status)
    args = p.parse_args()
    if not args.work:
        p.error("give --work or set CARD_WORK")
    args.run(Work(args.work), args)


if __name__ == "__main__":
    main()
