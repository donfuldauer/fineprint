// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Deck } from "@fineprint/wasm";
import type { CardFace, ManaColor } from "../contracts";
import type { DeckCheck, DeckIssue } from "../host/protocol";
import type { DeckListing, MenuState, UiDeps } from "./contract";
import { attrs, button, colorName, el, hue, iconButton, modal, picture, plural } from "./dom";
import { icon } from "./icons";
import { gapLines, issueRule } from "./reasons";
import { showDetail } from "./sheets";
import "./deckBuilder.css";

type Pile = "main" | "sideboard";
type Zone = Pile | "commandZone";
const ZONES: Record<Zone, [title: string, place: string]> = {
  main: ["Main", "main"], sideboard: ["Sideboard", "sideboard"], commandZone: ["Command zone", "the command zone"],
};
/** In these formats the command zone holds a deck of its own, with repeats. Elsewhere its cards belong to the main deck too. */
const SEPARATE = ["raid-boss", "world-tour", "carnival"];
const MOST = 1000;
const total = (rows: Deck[Pile]) => rows.reduce((n, row) => n + row.count, 0);
const errorText = (e: unknown) => e instanceof Error ? e.message : "Unable to read this deck.";
const PAGE = 12;
const COLORS: (ManaColor | "C")[] = ["W", "U", "B", "R", "G", "C"];

function select(label: string, choices: [string, string][]) {
  const field = attrs(el("select"), { "aria-label": label });
  for (const [id, title] of choices) field.add(new Option(title, id));
  return field;
}

function confirmAction(host: HTMLElement, title: string, action: string, yes: () => void) {
  const dialog = modal(host, "lx-builder-popup", title);
  dialog.append(el("section", "lx-glass", el("h2", "", title),
    el("div", "actions", button("lx-button", () => dialog.close(), "Cancel"),
      button("lx-button", () => { dialog.close(); yes(); }, action))));
  dialog.showModal();
}

/** Ids are data, never selectors. Consolidate repeated lines before changing counts. */
function copy(deck: Deck): Deck {
  const merge = (rows: Deck[Pile]) => {
    const counts = new Map<string, number>();
    for (const row of rows) counts.set(row.cardDefId, row.count + (counts.get(row.cardDefId) ?? 0));
    return Array.from(counts, ([cardDefId, count]) => ({ cardDefId, count }));
  };
  return { main: merge(deck.main), sideboard: merge(deck.sideboard), commandZone: [...deck.commandZone ?? []] };
}

