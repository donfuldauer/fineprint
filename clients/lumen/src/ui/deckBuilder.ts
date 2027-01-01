// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Deck } from "@fineprint/wasm";
import type { CardFace } from "../contracts";
import type { DeckCheck, DeckIssue } from "../host/protocol";
import { cardWall, type Wall } from "./cardWall";
import {
  basicLands, Catalog, COLORS, coverOf, deckColors, deckText, frontName, grouped, isLand, leaderColors, noFilters, statsOf, suggestLands, total,
  type Entry, type Grouping, type Rows, type Sort,
} from "./catalog";
import type { DeckDraft, DeckListing, MenuState, UiDeps } from "./contract";
import { deckRow, dragging, peek } from "./deckRows";
import { attrs, button, colorName, el, hue, iconButton, modal, picture, plural, segmented, sounds } from "./dom";
import { icon } from "./icons";
import { gapLines, issueRule } from "./reasons";
import { showDetail } from "./sheets";
import "./deckBuilder.css";

type Zone = "main" | "sideboard" | "commandZone";
const ZONES: Record<Zone, { title: string; place: string; empty: string }> = {
  main: { title: "Main deck", place: "the main deck", empty: "Click a card to add it." },
  sideboard: { title: "Sideboard", place: "the sideboard", empty: "Drag cards here, or choose the sideboard and click them." },
  commandZone: { title: "Command zone", place: "the command zone", empty: "Drag your leader here." },
};
/** In these formats the command zone holds a deck of its own, with repeats. Elsewhere its cards belong to the main deck too. */
const SEPARATE = ["raid-boss", "world-tour", "carnival"];
const MOST = 1000, STEPS = 200;
const PLACE = "lumen.builder.v1";
const SORTS: [Sort, string][] = [["color", "Color"], ["value", "Mana value"], ["name", "Name"], ["rarity", "Rarity"]];
const RARITIES = ["common", "uncommon", "rare", "mythic"];
const HELP: [string, string][] = [
  ["t:elf", "type"], ["o:draw", "rules text"], ["c:rg", "both colors"], ["c<=rg", "no other colors"], ["id:rg", "fits a deck of these colors"], ["mv<=2", "mana value"],
  ["pow>=4 tou<3", "power, toughness"], ["r>=rare", "rarity"], ["s:abc", "set"], ["is:basic", "also land, spell, permanent, multicolor, unread"],
  ["-t:elf", "not"], ["t:elf or t:orc", "either"], ["\"any target\"", "these words together"], ["(a or b) c", "brackets"],
];
export const errorText = (e: unknown) => e instanceof Error ? e.message : "Unable to read this deck.";
const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1).toLowerCase();
const totals = (deck: Deck) => total(deck.main) + " main · " + total(deck.sideboard) + " sideboard" + (deck.commandZone?.length ? " · " + deck.commandZone.length + " command" : "");

export function select(label: string, choices: [string, string][]) {
  const field = attrs(el("select"), { "aria-label": label });
  for (const [id, title] of choices) field.add(new Option(title, id));
  return field;
}
export function confirmAction(host: HTMLElement, title: string, text: string, action: string, yes: () => void, other = "Cancel", no?: () => void) {
  const dialog = modal(host, "lx-builder-popup", title);
  dialog.append(el("section", "lx-glass", el("h2", "", title), text && el("p", "", text),
    el("div", "actions", button("lx-button", () => { dialog.close(); no?.(); }, other),
      button("lx-button", () => { dialog.close(); yes(); }, action))));
  dialog.showModal();
}

/** Ids are data, never selectors. Consolidate repeated lines before changing counts. */
export function copyDeck(deck: Deck): Deck {
  const merge = (rows: Rows) => {
    const counts = new Map<string, number>();
    for (const row of rows) counts.set(row.cardDefId, row.count + (counts.get(row.cardDefId) ?? 0));
    return Array.from(counts, ([cardDefId, count]) => ({ cardDefId, count }));
  };
  return { main: merge(deck.main), sideboard: merge(deck.sideboard), commandZone: [...deck.commandZone ?? []] };
}
/** What the list needs to show for a deck. */
export const listingOf = (name: string, deck: Deck, cards: Catalog, cover?: string, unfinished = false): DeckListing => ({
  name, description: totals(deck), colors: deckColors(deck, cards), hero: coverOf(deck, cards, cover)?.art || undefined,
  cover: coverOf(deck, cards, cover)?.id, unfinished: unfinished || undefined, deck: copyDeck(deck),
});

/** Searching tens of thousands of cards needs some preparation, so the result stays for as long as the cards. */
const known = new WeakMap<CardFace[], Catalog>();
export function catalogOf(state: MenuState): Catalog {
  let cards = known.get(state.cards);
  if (!cards) known.set(state.cards, (cards = new Catalog(state.cards)));
  return cards;
}

export interface Opening {
  format: string;
  /** Deck to change. Without a local id it is copied. Missing for a new deck. */
  listing?: DeckListing;
  /** Goes on with this draft. */
  draft?: DeckDraft;
  /** Starts with the sheet for a deck list. */
  importing?: boolean;
}

