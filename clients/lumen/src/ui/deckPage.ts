// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// All decks of a format with their pictures: open, copy, rename, delete, play.
import type { CardFace } from "../contracts";
import type { DeckDraft, DeckListing, MenuState, UiDeps } from "./contract";
import { deckText, total } from "./catalog";
import { catalogOf, confirmAction, copyDeck, errorText, select, type Opening } from "./deckBuilder";
import { artwork, attrs, button, el, hue, iconButton, modal, picture } from "./dom";
import { icon } from "./icons";

/** The front of a deck: its illustration, or the picture of its leading card. */
export function deckFront(deps: UiDeps, deck: DeckListing | DeckDraft, card: CardFace | undefined, colors: readonly string[] = []) {
  if ("hero" in deck && deck.hero) return artwork(deps.artUrl(deck.hero), "cover", colors);
  const node = el("span", "lx-art cover ready", card && el("span", "crop", picture(deps.portrait, card, 260)));
  node.style.setProperty("--hue", hue(colors));
  return node;
}

export interface DeckPage {
  format: string;
  open(opening: Opening): void;
  play(format: string, index: number): void;
  /** The deck at this index is gone, and later ones moved up. */
  removed(format: string, index: number): void;
  /** Another format was chosen, or the list changed. */
  refresh(format: string): void;
}

export function deckPage(host: HTMLElement, state: MenuState, deps: UiDeps, { format, open, play, removed, refresh }: DeckPage): { sub: HTMLElement; body: HTMLElement[] } {
  const editor = state.editor!, cards = catalogOf(state), { decks } = state.decksFor(format), draft = editor.draft();
  const problem = attrs(el("p", "alert"), { role: "alert" });
  const formats = select("Deck format", state.formats.map((f) => [f.id, f.name]));
  formats.value = format;
  formats.onchange = () => refresh(formats.value);
  const attempt = (work: () => void) => { try { work(); refresh(format); } catch (e) { problem.textContent = errorText(e); } };
  const coverFace = (d: { cover?: string; deck: DeckListing["deck"] }) => {
    const id = d.cover ?? d.deck.commandZone?.[0] ?? d.deck.main.find((r) => { const f = cards.get(r.cardDefId)?.face; return f && !f.types.includes("LAND"); })?.cardDefId ?? d.deck.main[0]?.cardDefId;
    return id ? cards.get(id)?.face : undefined;
  };

  const tile = (cls: string, label: string, click: () => void, picture: Node, title: string, notes: (Node | string | null | false | undefined)[], tools: HTMLElement[] = []) => {
    const front = attrs(button("face", click, picture, el("span", "shade"), el("span", "words", el("b", "", title), ...notes)), { "aria-label": label });
    return el("article", "db-deck " + cls, front, tools.length > 0 && el("div", "tools", ...tools));
  };
  const colors = (list: DeckListing["colors"] = []) => el("span", "colors", ...list.map((c) => deps.manaGlyph(c, 20)));
  const size = (d: DeckListing) => total(d.deck.main) + " cards" + (d.deck.sideboard.length ? ", " + total(d.deck.sideboard) + " in the sideboard" : "");

  const grid = el("div", "db-decks");
  if (draft) grid.append(tile("draft", "Continue " + (draft.name || "your deck"), () => open({ format: draft.format, draft }), deckFront(deps, draft, coverFace(draft)), draft.name || "New deck",
    [el("small", "state", "Not saved yet"), el("small", "", (state.formats.find((f) => f.id === draft.format)?.name ?? draft.format) + " · " + total(draft.deck.main) + " cards")],
    [button("lx-button", () => open({ format: draft.format, draft }), "Continue"),
      iconButton("graveyard", "Discard the unsaved deck", () => confirmAction(host, "Discard the unsaved deck?", "", "Discard", () => attempt(() => editor.keep(null))), "small")]));
  grid.append(tile("new", "New deck", () => open({ format }), el("span", "lx-art cover", icon("plus")), "New deck", [el("small", "", "Start from nothing")],
    [button("lx-button", () => open({ format, importing: true }), icon("upload"), "Import list")]));
  decks.forEach((d, i) => {
    const mine = !!d.localId;
    const rename = () => {
      const sheet = modal(host, "lx-builder-popup", "Rename deck"), input = attrs(el("input"), { "aria-label": "Deck name", maxlength: 80 });
      input.value = d.name;
      const go = () => { const name = input.value.trim(); if (!name) return; sheet.close(); attempt(() => editor.save(format, { ...d, name }, d.localId)); };
      input.onkeydown = (e) => { if (e.key === "Enter") go(); };
      sheet.append(el("section", "lx-glass", el("h2", "", "Rename deck"), input, el("div", "actions", button("lx-button", () => sheet.close(), "Cancel"), button("lx-button", go, "Rename"))));
      sheet.showModal();
      input.select();
    };
    const copy = () => attempt(() => editor.save(format, { ...d, id: undefined, localId: undefined, name: (d.name.slice(0, 74) + " copy"), deck: copyDeck(d.deck) }));
    const list = iconButton("log", "Copy the list of " + d.name, () => navigator.clipboard.writeText(deckText(d.name, d.deck, cards, false)).then(() => { problem.textContent = "The list of " + d.name + " is copied."; }, () => { problem.textContent = "The browser does not allow copying here."; }), "small");
    const start = button("lx-button", () => play(format, i), icon("play"), "Play");
    start.disabled = !!d.unfinished;
    grid.append(tile(d.unfinished ? "unfinished" : "", (mine ? "Edit " : "Edit a copy of ") + d.name, () => open({ format, listing: d }), deckFront(deps, d, coverFace(d), d.colors), d.name,
      [colors(d.colors), el("small", "", mine ? size(d) : "Supplied deck · " + size(d)), d.unfinished && el("small", "state", "Not ready to play")],
      [start, iconButton("library", "Copy " + d.name, copy, "small"), list,
        ...(mine ? [iconButton("spell", "Rename " + d.name, rename, "small"),
          iconButton("graveyard", "Delete " + d.name, () => confirmAction(host, "Delete “" + d.name + "” from this device?", "", "Delete", () => attempt(() => { editor.remove(format, d.localId!); removed(format, i); })), "small")] : [])]));
  });
  return { sub: el("div", "db-gallery", formats), body: [problem, grid] };
}