export function buildDeck(host: HTMLElement, state: MenuState, deps: UiDeps, initialFormat: string,
  initialDeck: number, done: (format: string, index: number) => void, news: HTMLElement): HTMLDialogElement {
  const editor = state.editor!;
  const cards = new Map(state.cards.map((face) => [face.id, face]));
  const label = (id: string) => cards.get(id)?.name ?? id;
  const sheet = modal(host, "lx-builder", "Deck builder");
  const formats = select("Deck format", state.formats.map((f) => [f.id, f.name]));
  formats.value = initialFormat;
  let format = initialFormat;
  let source: DeckListing | undefined;
  let draft: Deck;
  let dirty = false, page = 0, generation = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let zone: Zone = "main";
  const choose = select("Starting deck", []);
  const name = attrs(el("input"), { "aria-label": "Deck name", maxlength: 80, placeholder: "Deck name", autocomplete: "off" });
  const remove = iconButton("graveyard", "Delete saved deck", () => {
    if (!source?.localId) return;
    confirmAction(host, "Delete “" + source.name + "” from this device?", "Delete", () => {
      try {
        editor.remove(format, source!.localId!);
        sheet.close();
        done(format, 0);
      } catch (e) { report.textContent = errorText(e); }
    });
  });
  const search = attrs(el("input"), { type: "search", "aria-label": "Search collection", placeholder: "Name, type or rules text" });
  const type = select("Filter by type", [["", "All types"], ...cardTypes(state.cards)
    .map((id): [string, string] => [id, id.charAt(0) + id.slice(1).toLowerCase()])]);
  const color = select("Filter by color", [["", "All colors"], ...COLORS.map((c): [string, string] => [c, colorName(c)])]);
  const grid = attrs(el("div", "db-grid"), { role: "region", "aria-label": "Collection results" });
  const summary = attrs(el("span", "lx-hint"), { role: "status" });
  const prev = iconButton("left", "Previous cards", () => { page--; browse(); }, "small");
  const next = iconButton("right", "Next cards", () => { page++; browse(); }, "small");
  const tabs = { main: button("", () => switchZone("main")), sideboard: button("", () => switchZone("sideboard")), commandZone: button("", () => switchZone("commandZone")) };
  const list = attrs(el("div", "db-list"), { "aria-label": "Deck contents", role: "region" });
  const leaders = el("div", "db-leaders");
  const makeup = el("div", "db-makeup");
  const preset = el("p", "lx-hint db-preset");
  /** Cards with a finding, by id. */
  const flags = new Map<string, "error" | "warning">();
  /** The findings that the list shows now. */
  let drawn = "[]";
  const report = attrs(el("div", "db-report"), { "aria-live": "polite", "aria-atomic": true });
  const save = button("lx-primary", () => {
    const colors = new Set(draft.main.flatMap(({ cardDefId }) => cards.get(cardDefId)?.colors ?? []));
    const cover = draft.main.map(({ cardDefId }) => cards.get(cardDefId)).find((c) => c?.art && !c.types.includes("LAND"));
    const listing = { name: name.value.trim(), description: totals(draft), colors: [...colors], hero: cover?.art, deck: copy(draft) };
    try {
      const index = editor.save(format, listing, source?.localId);
      sheet.close();
      done(format, index);
    } catch (e) { report.textContent = errorText(e); }
  }, "Save deck");
  const discard = (fn: () => void) => dirty ? confirmAction(host, "Discard unsaved changes?", "Discard", fn) : fn();
  const cancel = () => discard(() => sheet.close());
  sheet.addEventListener("cancel", (e) => { e.preventDefault(); cancel(); });
  // Only explicit controls may discard a draft.
  sheet.addEventListener("click", (e) => { if (e.target === sheet) e.stopImmediatePropagation(); }, true);
  sheet.onclose = () => { generation++; clearTimeout(timer); };
  const load = (i: number) => {
    const { decks } = state.decksFor(format);
    choose.replaceChildren(new Option("New deck", "-1"));
    decks.forEach((d, j) => choose.add(new Option((d.localId ? "Saved · " : "Copy · ") + d.name, String(j))));
    source = decks[i];
    choose.value = source ? String(i) : "-1";
    draft = source ? copy(source.deck) : { main: [], sideboard: [], commandZone: [] };
    name.value = source ? (source.localId ? source.name : (source.name + " copy").slice(0, 80)) : "";
    remove.hidden = !source?.localId;
    dirty = false;
    // The host plays without an outside ban list, so nothing checks one.
    preset.textContent = "Rules preset: " + (state.formats.find((f) => f.id === format)?.name ?? format) + " · Ban list: not checked";
    switchZone("main");
    validate();
  };
  choose.onchange = () => {
    const index = Number(choose.value);
    choose.value = String(source ? state.decksFor(format).decks.indexOf(source) : -1);
    discard(() => load(index));
  };
  formats.onchange = () => {
    const id = formats.value;
    formats.value = format;
    discard(() => { format = formats.value = id; load(0); });
  };
  name.oninput = () => { dirty = true; validate(); };

  function validate() {
    clearTimeout(timer);
    const current = ++generation;
    save.disabled = true;
    report.dataset.state = "";
    flags.clear();
    report.textContent = draft.main.length ? "Checking deck…" : "Add cards from the collection or import a deck list.";
    if (!draft.main.length) return;
    timer = setTimeout(async () => {
      try {
        const result = await editor.check(format, draft);
        if (generation !== current) return;
        const findings = [...result.errors, ...result.warnings];
        const validName = !!name.value.trim();
        const title = !result.valid ? plural(result.errors.length, "error") : !validName ? "Enter a deck name." :
          findings.length ? plural(findings.length, "warning") : "Ready to play";
        report.dataset.state = !result.valid ? "error" : findings.length || !validName ? "" : "valid";
        report.replaceChildren(el("strong", "", title), ...explain(result));
        save.disabled = !result.valid || !validName;
        for (const { cardDefId } of result.warnings) if (cardDefId) flags.set(cardDefId, "warning");
        for (const { cardDefId } of result.errors) if (cardDefId) flags.set(cardDefId, "error");
        if (JSON.stringify([...flags]) !== drawn) redraw();
      } catch (e) { if (generation === current) report.textContent = errorText(e); }
    }, 160);
  }

  /** Every finding, on its card and with the rule behind it, and what the engine cannot do yet for a card. */
  function explain(result: DeckCheck): HTMLElement[] {
    const ids = [...new Set([...draft.main, ...draft.sideboard].map((e) => e.cardDefId).concat(draft.commandZone ?? []))].sort((a, b) => b.length - a.length);
    const plain = (text: string) => ids.reduce((s, id) => s.split(id).join(label(id)), text);
    const groups = new Map<string | null, { issue: DeckIssue; bad: boolean }[]>();
    const put = (issue: DeckIssue, bad: boolean) => {
      const id = issue.cardDefId ?? null;
      groups.set(id, [...groups.get(id) ?? [], { issue, bad }]);
    };
    for (const issue of result.errors) put(issue, true);
    for (const issue of result.warnings) put(issue, false);
    for (const id of Object.keys(result.gaps)) if (!groups.has(id)) groups.set(id, []);
    return [...groups].map(([id, list]) => {
      const box = el("section", "db-finding" + (list.some((f) => f.bad) ? " bad" : ""));
      const face = id === null ? undefined : cards.get(id);
      if (id !== null) box.append(face ? attrs(button("db-label", () => inspect(face), face.name), { "aria-label": "Read " + face.name }) : el("b", "", label(id)));
      for (const { issue } of list) box.append(el("p", "", el("b", "", issueRule(issue.code) + ": "), plain(issue.message ?? "")));
      const gap = id === null ? undefined : result.gaps[id];
      if (gap) box.append(...gapLines(gap).map((line) => el("p", "gap", line)));
      return box;
    });
  }

  function command(id: string) {
    const list = draft.commandZone ??= [];
    if (list.length >= MOST) return void (report.textContent = "Remove a card from the command zone first.");
    if (!SEPARATE.includes(format)) {
      if (list.includes(id)) return void (report.textContent = "Already in the command zone.");
      if (!draft.main.some((e) => e.cardDefId === id)) {
        if (draft.main.length >= MOST) return void (report.textContent = "Make space in the main deck first.");
        draft.main.push({ cardDefId: id, count: 1 });
      }
    }
    list.push(id);
    touched();
  }
  function touched() {
    dirty = true;
    redraw();
    validate();
  }
  function change(id: string, delta: number) {
    if (zone === "commandZone") {
      if (delta > 0) return command(id);
      const at = draft.commandZone?.lastIndexOf(id) ?? -1;
      if (at >= 0) draft.commandZone!.splice(at, 1);
      return touched();
    }
    const entries = draft[zone];
    const row = entries.find((e) => e.cardDefId === id);
    if (row) {
      row.count += delta;
      if (row.count <= 0) {
        entries.splice(entries.indexOf(row), 1);
        if (zone === "main" && !SEPARATE.includes(format)) draft.commandZone = draft.commandZone?.filter((card) => card !== id);
      }
    } else if (delta > 0) {
      if (entries.length >= MOST) {
        report.textContent = "Remove a card first. Each section holds up to 1,000 distinct cards.";
        return;
      }
      entries.push({ cardDefId: id, count: 1 });
    }
    touched();
  }
  /** The command zone lists single cards. Here repeats share a row as well. */
  function rowsOf(which: Zone): Deck[Pile] {
    if (which !== "commandZone") return draft[which];
    const counts = new Map<string, number>();
    for (const id of draft.commandZone ?? []) counts.set(id, (counts.get(id) ?? 0) + 1);
    return Array.from(counts, ([cardDefId, count]) => ({ cardDefId, count }));
  }
  function switchZone(nextZone: Zone) {
    zone = nextZone;
    list.scrollTop = 0;
    redraw();
  }
  function inspect(face: CardFace) {
    showDetail(host, deps, face);
  }
  function redraw() {
    const before = list.contains(document.activeElement) ? (document.activeElement as HTMLElement).getAttribute("aria-label") : null;
    for (const key of ["main", "sideboard", "commandZone"] as const) {
      tabs[key].textContent = ZONES[key][0] + " · " + (key === "commandZone" ? (draft.commandZone ?? []).length : total(draft[key]));
      attrs(tabs[key], { "aria-pressed": zone === key });
    }
    const counts = [0, 0, 0];
    for (const { cardDefId, count } of draft.main) {
      const types = cards.get(cardDefId)?.types ?? [];
      counts[types.includes("LAND") ? 0 : types.includes("CREATURE") ? 1 : 2] += count;
    }
    makeup.replaceChildren(...["Land", "Creature", "Other"].map((text, i) => el("span", "", el("b", "", String(counts[i])), " " + text)));
    const crowned = draft.commandZone ?? [];
    leaders.replaceChildren(...crowned.map((id) => el("span", "", icon("command"), label(id))));
    leaders.hidden = !crowned.length || zone === "commandZone";
    const rows = rowsOf(zone), scroll = list.scrollTop;
    drawn = JSON.stringify([...flags]);
    list.replaceChildren(...rows.map(({ cardDefId: id, count }) => {
      const face = cards.get(id);
      const item = attrs(button("db-label", () => face && inspect(face), label(id)), { "aria-label": "Inspect " + label(id) });
      item.disabled = !face;
      const row = el("div", "db-row", item, iconButton("minus", "Remove one " + label(id), () => change(id, -1), "small"),
        el("b", "", String(count)), iconButton("plus", "Add one " + label(id), () => change(id, 1), "small"));
      if (zone === "main" && format.endsWith("leader")) {
        const toggle = iconButton("command", "Command zone · " + label(id), () => {
          draft.commandZone = crowned.includes(id) ? crowned.filter((card) => card !== id) : [...crowned, id];
          dirty = true;
          redraw();
          validate();
        }, "small");
        row.prepend(attrs(toggle, { "aria-pressed": crowned.includes(id) }));
      }
      row.style.setProperty("--hue", hue(face?.colors ?? []));
      const flag = flags.get(id);
      if (flag) {
        row.dataset.state = flag;
        item.append(attrs(el("span", "flag", icon("warning")), { title: flag === "error" ? "Has an error" : "Has a warning" }));
      }
      return row;
    }));
    if (!rows.length) list.append(el("p", "lx-hint", zone === "main" ? "Your main deck is empty." : zone === "sideboard" ? "Your sideboard is empty." : "The command zone is empty."));
    list.scrollTop = scroll;
    if (before) ([...list.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === before) ?? tabs[zone]).focus({ preventScroll: true });
    for (const b of grid.querySelectorAll<HTMLButtonElement>(".db-add")) {
      const id = b.dataset.id!;
      const amount = rows.find((e) => e.cardDefId === id)?.count ?? 0, place = ZONES[zone][1];
      b.textContent = amount ? "+  Add   ·   " + amount + " in " + place : "+  Add to " + place;
      b.setAttribute("aria-label", "Add " + label(id) + " to " + place);
    }
  }

  let results: CardFace[] = [];
  const catalog = state.cards.filter((face) => !face.token && !face.types.includes("TOKEN"));
  function filter() {
    const query = search.value.trim().toLowerCase();
    const cardType = type.value, cardColor = color.value;
    results = catalog.filter((face) => {
      if (cardType && !face.types.includes(cardType)) return false;
      const colors: string[] = face.colors.length ? face.colors : face.landColors?.length ? face.landColors : ["C"];
      if (cardColor && !colors.some((c) => c === cardColor)) return false;
      return !query || [face.name, face.typeLine, face.text].some((s) => s.toLowerCase().includes(query));
    });
    page = 0;
    browse();
  }
  function browse() {
    const start = page * PAGE;
    const batch = results.slice(start, start + PAGE);
    prev.disabled = page === 0;
    next.disabled = start + PAGE >= results.length;
    summary.textContent = batch.length ? (start + 1) + "–" + (start + batch.length) + " of " + plural(results.length, "card") : "No cards found";
    grid.replaceChildren(...batch.map((face) => {
      const detail = attrs(button("db-face", () => inspect(face), picture(deps.portrait, face, 180), el("b", "", face.name)),
        { "aria-label": "View " + face.name, title: face.name + " · " + face.typeLine });
      const add = button("db-add", () => change(face.id, 1));
      add.dataset.id = face.id;
      return el("div", "db-tile", detail, add);
    }));
    if (!batch.length) grid.append(el("p", "lx-hint", "Try another name or clear the filters."));
    grid.scrollTop = 0;
    redraw();
  }
  type.onchange = color.onchange = search.oninput = filter;
  const clear = button("lx-button", () => { search.value = type.value = color.value = ""; filter(); search.focus(); }, "Clear");
  const importButton = button("lx-button", () => importSheet(host, editor.parse, label, (title, imported) => {
    source = undefined;
    choose.value = "-1";
    remove.hidden = true;
    draft = copy(imported);
    name.value = title.slice(0, 80);
    dirty = true;
    switchZone("main");
    validate();
    name.focus();
  }, dirty), icon("upload"), "Import list");
  sheet.append(el("section", "db-shell",
    el("header", "db-top", el("h1", "", "Deck builder"), formats, choose, remove, importButton, iconButton("close", "Close deck builder", cancel)),
    el("div", "db-body",
      el("section", "db-catalog", news,
        el("div", "db-search", el("label", "lx-input", icon("search"), search), type, color, clear),
        el("div", "db-pages", summary, prev, next), grid),
      el("section", "db-draft", el("label", "lx-input", name), el("div", "db-tabs", tabs.main, tabs.sideboard, tabs.commandZone),
        preset, makeup, leaders, list, report, el("div", "actions", button("lx-button", cancel, "Cancel"), save)))));
  load(initialDeck);
  filter();
  sheet.showModal();
  search.focus();
  return sheet;
}
/** The usual types, then whatever else this collection holds. */
function cardTypes(cards: CardFace[]) {
  const usual = ["CREATURE", "LAND", "ARTIFACT", "ENCHANTMENT", "INSTANT", "SORCERY", "LUMINARY", "PLANESWALKER", "BATTLE"];
  const own = new Set(cards.flatMap((c) => c.types));
  return [...usual, ...[...own].filter((t) => !usual.includes(t) && t !== "TOKEN").sort()];
}
const totals = (deck: Deck) => total(deck.main) + " main · " + total(deck.sideboard) + " sideboard" + (deck.commandZone?.length ? " · " + deck.commandZone.length + " command" : "");

function importSheet(host: HTMLElement, parse: NonNullable<MenuState["editor"]>["parse"], label: (id: string) => string,
  apply: (name: string, deck: Deck) => void, dirty: boolean) {
  const sheet = modal(host, "lx-builder-popup", "Import deck list");
  const text = attrs(el("textarea"), { "aria-label": "Deck list", placeholder: "Paste a list with one card per line", rows: 7, spellcheck: false });
  const file = attrs(el("input"), { type: "file", "aria-label": "Open deck file" });
  const preview = attrs(el("div", "db-preview"), { "aria-live": "polite" });
  let generation = 0;
  const accept = button("lx-primary", () => {}, dirty ? "Replace draft" : "Use deck list");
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