/** `done` runs after saving, with the place of the deck in the list of its format. */
export function buildDeck(host: HTMLElement, state: MenuState, deps: UiDeps, opening: Opening,
  done: (format: string, index: number) => void, news: HTMLElement): HTMLDialogElement {
  const editor = state.editor!, cards = catalogOf(state);
  const label = (id: string) => cards.get(id)?.face.name ?? id;
  const sheet = modal(host, "lx-builder", "Deck builder");
  const place = { width: 11, sort: "color" as Sort, only: true, grouping: "type" as Grouping, ...stored() };
  const filters = { ...noFilters(), sort: place.sort, only: place.only };
  /** What the draft started from. */
  const source = opening.listing ?? (opening.draft?.localId ? state.decksFor(opening.format).decks.find((d) => d.localId === opening.draft!.localId) : undefined);
  let format = opening.format, localId: string | undefined, deck: Deck, cover: string | undefined, dirty = false;
  let zone: Zone = "main", view: "cards" | "piles" = "cards";
  /** Colors that the leader allows. */
  let limit: number | null = null;
  let past: string[] = [], future: string[] = [], version = 0;
  let checking: ReturnType<typeof setTimeout> | undefined, keeping: ReturnType<typeof setTimeout> | undefined;
  /** Cards with a finding, by id. */
  let flags = new Map<string, "error" | "warning">();

  /* ---------------------------------------------------------- the deck */
  const leaderly = () => format.endsWith("leader"), separate = () => SEPARATE.includes(format);
  const zones = (): Zone[] => ["main", "sideboard", ...(leaderly() || separate() || deck.commandZone?.length ? ["commandZone" as const] : [])];
  const isEmpty = () => !deck.main.length && !deck.sideboard.length && !deck.commandZone?.length;
  const snapshot = () => JSON.stringify([deck, cover ?? null]);
  function restore(text: string) {
    const [next, front] = JSON.parse(text);
    deck = next;
    cover = front ?? undefined;
  }
  /** Every change goes through here, so that it can be undone. `edit` returns a refusal in words, or nothing. */
  function change(edit: () => string | void) {
    const before = snapshot(), refusal = edit();
    if (refusal) return say(refusal);
    if (snapshot() === before) return;
    past.push(before);
    if (past.length > STEPS) past.shift();
    future = [];
    touched();
  }
  function step(from: string[], to: string[]) {
    const next = from.pop();
    if (!next) return;
    to.push(snapshot());
    restore(next);
    touched();
  }
  function touched() {
    dirty = true;
    keepSoon();
    redraw();
    validate();
  }
  function keepSoon() {
    clearTimeout(keeping);
    keeping = setTimeout(keep, 300);
  }
  function keep() {
    clearTimeout(keeping);
    if (dirty) editor.keep(isEmpty() && !localId ? null : { format, localId, name: name.value.trim().slice(0, 80), cover, deck: copyDeck(deck) });
  }
  const countOf = (id: string, where: Zone) => where === "commandZone" ? (deck.commandZone ?? []).filter((c) => c === id).length
    : deck[where].find((r) => r.cardDefId === id)?.count ?? 0;
  function put(id: string, where: Zone, n = 1): string | void {
    if (where !== "commandZone") {
      const rows = deck[where], row = rows.find((r) => r.cardDefId === id);
      if (row) row.count = Math.min(MOST, row.count + n);
      else if (rows.length >= MOST) return "Remove a card first. Each section holds up to 1,000 distinct cards.";
      else rows.push({ cardDefId: id, count: n });
      return;
    }
    const list = deck.commandZone ??= [];
    if (list.length >= MOST) return "Remove a card from the command zone first.";
    if (!separate()) {
      if (list.includes(id)) return "Already in the command zone.";
      if (!countOf(id, "main")) {
        const refusal = put(id, "main");
        if (refusal) return refusal;
      }
    }
    list.push(id);
  }
  function take(id: string, where: Zone, n = 1) {
    if (where === "commandZone") {
      const at = deck.commandZone?.lastIndexOf(id) ?? -1;
      if (at >= 0) deck.commandZone!.splice(at, 1);
      return;
    }
    const rows = deck[where], row = rows.find((r) => r.cardDefId === id);
    if (!row || (row.count -= n) > 0) return;
    rows.splice(rows.indexOf(row), 1);
    // A leader is one of the main deck's cards.
    if (where === "main" && !separate()) deck.commandZone = deck.commandZone?.filter((c) => c !== id);
  }
  function move(id: string, from: Zone, to: Zone): string | void {
    if (from === to || !countOf(id, from)) return;
    if (!separate() && (from === "commandZone" || to === "commandZone")) {
      // The crown comes or goes, and the card stays in the main deck.
      if (from === "commandZone") {
        take(id, from);
        return to === "sideboard" ? move(id, "main", to) : undefined;
      }
      return from === "main" ? put(id, to) : put(id, to) ?? take(id, from);
    }
    return put(id, to) ?? take(id, from);
  }
  const add = (id: string, where = zone) => change(() => put(id, where));

  /* ------------------------------------------------------------ header */
  const formats = select("Deck format", state.formats.map((f) => [f.id, f.name]));
  const name = attrs(el("input"), { "aria-label": "Deck name", maxlength: 80, placeholder: "Name your deck", autocomplete: "off" });
  const undo = iconButton("undo", "Undo", () => step(past, future), "small");
  const redo = iconButton("undo", "Redo", () => step(future, past), "small redo");
  const copied = button("lx-button", async () => {
    let said = "Copied";
    const text = deckText(name.value, deck, cards, separate());
    try { await navigator.clipboard.writeText(text); } catch { said = "Not allowed here"; }
    copied.lastChild!.textContent = said;
    setTimeout(() => { copied.lastChild!.textContent = "Copy list"; }, 1600);
  }, icon("log"), "Copy list");
  const importing = button("lx-button", () => importSheet(host, editor.parse, label, (title, found) => {
    localId = undefined;
    name.value = title.slice(0, 80);
    change(() => {
      deck = copyDeck(found);
      cover = undefined;
      // The list counts a leader among the main deck's cards. A deck of its own is not.
      if (separate()) for (const id of deck.commandZone ?? []) take(id, "main");
    });
    name.focus();
  }, !isEmpty()), icon("upload"), "Import list");
  const discard = button("lx-button", () => confirmAction(host, "Discard your changes?", "", "Discard", () => { editor.keep(null); load(source); }), "Discard changes");
  const save = button("lx-button db-save", () => void store(), icon("check"), "Save deck");
  async function store() {
    if (save.disabled) return;
    save.disabled = true;
    try {
      const mine = copyDeck(deck), playable = await editor.check(format, mine).then((r) => r.valid, () => false);
      const index = editor.save(format, listingOf(name.value.trim() || "New deck", mine, cards, cover, !playable), localId);
      dirty = false;
      clearTimeout(keeping);
      editor.keep(null);
      sheet.close();
      done(format, index);
    } catch (e) {
      save.disabled = false;
      say(errorText(e));
    }
  }
  const leave = () => sheet.close();
  formats.onchange = () => {
    format = formats.value;
    localId = undefined;
    if (zone === "commandZone") zone = "main";
    if (!isEmpty()) touched();
    else { redraw(); validate(); }
    search();
  };
  name.oninput = () => { dirty = true; discard.hidden = false; keepSoon(); };

  /* ----------------------------------------------------------- filters */
  const chips: (() => void)[] = [];
  const pressed = (b: HTMLButtonElement, on: () => boolean) => { chips.push(() => attrs(b, { "aria-pressed": on() })); return b; };
  const flip = <T,>(set: Set<T>, value: T) => { if (!set.delete(value)) set.add(value); search(); };
  const chip = <T,>(set: Set<T>, value: T, text: string, node?: Node) =>
    pressed(attrs(button("chip", () => flip(set, value), node ?? text), { "aria-label": text, title: text }), () => set.has(value));
  const box = attrs(el("input"), { type: "search", "aria-label": "Search collection", placeholder: "Name, type or text, or t:elf mv<=2", autocomplete: "off", spellcheck: "false" });
  let typing: ReturnType<typeof setTimeout> | undefined;
  box.oninput = () => { clearTimeout(typing); typing = setTimeout(() => { filters.text = box.value; search(); }, cards.entries.size > 5000 ? 90 : 0); };
  const wipe = iconButton("close", "Clear search", () => { box.value = filters.text = ""; search(); box.focus(); }, "small");
  const drop = (title: string, count: () => number, ...body: Node[]) => {
    const head = el("summary", "", title), node = el("details", "db-menu", head, el("div", "drop", ...body));
    chips.push(() => { head.textContent = title + (count() ? " · " + count() : ""); node.classList.toggle("on", count() > 0); });
    return node;
  };
  const types = cardTypes(state.cards);
  const sets = select("Set", [["", "All sets"], ...cards.sets.map((s): [string, string] => [s, s])]);
  sets.onchange = () => { filters.set = sets.value; search(); };
  const sort = select("Sort by", SORTS);
  sort.value = filters.sort;
  sort.onchange = () => { place.sort = filters.sort = sort.value as Sort; remember(); search(); };
  const match = pressed(button("chip wide", () => { place.only = filters.only = !filters.only; remember(); search(); }, "Only these"), () => filters.only);
  match.title = "On: no other colors on the card. Off: at least one of these colors.";
  const legal = pressed(button("chip wide", () => { filters.legal = !filters.legal; search(); }, "Legal only"), () => filters.legal);
  legal.title = "Hides cards that this format does not allow";
  const read = pressed(button("chip wide", () => { filters.read = !filters.read; search(); }, "Fully read only"), () => filters.read);
  read.title = "Hides cards with lines that the engine does not read yet";
  const reset = button("lx-button", () => {
    for (const set of [filters.colors, filters.values, filters.types, filters.rarities]) set.clear();
    Object.assign(filters, { text: "", set: "", legal: true, read: false });
    box.value = sets.value = "";
    search();
  }, "Reset filters");
  const colorChips = [...COLORS, "C" as const].map((c) => pressed(attrs(button("chip gem", () => flip(filters.colors, c as string), deps.manaGlyph(c, 24)), { "aria-label": colorName(c), title: colorName(c) }), () => filters.colors.has(c)));
  colorChips.push(pressed(attrs(button("chip gem many", () => flip(filters.colors, "M"), el("i")), { "aria-label": "Multicolor", title: "Multicolor" }), () => filters.colors.has("M")));
  const valueChips = Array.from({ length: 8 }, (_, v) => pressed(attrs(button("chip", () => flip(filters.values, v), v === 7 ? "7+" : String(v)), { "aria-label": "Mana value " + (v === 7 ? "7 or more" : v) }), () => filters.values.has(v)));
  const pick = (key: "types" | "rarities", value: string) => pressed(button("chip", () => flip(filters[key], value), capital(value)), () => filters[key].has(value));
  const help = el("details", "db-menu help", attrs(el("summary", "", "?"), { "aria-label": "Typed searches" }),
    el("div", "drop", el("b", "", "Typed searches"), el("dl", "", ...HELP.flatMap(([code, means]) => [el("dt", "", code), el("dd", "", means)]))));
  const slider = attrs(el("input"), { type: "range", min: 6, max: 24, step: 0.5, "aria-label": "Card size" });
  slider.value = String(place.width);
  slider.oninput = () => { place.width = Number(slider.value); remember(); resize(); };
  const rem = () => parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
  const resize = () => { wall.size(place.width * Math.min(rem(), 20)); wall.node.classList.toggle("tiny", place.width < 7.5); };

  /* -------------------------------------------------------------- wall */
  const summary = attrs(el("span", "lx-hint"), { role: "status" });
  const wall: Wall = cardWall(deps, "Collection results", (cell, face) => {
    if (!cell.dataset.made) {
      cell.dataset.made = "true";
      cell.append(button("db-face", () => add(face.id)), attrs(iconButton("search", "View " + face.name, () => inspect(face.id), "small look"), { "data-sfx": "" }),
        el("span", "badge"), el("span", "caption", frontName(face.name)));
      cell.addEventListener("contextmenu", (e) => { e.preventDefault(); inspect(face.id); });
    }
    const inMain = countOf(face.id, "main"), inSide = countOf(face.id, "sideboard"), inZone = separate() ? countOf(face.id, "commandZone") : 0;
    const n = inMain + inSide + inZone, badge = cell.querySelector<HTMLElement>(".badge")!;
    const text = n ? String(n) + (inSide && inMain ? " · " + inSide + " side" : inSide ? " side" : "") : "";
    if (badge.textContent !== text) badge.replaceWith(Object.assign(el("span", "badge", text), { hidden: !text }));
    const main = cell.querySelector(".db-face")!;
    attrs(main, { "aria-label": "Add " + face.name + " to " + ZONES[zone].place, title: null });
    if (cards.unread(face.id) && !cell.querySelector(".unread"))
      cell.append(attrs(el("span", "unread", icon("warning")), { title: "Some lines of this card do nothing yet", role: "img", "aria-label": "Not fully read" }));
    const rule = cards.legality(face.id, format), bad = rule === "B" ? "Banned" : rule === "N" ? "Not legal" : rule === "R" ? "Restricted" : "";
    let mark = cell.querySelector<HTMLElement>(".rule");
    if (bad && !mark) cell.append((mark = el("span", "rule")));
    if (mark) { mark.textContent = bad; mark.hidden = !bad; }
  });
  wall.node.dataset.from = wall.node.dataset.drop = "catalog";
  const nothing = el("div", "db-none", el("p", "", "No card fits."), button("lx-button", () => reset.click(), "Reset filters"));
  function search(same = false) {
    const { cards: found, odd } = cards.find(filters, format, limit);
    wall.show(found.map((e) => e.face), same);
    summary.textContent = found.length.toLocaleString("en") + (found.length === 1 ? " card" : " cards") + (odd.length ? " · Not understood: " + odd.join(" ") : "");
    nothing.hidden = found.length > 0;
    wipe.hidden = !filters.text;
    legal.hidden = !cards.judges(format) && !leaderly();
    reset.hidden = !(filters.text || filters.set || filters.read || !filters.legal || filters.colors.size || filters.values.size || filters.types.size || filters.rarities.size);
    chips.forEach((sync) => sync());
    if (view === "piles" && !same) show("cards");
  }
  function inspect(id: string, among?: string[]) {
    const list = among ?? wall.results.map((f) => f.id);
    let at = Math.max(0, list.indexOf(id));
    const first = cards.get(id)?.face;
    if (!first) return;
    showDetail(host, deps, first, {
      browse: list.length > 1 ? (by) => cards.get(list[(at = (at + by + list.length) % list.length)])?.face ?? null : undefined,
      unread: async (f) => { const gap = (await state.gaps?.cards([f.id]))?.[f.id]; return gap ? gapLines(gap) : []; },
    });
  }

  /* -------------------------------------------------------- piles */
  const piles = attrs(el("div", "db-piles"), { role: "region", "aria-label": "Deck as pictures" });
  piles.hidden = true;
  const tabs = segmented<"cards" | "piles">("Show", [{ value: "cards", text: "All cards" }, { value: "piles", text: "My deck" }], view, (v) => show(v));
  function show(next: typeof view) {
    view = next;
    [...tabs.children].forEach((b, i) => attrs(b, { "aria-checked": (i === 1) === (view === "piles"), tabindex: (i === 1) === (view === "piles") ? 0 : -1 }));
    wall.node.hidden = view === "piles";
    piles.hidden = view !== "piles";
    if (view === "piles") nothing.hidden = true;
    drawPiles();
  }
  function drawPiles() {
    if (view !== "piles") return;
    const at = [piles.scrollLeft, piles.scrollTop], width = 8.5 * Math.min(rem(), 20);
    const column = (title: string, from: Zone, rows: { id: string; count: number }[]) => attrs(el("section", "pile", el("h3", "", title + " · " + rows.reduce((n, r) => n + r.count, 0)),
      ...rows.map(({ id, count }) => {
        const face = cards.get(id)?.face ?? null;
        const b = attrs(button("db-stack", () => change(() => take(id, from)), picture(deps.portrait, face, width), count > 1 && el("span", "badge", String(count))),
          { "aria-label": "Remove one " + label(id) + " from " + ZONES[from].place, "data-id": id });
        b.addEventListener("contextmenu", (e) => { e.preventDefault(); inspect(id, rows.map((r) => r.id)); });
        return b;
      })), { "data-from": from, "data-drop": from });
    piles.replaceChildren(...grouped(deck.main, cards, "value").map((g) => column(g.title, "main", g.rows)),
      ...(deck.sideboard.length ? [column("Sideboard", "sideboard", grouped(deck.sideboard, cards, "value").flatMap((g) => g.rows))] : []));
    if (isEmpty()) piles.append(el("p", "lx-hint", "Your deck is empty."));
    [piles.scrollLeft, piles.scrollTop] = at;
  }

  /* --------------------------------------------------------- deck panel */
  const front = attrs(button("db-cover", () => chooseCover()), { "aria-label": "Choose the picture of the deck", title: "Choose the picture of the deck" });
  const lists = attrs(el("div", "db-lists"), { role: "region", "aria-label": "Deck contents" });
  const curve = attrs(el("div", "db-curve"), { role: "group", "aria-label": "Mana curve" });
  const mana = el("div", "db-mana"), makeup = el("p", "db-makeup"), basics = attrs(el("div", "db-basics"), { role: "group", "aria-label": "Basic lands" });
  const status = attrs(el("div", "db-status"), { role: "status" });
  const report = el("div", "db-report"), more = el("details", "db-findings", el("summary"), report);
  const order = select("Group the deck by", [["type", "By type"], ["value", "By mana value"]]);
  order.value = place.grouping;
  order.onchange = () => { place.grouping = order.value as Grouping; remember(); redraw(); };
  const hand = button("chip wide", () => sampleHand(host, deps, deck, cards), "Sample hand");
  const say = (text: string) => { status.dataset.state = "error"; status.textContent = text; };

  function redraw() {
    const active = document.activeElement as HTMLElement | null, inside = !!active && (lists.contains(active) || basics.contains(active));
    const before = inside ? active!.getAttribute("aria-label") : null, scroll = lists.scrollTop;
    const crowned = deck.commandZone ?? [];
    lists.replaceChildren(...zones().map((where) => {
      const rows: Rows = where === "commandZone" ? [...new Set(crowned)].map((cardDefId) => ({ cardDefId, count: countOf(cardDefId, where) })) : deck[where];
      const head = attrs(button("db-head", () => { zone = where; redraw(); }, el("b", "", ZONES[where].title), el("span", "", String(total(rows))), el("small", "", zone === where ? "New cards go here" : "Add here")),
        { "aria-pressed": zone === where, "aria-label": ZONES[where].title + " · " + total(rows) });
      const section = attrs(el("section", "db-zone", head), { "data-drop": where, "data-from": where });
      const groups = where === "main" ? grouped(rows, cards, place.grouping) : [{ title: "", rows: grouped(rows, cards, "value").flatMap((g) => g.rows) }];
      for (const group of groups) {
        if (group.title) section.append(el("h3", "", group.title, el("span", "", String(group.rows.reduce((n, r) => n + r.count, 0)))));
        section.append(attrs(el("div", "rows", ...group.rows.map(({ id, entry, count }) => row(where, id, entry, count))), { role: "list" }));
      }
      if (!rows.length) section.append(el("p", "lx-hint", ZONES[where].empty));
      return section;
    }));
    lists.scrollTop = scroll;
    if (before) ([...lists.querySelectorAll<HTMLElement>("button"), ...basics.querySelectorAll<HTMLElement>("button")].find((b) => b.getAttribute("aria-label") === before)
      ?? lists.querySelector<HTMLElement>(".db-head[aria-pressed=true]"))?.focus({ preventScroll: true });
    drawStats();
    drawPiles();
    // Another leader allows other colors.
    const allowed = leaderly() ? leaderColors(deck, cards) : null;
    if (allowed !== limit) { limit = allowed; search(true); }
    wall.refresh();
    undo.disabled = !past.length;
    redo.disabled = !future.length;
    discard.hidden = !dirty;
    save.disabled = isEmpty();
    hand.disabled = !deck.main.length;
    copied.disabled = isEmpty();
    const face = coverOf(deck, cards, cover);
    if (front.dataset.id !== (face?.id ?? "-")) {
      front.dataset.id = face?.id ?? "-";
      front.replaceChildren(face ? picture(deps.portrait, face, 130) : icon("library"));
    }
    front.disabled = !face;
  }
  function row(where: Zone, id: string, entry: Entry | undefined, count: number) {
    const title = label(id), flag = flags.get(id), others = zones().filter((z) => z !== where && z !== "commandZone");
    const tools = [iconButton("plus", "Add one " + title + " to " + ZONES[where].place, () => add(id, where), "small")];
    if (where === "commandZone" && !separate()) tools.length = 0;
    else for (const to of others) tools.push(iconButton(to === "sideboard" ? "down" : "up", "Move one " + title + " to " + ZONES[to].place, () => change(() => move(id, where, to)), "small"));
    if (where === "main" && leaderly()) {
      const on = deck.commandZone?.includes(id) ?? false;
      tools.push(attrs(iconButton("command", "Command zone · " + title, () => change(() => on ? void take(id, "commandZone") : put(id, "commandZone")), "small"), { "aria-pressed": on }));
    }
    if (entry) tools.push(iconButton("search", "View " + title, () => inspect(id, deckIds()), "small"));
    const node = deckRow(deps, {
      id, face: entry?.face, count, label: "Remove one " + title + " from " + ZONES[where].place, tools,
      click: () => change(() => take(id, where)), inspect: () => inspect(id, deckIds()),
      marks: [where === "main" && deck.commandZone?.includes(id) && !separate() && attrs(el("span", "crown", icon("command")), { title: "Leader" }),
        flag && attrs(el("span", "flag", icon("warning")), { title: flag === "error" ? "Has an error" : "Has a warning" })],
    });
    if (flag) node.dataset.state = flag;
    return node;
  }
  const deckIds = () => [...new Set(zones().flatMap((z) => z === "commandZone" ? deck.commandZone ?? [] : grouped(deck[z], cards, z === "main" ? place.grouping : "value").flatMap((g) => g.rows.map((r) => r.id))))].filter((id) => cards.get(id));

  function drawStats() {
    const stats = statsOf(deck.main, cards), most = Math.max(4, ...stats.curve.map((b) => b.creatures + b.others));
    curve.replaceChildren(...stats.curve.map(({ creatures, others }, v) => {
      const n = creatures + others, bar = el("span", "bar", el("i", "others"), el("i", "creatures"));
      bar.style.setProperty("--creatures", String(creatures / most));
      bar.style.setProperty("--others", String(others / most));
      return attrs(button("", () => flip(filters.values, v), el("b", "", n ? String(n) : ""), bar, el("small", "", v === 7 ? "7+" : String(v))),
        { "aria-pressed": filters.values.has(v), "aria-label": "Mana value " + (v === 7 ? "7 or more" : v) + ": " + plural(n, "card"), title: plural(creatures, "creature") + ", " + plural(others, "other card") + ". Click to see more cards like these." });
    }));
    const needs = COLORS.reduce((n, c) => n + stats.needs[c], 0), makes = COLORS.reduce((n, c) => n + stats.makes[c], 0);
    mana.replaceChildren(...COLORS.filter((c) => stats.needs[c] || stats.makes[c]).map((c) => {
      const need = stats.needs[c] / Math.max(1, needs), make = stats.makes[c] / Math.max(1, makes), short = need > 0 && make < need * 0.6;
      const node = attrs(el("span", short ? "short" : "", deps.manaGlyph(c, 18), Math.round(need * 100) + "% needed, " + stats.makes[c] + (stats.makes[c] === 1 ? " land" : " lands")),
        { title: colorName(c) + ": " + plural(stats.needs[c], "symbol") + " in costs, " + plural(stats.makes[c], "land") + " make it" + (short ? ". That is little." : "") });
      return node;
    }));
    makeup.textContent = plural(stats.creatures, "creature") + " · " + plural(stats.others, "other card") + " · " + plural(stats.lands, "land") + " · average mana value " + stats.average.toFixed(1);
    const lands = basicLands(cards, deck, format);
    basics.replaceChildren(...COLORS.flatMap((c) => {
      const land = lands[c];
      if (!land) return [];
      const n = countOf(land.id, "main");
      const b = attrs(button("chip gem", () => add(land.id, "main"), deps.manaGlyph(c, 22), el("b", "", String(n))), { "aria-label": "Add one " + label(land.id), title: "Add one " + label(land.id) + ". Right-click takes one away." });
      b.addEventListener("contextmenu", (e) => { e.preventDefault(); change(() => take(land.id, "main")); });
      return [b];
    }));
    basics.hidden = suggest.hidden = !basics.childElementCount;
  }
  const suggest = button("chip wide", () => change(() => {
      const lands = basicLands(cards, deck, format);
      const wanted = suggestLands(deck.main, cards, state.formats.find((f) => f.id === format)?.size ?? 60);
      const { needs } = statsOf(deck.main, cards);
      if (!COLORS.some((c) => needs[c])) return "Add some spells with colored mana first.";
      // The other printings of a basic land make way too.
      for (const r of [...deck.main]) { const e = cards.get(r.cardDefId); if (e && isLand(e.face) && /^basic\b/i.test(e.face.typeLine)) take(r.cardDefId, "main", r.count); }
      for (const c of COLORS) if (wanted[c] && lands[c]) put(lands[c]!.id, "main", wanted[c]);
    }), "Suggest lands");
  function chooseCover() {
    const dialog = modal(host, "lx-builder-popup", "Picture of the deck");
    dialog.append(el("section", "lx-glass wide", el("h2", "", "Picture of the deck"), el("div", "db-covers", ...deckIds().map((id) =>
      attrs(button("db-stack", () => { dialog.close(); change(() => { cover = id; }); }, picture(deps.portrait, cards.get(id)!.face, 120)), { "aria-label": label(id) }))),
      el("div", "actions", button("lx-button", () => dialog.close(), "Cancel"))));
    dialog.showModal();
  }

  /* ------------------------------------------------------------ checks */
  function validate() {
    clearTimeout(checking);
    const current = ++version;
    status.dataset.state = "";
    if (isEmpty()) {
      status.textContent = "Add cards or import a deck list.";
      more.hidden = true;
      flags = new Map();
      return;
    }
    status.textContent = "Checking deck…";
    status.title = "";
    checking = setTimeout(async () => {
      try {
        const result = await editor.check(format, copyDeck(deck));
        if (version !== current) return;
        const rules = cards.findings(deck, format), warnings = result.warnings.length + rules.length;
        const next = new Map<string, "error" | "warning">();
        for (const { cardDefId } of result.warnings) if (cardDefId) next.set(cardDefId, "warning");
        for (const { id } of rules) next.set(id, "warning");
        for (const { cardDefId } of result.errors) if (cardDefId) next.set(cardDefId, "error");
        status.dataset.state = !result.valid ? "error" : warnings ? "" : "valid";
        status.textContent = !result.valid ? "Not ready to play: " + brief(result.errors) : warnings ? "Ready to play, with " + plural(warnings, "warning") : "Ready to play";
        status.title = status.textContent;
        const found = explain(result, rules);
        report.replaceChildren(...found);
        more.hidden = !found.length;
        more.firstElementChild!.textContent = "Show what was found · " + found.length;
        if (JSON.stringify([...next]) !== JSON.stringify([...flags])) { flags = next; redraw(); }
      } catch (e) { if (version === current) say(errorText(e)); }
    }, 160);
  }
  const plain = (text: string) => [...new Set([...deck.main, ...deck.sideboard].map((r) => r.cardDefId).concat(deck.commandZone ?? []))]
    .sort((a, b) => b.length - a.length).reduce((s, id) => s.split(id).join(label(id)), text);
  const brief = (errors: DeckIssue[]) => errors.length === 1 ? plain(errors[0].message ?? issueRule(errors[0].code)) : plural(errors.length, "problem");
  /** Every finding, on its card and with the rule behind it, and what the engine cannot do yet for a card. */
  function explain(result: DeckCheck, rules: { id: string; text: string }[]): HTMLElement[] {
    const groups = new Map<string | null, { title: string; text: string; bad: boolean }[]>();
    const put = (id: string | null, title: string, text: string, bad: boolean) => groups.set(id, [...groups.get(id) ?? [], { title, text, bad }]);
    for (const issue of result.errors) put(issue.cardDefId ?? null, issueRule(issue.code), plain(issue.message ?? ""), true);
    for (const issue of result.warnings) put(issue.cardDefId ?? null, issueRule(issue.code), plain(issue.message ?? ""), false);
    for (const { id, text } of rules) put(id, "Format", text, false);
    for (const id of Object.keys(result.gaps)) if (!groups.has(id)) groups.set(id, []);
    return [...groups].map(([id, list]) => {
      const face = id === null ? undefined : cards.get(id)?.face, gap = id === null ? undefined : result.gaps[id];
      return el("section", "db-finding" + (list.some((f) => f.bad) ? " bad" : ""),
        id !== null && (face ? attrs(button("title", () => inspect(face.id, [face.id]), face.name), { "aria-label": "Read " + face.name }) : el("b", "", label(id))),
        ...list.map(({ title, text }) => el("p", "", el("b", "", title + ": "), text)),
        ...(gap ? gapLines(gap).map((line) => el("p", "gap", line)) : []));
    });
  }

  /* ------------------------------------------------------- start and end */
  function load(listing?: DeckListing, draft?: DeckDraft) {
    const from = draft ?? listing;
    deck = from ? copyDeck(from.deck) : { main: [], sideboard: [], commandZone: [] };
    cover = from?.cover;
    localId = draft ? draft.localId : listing?.localId;
    name.value = draft ? draft.name : listing ? (listing.localId ? listing.name : (listing.name + " copy").slice(0, 80)) : "";
    formats.value = format = draft?.format ?? opening.format;
    dirty = !!draft;
    zone = "main";
    past = [];
    future = [];
    lists.scrollTop = 0;
    redraw();
    validate();
    search();
  }
  function stored(): object {
    try {
      const { width, sort, only, grouping } = JSON.parse(localStorage.getItem(PLACE) ?? "{}");
      return { ...(width >= 6 && width <= 24 && { width }), ...(SORTS.some(([s]) => s === sort) && { sort }), ...(typeof only === "boolean" && { only }), ...((grouping === "type" || grouping === "value") && { grouping }) };
    } catch { return {}; }
  }
  function remember() { try { localStorage.setItem(PLACE, JSON.stringify(place)); } catch { /* Only a comfort. */ } }

  sheet.addEventListener("cancel", (e) => {
    // The first Escape closes an open list of filters.
    const open = sheet.querySelector<HTMLDetailsElement>(".db-menu[open]");
    if (open) { e.preventDefault(); open.open = false; }
  });
  sheet.addEventListener("click", (e) => { if (e.target === sheet) e.stopImmediatePropagation(); }, true);
  sheet.addEventListener("pointerdown", (e) => { for (const d of sheet.querySelectorAll<HTMLDetailsElement>(".db-menu[open]")) if (!d.contains(e.target as Node)) d.open = false; });
  sheet.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const key = e.key.toLowerCase(), typed = (e.target as Element).matches("input:not([type=range]), textarea");
    if (key === "s") void store();
    else if (key === "f") { box.focus(); box.select(); }
    else if (!typed && (key === "y" || (key === "z" && e.shiftKey))) step(future, past);
    else if (!typed && key === "z") step(past, future);
    else return;
    e.preventDefault();
  });
  sheet.addEventListener("close", () => { version++; clearTimeout(checking); clearTimeout(typing); keep(); clearTimeout(keeping); wall.dispose(); });
  sounds(sheet, deps.sound);
  dragging(sheet, (id) => frontName(label(id)), (id, from, to) => {
    if (!to) return;
    if (from === "catalog") add(id, to as Zone);
    else change(() => to === "catalog" ? void take(id, from as Zone) : move(id, from as Zone, to as Zone));
  });

  const resumed = el("p", "db-held", "Your unsaved changes are back.");
  resumed.hidden = !opening.draft;
  sheet.append(el("section", "db-shell",
    el("header", "db-top", iconButton("back", "Close deck builder", leave), el("h1", "lx-sr", "Deck builder"), el("label", "lx-input title", name), formats, el("span", "gap"), undo, redo, discard, importing, copied, save),
    el("div", "db-body",
      el("section", "db-catalog", news, resumed,
        el("div", "db-search", el("label", "lx-input", icon("search"), box, wipe), help, tabs, el("label", "size", icon("library"), slider)),
        el("div", "db-filters", el("div", "group", ...colorChips, match), attrs(el("div", "group", ...valueChips), { role: "group", "aria-label": "Mana value" }),
          drop("Type", () => filters.types.size, ...types.map((t) => pick("types", t))), drop("Rarity", () => filters.rarities.size, ...RARITIES.map((r) => pick("rarities", r))),
          cards.sets.length > 1 && sets, sort, legal, read, reset, summary),
        wall.node, nothing, piles),
      el("section", "db-draft", el("div", "db-front", front, el("div", "", status, makeup)), curve, mana, basics,
        el("div", "db-order", order, suggest, hand), lists, more))));
  peek(sheet, deps, lists, (id) => cards.get(id)?.face);
  load(source, opening.draft);
  // Without the table every card counts as legal and read.
  editor.catalog().then((table) => {
    if (!sheet.isConnected) return;
    cards.learn(table);
    search(true);
    redraw();
    validate();
  }, () => {});
  sheet.showModal();
  resize();
  if (opening.importing) importing.click();
  else if (matchMedia("(pointer: fine)").matches) box.focus();
  return sheet;
}

