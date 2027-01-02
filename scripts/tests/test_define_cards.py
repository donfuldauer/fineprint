# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Tests for the working side of the define-cards skill (REQ-ING-007). The grammar is replaced by
a few fixed readings; all cards and texts are invented.

Run: python3 -m unittest discover -s scripts/tests -v
"""
import contextlib
import importlib.util
import gzip
import io
import json
import pathlib
import re
import tempfile
import types
import unittest
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[2]
SKILL = ROOT / ".claude" / "skills" / "define-cards"
SPEC = importlib.util.spec_from_file_location("cards", SKILL / "scripts" / "cards.py")
cards = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cards)

YOU = {"ref": "CONTROLLER"}


def ability(*effect, **more):
    return {"abilityId": "@", "kind": "TRIGGERED", "trigger": {
        "mode": "EVENT", "event": {"kind": "ENTERS", "subject": {"ref": "SELF"}}},
        **more, "effect": list(effect)}


def gain(n):
    return {"op": "GAIN_LIFE", "player": YOU, "amount": {"LITERAL": n}}


def draw(n):
    return {"op": "DRAW", "player": YOU, "count": {"LITERAL": n}}


def hit():
    return ability({"op": "DESTROY", "objects": {"ref": "TARGET", "slot": 0}},
                   targets=[{"slot": 0, "min": 1, "max": 1, "selector": {"pred": "IS_CREATURE"}}])


def fake_read(pairs):
    """Reads `Enter: gain N.`, `Enter: draw N.`, `Enter: hit.` and `if` with a life total."""
    out = []
    for _, text in pairs:
        m = re.fullmatch(r"When ~ enters, (?:if you have (\d+) or more life, )?(.*)", text)
        if not m:
            out.append(None)
            continue
        life = re.fullmatch(r"you gain (\d+) life\.", m[2])
        cards_drawn = re.fullmatch(r"draw (\d+)\.", m[2])
        if life or cards_drawn:
            node = ability(gain(int(life[1])) if life else draw(int(cards_drawn[1])))
        elif m[2] == "destroy target creature.":
            node = hit()
        else:
            out.append(None)
            continue
        if m[1]:
            node["interveningIf"] = {"pred": "COMPARE", "cmp": "GE", "lhs": {"LIFE": 1},
                                     "rhs": {"LITERAL": int(m[1])}}
        out.append([node])
    return out


LINE = {"card": "Test Lizard", "type": "Creature", "text": "When ~ enters, draw 2."}


def answer(**fields):
    with mock.patch.object(cards, "read", fake_read):
        return cards.compile_answer({"id": "0.0.0", "does": "x", **fields}, dict(LINE))


class Answers(unittest.TestCase):
    def test_the_first_words_that_read_are_kept(self):
        entry, nodes = answer(words=["Nonsense.", "When ~ enters, draw 2."])
        self.assertEqual(entry, {"words": "When Test Lizard enters, draw 2."})
        self.assertEqual(nodes, [ability(draw(2))])

    def test_unread_words_name_the_sentence(self):
        with self.assertRaisesRegex(cards.Refused, "only this part isn't read: «frobnicate.»"):
            answer(words=["When ~ enters, frobnicate."])

    def test_holes_are_filled(self):
        few = {"pred": "COMPARE", "cmp": "LE", "lhs": {"HAND": 1}, "rhs": {"LITERAL": 5}}
        entry, _ = answer(words=["When ~ enters, if [if few], [do both]."],
                          fill={"few": few, "both": [draw(1), gain(3)]})
        self.assertEqual(entry, {"abilities": [ability(draw(1), gain(3), interveningIf=few)]})
        entry, _ = answer(words=["When ~ enters, draw [n x]."], fill={"x": {"COUNT": {}}})
        self.assertEqual(entry["abilities"][0]["effect"][0]["count"], {"COUNT": {}})
        with self.assertRaisesRegex(cards.Refused, "unused hole"):
            answer(words=["When ~ enters, draw 2."], fill={"x": 1})

    def test_edits_change_the_nodes_in_order(self):
        entry, _ = answer(words="When ~ enters, draw 2.", edits=[
            {"at": "/0/effect", "add": [gain(1)]}, {"at": "/0/effect/0", "drop": True},
            {"at": "/0/effect/0/amount/LITERAL", "to": 4}])
        self.assertEqual(entry["abilities"], [ability(gain(4))])
        for bad in ({"at": "/0/effect/7", "to": 1}, {"at": "0", "to": 1}, {"at": "/0"}):
            with self.assertRaises(cards.Refused):
                answer(words="When ~ enters, draw 2.", edits=[bad])

    def test_joined_texts_keep_their_own_targets(self):
        text = "When ~ enters, destroy target creature."
        entry, _ = answer(join=[text, "When ~ enters, draw 2.", text])
        node = entry["abilities"][0]
        self.assertEqual([t["slot"] for t in node["targets"]], [0, 1])
        self.assertEqual([e.get("objects", {}).get("slot") for e in node["effect"]], [0, None, 1])

    def test_answers_without_the_reading_or_with_two_ways_are_refused(self):
        with self.assertRaisesRegex(cards.Refused, "does is missing"):
            answer(does=" ", words="When ~ enters, draw 2.")
        with self.assertRaisesRegex(cards.Refused, "exactly one"):
            answer(words="When ~ enters, draw 2.", abilities=[ability(draw(2))])
        with self.assertRaisesRegex(cards.Refused, "unknown field"):
            answer(abilities=[ability(draw(2))], note="x")

    def test_ids_and_places_are_made_neutral(self):
        inner = {"abilityId": "f0a1.x", "kind": "KEYWORD"}
        nodes = cards.clean([[{"abilityId": "f0a1", "textSpan": [0, 1], "effect": [inner]}]])
        self.assertEqual(nodes[0]["abilityId"], "@")
        self.assertNotIn("textSpan", nodes[0])
        self.assertTrue(nodes[0]["effect"][0]["abilityId"].startswith("@."))


class Doubts(unittest.TestCase):
    def setUp(self):
        catalog = [{"type": "Creature", "text": f"When ~ enters, you may draw {n}.",
                    "ast": [ability({"op": "MAY", "body": [draw(n)]})]} for n in range(1, 41)]
        catalog += [{"type": "Creature", "text": f"When ~ enters, you gain {n} life.",
                     "ast": [ability(gain(n))]} for n in range(1, 161)]
        lore = cards.learn(catalog)
        self.lore = {**lore, "known": set(lore["known"])}
        self.text = "When ~ enters, you may draw 3."

    def test_a_right_definition_raises_none(self):
        nodes = [ability({"op": "MAY", "body": [draw(3)]})]
        self.assertEqual(cards.doubts(self.text, nodes, self.lore), [])

    def test_lost_and_invented_parts_and_numbers_are_named(self):
        lost = cards.doubts(self.text, [ability(draw(3))], self.lore)
        self.assertTrue(any("no op=MAY" in d for d in lost), lost)
        number = cards.doubts(self.text, [ability({"op": "MAY", "body": [draw(2)]})], self.lore)
        self.assertEqual(number, ["the number 3 is missing"])
        other = [ability({"op": "MAY", "body": [draw(3), {"op": "INVENTED"}]})]
        self.assertTrue(any("no readable card uses op=INVENTED" in d
                            for d in cards.doubts(self.text, other, self.lore)))

    def test_a_left_out_sentence_is_named(self):
        text = "When ~ enters, you may draw 3. You gain 2 life. (You may not.)"
        nodes = [ability({"op": "MAY", "body": [draw(3), gain(2)]})]
        whole = cards.doubts(text, nodes, self.lore, text)
        self.assertFalse(any("fewer sentences" in d for d in whole), whole)
        short = cards.doubts(text, nodes, self.lore, "When ~ enters, you may draw 3.")
        self.assertTrue(any("fewer sentences" in d for d in short), short)

    def test_a_second_other_target_and_a_bound_link_are_named(self):
        text = "Tap target creature and another target creature."
        nodes = [ability({"op": "DRAW"})]
        nodes[0]["targets"] = [{"slot": 0}, {"slot": 1}]
        self.assertTrue(any('no "previous"' in d for d in cards.doubts(text, nodes, self.lore)))
        nodes[0]["targets"][1]["previous"] = "DIFFERENT"
        self.assertFalse(any('no "previous"' in d for d in cards.doubts(text, nodes, self.lore)))
        nodes[0]["linkIds"] = ["action.linked.exiled.shared.f0a1"]
        found = cards.doubts(text, nodes, self.lore)
        self.assertTrue(any("bound to one line" in d for d in found), found)


class Rounds(unittest.TestCase):
    """split, review, merge and scan on two invented cards, without the engine."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.work = cards.Work(folder.name)
        face = {"types": [[], ["Creature"], ["Lizard"]], "cost": "{1}", "stats": ["1", "1", None]}
        cards.save(self.work.dir / "unread.json", [
            {"id": f"id{i}", "name": f"Test Lizard {i}", "layout": "normal",
             "faces": [{**face, "name": f"Test Lizard {i}", "text": "When ~ enters, draw 2."}],
             "unread": [{"sourceId": f"id{i}", "face": 0, "ability": 0, "textHash": "h",
                         "line": "When this creature enters, draw 2."}]} for i in range(3)])
        cards.save(self.work.dir / "catalog.jsonl", json.dumps(
            {"type": "Creature", "text": "When ~ enters, draw 1.", "ast": [ability(draw(1))]}))
        cards.save(self.work.dir / "lore.json", {"known": [], "needs": {}, "calls": {}})
        for name, value in (("read", fake_read), ("trial", lambda _, entries: {
                e["sourceId"]: (True, [], []) for e in entries})):
            patch = mock.patch.object(cards, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def run_quietly(self, command, **args):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            command(self.work, types.SimpleNamespace(**args))
        return out.getvalue()

    def split(self, **args):
        return self.run_quietly(cards.split, **{
            "cards": 9, "size": 9, "lines": 2, "start": 0, "last": False, "without": None,
            "failed": False, "again": False, "card": None, **args})

    def test_only_checked_definitions_count_and_given_up_lines_stay_out(self):
        self.split()
        words = {"does": "x", "words": "When ~ enters, draw 2."}
        cards.save(self.work.dir / "answers/001.jsonl", "\n".join(map(json.dumps, [
            {"id": "0.0.0", **words}, {"id": "1.0.0", **words},
            {"id": "2.0.0", "skip": "engine: no way"}])))
        self.run_quietly(cards.review, batch="001")
        sheet = (self.work.dir / "checks/001.md").read_text()
        self.assertIn("DEFINITION", sheet)
        cards.save(self.work.dir / "checks/001.jsonl",
                   '{"id":"0.0.0","ok":true}\n{"id":"1.0.0","ok":false,"why":"other"}')
        out = self.work.dir / "out.json"
        self.run_quietly(cards.merge, readings=None, out=out, batches=None)
        merged = json.loads(out.read_text())
        self.assertEqual([e["sourceId"] for e in merged["lines"]], ["id0"])
        self.assertEqual(set(merged["lines"][0]), {*cards.KEY, "words"})
        self.assertIn("1 cards in 1 batches", self.split(failed=True))
        self.assertIn("earlier try: other", (self.work.dir / "batches/002.md").read_text())
        unread = (self.work.dir / "unread.json").read_text()
        with contextlib.redirect_stdout(io.StringIO()):
            cards.archive(self.work)
        cards.save(self.work.dir / "unread.json", unread)
        self.assertIn("1 cards", self.split())
        for old in (self.work.dir / "batches").iterdir():
            old.unlink()
        self.assertIn("3 cards", self.split(again=True))

    def test_versions_of_a_playable_legend_are_scanned_and_tried_with_it(self):
        names = ("Test Legend", "Test Legend, Lizard Form", "Test Stranger")
        parts = [{"component": "combo_piece", "name": n} for n in names[:2]]
        raw = [{"oracle_id": f"id{i}", "name": n, "digital": True, "layout": "normal",
                "legalities": {"historic": "legal" if i == 0 else "not_legal"},
                "keywords": ["Specialize"] if i == 0 else [],
                "all_parts": parts if i < 2 else []} for i, n in enumerate(names)]
        face = {"types": [[], ["Creature"], ["Lizard"]], "text": "Unread."}
        rows = [{"id": r["oracle_id"], "name": r["name"], "layout": "normal",
                 "faces": [{**face, "name": r["name"]}],
                 "lines": [{"sourceId": r["oracle_id"], "face": 0, "ability": 0, "textHash": "h",
                            "line": "Unread.", "ast": None}]} for r in raw]
        with mock.patch.object(cards, "source", lambda _: raw), \
                mock.patch.object(cards, "engine", lambda _: rows):
            self.run_quietly(cards.scan, cache=".", readings=None, all=False)
        self.assertEqual([c["id"] for c in self.work.load("unread.json")], ["id0", "id1"])
        path = self.work.dir / "small/scryfall/oracle-cards.json"
        small = [json.loads(x) for x in gzip.decompress(path.read_bytes()).splitlines()]
        self.assertEqual({r["name"]: r["usedBy"] for r in small},
                         {names[0]: ["id0", "id1"], names[1]: ["id0", "id1"]})

    def test_card_data_stays_out_of_the_repository(self):
        with self.assertRaises(SystemExit):
            cards.Work(ROOT / "somewhere")


class Texts(unittest.TestCase):
    def test_every_example_in_the_format_is_json(self):
        text = (SKILL / "references" / "format.md").read_text(encoding="utf-8")
        blocks = re.findall(r"```json\n(.*?)```", text, re.S)
        self.assertGreater(len(blocks), 4)
        for block in blocks:
            row = json.loads(block)
            self.assertTrue("lines" in row or not set(row) - cards.FIELDS)

    def test_the_agents_exist_for_both_harnesses(self):
        for name in ("card-writer", "card-checker"):
            for folder in (".claude", ".agents"):
                text = (ROOT / folder / "agents" / f"{name}.md").read_text(encoding="utf-8")
                self.assertIn(f"name: {name}\n", text)

    def test_names_and_reminders_are_left_out(self):
        self.assertEqual(cards.plain("Test Lizard, Fast One attacks. (It moves.)",
                                     "Test Lizard, Fast One"), "~ attacks.")
        self.assertEqual(cards.plain("When this creature dies", "Other"), "When ~ dies")


if __name__ == "__main__":
    unittest.main()
