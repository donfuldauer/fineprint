// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Deck } from "@fineprint/wasm";
import type { SideboardRequest, UiDeps } from "./contract";
import { deckRow, dragging, peek } from "./deckRows";
import { attrs, button, dismiss, el, iconButton, modal, segmented, sounds } from "./dom";
import { icon } from "./icons";
import { issueRule } from "./reasons";
import { showDetail } from "./sheets";
import "./deckBuilder.css";

type Pile = "main" | "sideboard";
const PILES: Record<Pile, { title: string; other: Pile; to: string }> = {
  main: { title: "Main deck", other: "sideboard", to: "to the sideboard" },
  sideboard: { title: "Sideboard", other: "main", to: "to the main deck" },
};
const total = (rows: Deck[Pile]) => rows.reduce((n, row) => n + Number(row.count), 0);
const counts = (rows: Deck[Pile]) => {
  const out = new Map<string, number>();
  for (const { cardDefId, count } of rows) out.set(cardDefId, (out.get(cardDefId) ?? 0) + Number(count));
  return out;
};

/** Covers the screen until the named player has the device, then shows the deck. */
export function showSideboard(host: HTMLElement, deps: UiDeps, ask: SideboardRequest): HTMLDialogElement {
  const sheet = modal(host, "lx-builder lx-side", ask.title);
  sheet.dataset.sticky = "true";
  sounds(sheet, deps.sound);
  if (ask.cover) {
    sheet.classList.add("lx-handoff");
    sheet.append(el("div", "box", el("span", "seal", icon("lens")), el("p", "", "Pass the device to"), el("h2", "", ask.player),
      button("lx-primary", () => { sheet.classList.remove("lx-handoff"); open(); }, el("b", "", "Show my deck"), el("small", "", "Only " + ask.player + " should be looking"))));
  } else open();
  sheet.showModal();
  return sheet;

  function open() {
    const piles = { main: counts(ask.deck.main), sideboard: counts(ask.deck.sideboard) };
    const before = counts(ask.original.main);
    // Every card that either pile may hold keeps its place in the list.
    const kind = (id: string) => { const types = ask.face(id).types; return types.includes("LAND") ? 2 : types.includes("CREATURE") ? 0 : 1; };
    const ids = [...new Set([...piles.main.keys(), ...piles.sideboard.keys()])]
      .sort((a, b) => kind(a) - kind(b) || ask.face(a).name.localeCompare(ask.face(b).name));
    const leaders = ask.deck.commandZone ?? [];
    const rowsOf = (pile: Pile) => ids.filter((id) => piles[pile].get(id)).map((cardDefId) => ({ cardDefId, count: piles[pile].get(cardDefId)! }));
    const deck = (): Deck => ({ ...ask.deck, main: rowsOf("main"), sideboard: rowsOf("sideboard") });
    let first = true, version = 0;

    const heads = { main: el("h2"), sideboard: el("h2") };
    const lists = {
      main: attrs(el("div", "db-list"), { role: "list", "aria-label": "Main deck", "data-from": "main", "data-drop": "main" }),
      sideboard: attrs(el("div", "db-list"), { role: "list", "aria-label": "Sideboard", "data-from": "sideboard", "data-drop": "sideboard" }),
    };
    const report = attrs(el("div", "db-report"), { role: "status" });
    const start = button("lx-primary", () => { dismiss(sheet); ask.done(deck(), first); }, el("b", "", ask.action));
    const reset = button("lx-button", () => {
      piles.main = counts(ask.original.main);
      piles.sideboard = counts(ask.original.sideboard);
      changed();
    }, "Reset to original deck");

    function move(id: string, from: Pile) {
      const to = PILES[from].other;
      piles[from].set(id, piles[from].get(id)! - 1);
      piles[to].set(id, (piles[to].get(id) ?? 0) + 1);
      deps.sound.sfx("card.hover");
      changed();
    }
    function draw(pile: Pile) {
      const list = lists[pile], { title, to } = PILES[pile], rows = rowsOf(pile), scroll = list.scrollTop;
      const focused = list.contains(document.activeElement) ? (document.activeElement as HTMLElement).getAttribute("aria-label") : null;
      heads[pile].textContent = title + " · " + total(rows);
      list.replaceChildren(...rows.map(({ cardDefId: id, count }) => {
        const face = ask.face(id), by = (piles.main.get(id) ?? 0) - (before.get(id) ?? 0);
        // A leader stays in the main deck.
        const stays = pile === "main" && count <= leaders.filter((x) => x === id).length, inspect = () => showDetail(host, deps, face);
        const row = deckRow(deps, {
          id, face, count, label: "Move one " + face.name + " " + to, click: () => { if (!stays) move(id, pile); }, inspect,
          marks: [pile === "main" && by > 0 && el("span", "swap in", "+" + by), pile === "sideboard" && by < 0 && el("span", "swap out", "+" + -by)],
          tools: [iconButton("search", "Inspect " + face.name, inspect, "small")],
        });
        row.querySelector<HTMLButtonElement>(".db-label")!.disabled = stays;
        return row;
      }));
      if (!rows.length) list.append(el("p", "lx-hint", pile === "main" ? "Your main deck is empty." : "Your sideboard is empty."));
      list.scrollTop = scroll;
      if (focused) ([...list.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === focused && !b.disabled) ?? list.querySelector("button") ?? reset).focus({ preventScroll: true });
    }
    /** The engine decides whether the deck is legal. */
    async function changed() {
      const mine = ++version;
      draw("main");
      draw("sideboard");
      start.disabled = true;
      report.dataset.state = "";
      report.textContent = "Checking deck…";
      let problem = "";
      try {
        const { valid, errors } = await ask.check(deck());
        if (!valid) {
          const [issue] = errors, id = issue?.cardDefId;
          const said = id ? (issue.message ?? "").split(id).join(ask.face(id).name) : issue?.message ?? "";
          problem = issue ? issueRule(issue.code) + ": " + said : "This deck is not legal here.";
        }
      } catch (error) {
        problem = error instanceof Error ? error.message : "The deck could not be checked.";
      }
      if (mine !== version) return;
      report.dataset.state = problem ? "error" : "valid";
      report.textContent = problem || "Ready to play";
      start.disabled = !!problem;
    }

    const heading = attrs(el("h1", "", ask.title), { tabindex: -1 });
    sheet.replaceChildren(el("section", "db-shell",
      el("header", "db-top", heading, el("p", "lx-hint", ask.score), reset),
      el("div", "db-body", ...(["main", "sideboard"] as const).map((pile) => el("section", "db-draft", heads[pile], lists[pile]))),
      el("footer", "db-foot", report,
        ask.opponent === null ? el("p", "lx-hint", ask.starts) : el("div", "field", el("span", "", "You lost last, so you choose who starts."),
          segmented("Who starts", [{ value: true, text: "I go first" }, { value: false, text: ask.opponent + " goes first" }], first, (v) => { first = v; })),
        el("div", "actions", button("lx-button", () => { dismiss(sheet); ask.leave(); }, "Leave the match"), start))));
    draw("main");
    draw("sideboard");
    for (const pile of ["main", "sideboard"] as const) peek(sheet, deps, lists[pile], ask.face);
    dragging(sheet, (id) => ask.face(id).name, (id, from, to) => {
      const stays = from === "main" && piles.main.get(id)! <= leaders.filter((x) => x === id).length;
      if (to && !stays) move(id, from as Pile);
    });
    if (sheet.open) heading.focus({ preventScroll: true });
  }
}