/** The usual types, then whatever else this collection holds. */
function cardTypes(cards: CardFace[]) {
  const usual = ["CREATURE", "LAND", "ARTIFACT", "ENCHANTMENT", "INSTANT", "SORCERY", "LUMINARY", "PLANESWALKER", "BATTLE"];
  const own = new Set(cards.filter((c) => !c.token).flatMap((c) => c.types));
  return [...usual.filter((t) => own.has(t)), ...[...own].filter((t) => !usual.includes(t) && t !== "TOKEN").sort()];
}

/** Seven random cards of the main deck, and the draws after them. */
export function sampleHand(host: HTMLElement, deps: UiDeps, deck: Deck, cards: Catalog) {
  const sheet = modal(host, "lx-builder-popup", "Sample hand"), hand = el("div", "db-hand"), note = attrs(el("p", "lx-hint"), { role: "status" });
  // A leader waits in the command zone.
  const all = deck.main.flatMap((r) => Array<string>(Math.max(0, r.count - (deck.commandZone ?? []).filter((id) => id === r.cardDefId).length)).fill(r.cardDefId));
  let left: string[] = [], held: string[] = [];
  const draw = () => {
    if (!left.length) return;
    held.push(left.splice(Math.floor(Math.random() * left.length), 1)[0]);
  };
  const paint = () => {
    hand.replaceChildren(...held.map((id) => {
      const face = cards.get(id)?.face ?? null;
      return attrs(button("db-stack", () => { if (face) showDetail(host, deps, face); }, picture(deps.portrait, face, 170)), { "aria-label": "View " + (face?.name ?? id) });
    }));
    const lands = held.filter((id) => cards.get(id)?.face.types.includes("LAND")).length;
    note.textContent = plural(held.length, "card") + ", " + plural(lands, "land") + " · " + left.length + " left in the deck";
    more.disabled = !left.length;
  };
  const deal = () => { left = [...all]; held = []; for (let i = 0; i < 7; i++) draw(); paint(); };
  const more = button("lx-button", () => { draw(); paint(); }, "Draw a card");
  sheet.append(el("section", "lx-glass wide", el("h2", "", "Sample hand"), hand, note, el("div", "actions", button("lx-button", () => sheet.close(), "Close"), more, button("lx-button", deal, "New hand"))));
  deal();
  sheet.showModal();
}

function importSheet(host: HTMLElement, parse: NonNullable<MenuState["editor"]>["parse"], label: (id: string) => string,
  apply: (name: string, deck: Deck) => void, replaces: boolean) {
  const sheet = modal(host, "lx-builder-popup", "Import deck list");
  const text = attrs(el("textarea"), { "aria-label": "Deck list", placeholder: "Paste a list with one card per line", rows: 7, spellcheck: false });
  const file = attrs(el("input"), { type: "file", "aria-label": "Open deck file" });
  const preview = attrs(el("div", "db-preview"), { "aria-live": "polite" });
  let generation = 0;
  const accept = button("lx-primary", () => {}, replaces ? "Replace deck" : "Use deck list");
  function reset() {
    generation++;
    preview.replaceChildren();
    accept.disabled = true;
  }
  text.oninput = reset;
  const check = button("lx-button", async () => {
    reset();
    const job = generation;
    try {
      if (!text.value.trim()) throw new Error("Paste a deck list or choose a file first.");
      if (new Blob([text.value]).size > 2 * 1024 * 1024) throw new Error("Choose a list up to 2 MiB.");
      preview.textContent = "Matching cards…";
      const result = await parse(text.value);
      if (job !== generation || !sheet.open) return;
      preview.replaceChildren(el("strong", "", result.name + " · " + totals(result.deck)),
        ...result.warnings.map((w) => el("p", "warning", w)));
      for (const [title, rows] of [["Command zone", result.deck.commandZone?.map((cardDefId) => ({ cardDefId, count: 1 }))],
        ["Main", result.deck.main], ["Sideboard", result.deck.sideboard]] as const) {
        if (rows?.length) preview.append(el("h3", "", title), ...Array.from(rows)
          .sort((a, b) => label(a.cardDefId).localeCompare(label(b.cardDefId)))
          .map((row) => el("p", "", row.count + " × " + label(row.cardDefId))));
      }
      accept.disabled = false;
      accept.onclick = () => { sheet.close(); apply(result.name, result.deck); };
    } catch (e) { if (job === generation) preview.textContent = errorText(e); }
  }, "Preview list");
  file.onchange = async () => {
    const selected = file.files?.[0];
    if (!selected) return;
    reset();
    const job = generation;
    text.value = "";
    try {
      if (selected.size > 2 * 1024 * 1024) throw new Error("Choose a file up to 2 MiB.");
      const bytes = new Uint8Array(await selected.arrayBuffer());
      const encoding = bytes[0] === 0xff && bytes[1] === 0xfe ? "utf-16le" :
        bytes[0] === 0xfe && bytes[1] === 0xff ? "utf-16be" : "utf-8";
      let content: string;
      try {
        content = new TextDecoder(encoding, { fatal: true }).decode(bytes);
      } catch {
        throw new Error("Save your deck as UTF-8 or UTF-16 text with a byte order mark and try again.");
      }
      if (job !== generation) return;
      text.value = content;
      check.click();
    } catch (e) { if (job === generation) preview.textContent = errorText(e); }
  };
  reset();
  sheet.append(el("section", "lx-glass", el("h2", "", "Import deck list"),
    el("p", "lx-hint", "Paste a list or open a text, CSV, JSON or XML file, including .dek. Lumen matches cards in this collection."), file, text,
    check, preview, el("div", "actions", button("lx-button", () => sheet.close(), "Cancel"), accept)));
  sheet.showModal();
  text.focus();
}
