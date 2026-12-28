// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Deck } from "@fineprint/wasm";
import type { CardFace, ManaColor } from "../contracts";
import type { DeckListing, MenuState, UiDeps } from "./contract";
import { attrs, button, colorName, el, hue, iconButton, modal, picture, plural } from "./dom";
import { icon } from "./icons";
import { showDetail } from "./sheets";
import "./deckBuilder.css";

type Zone = "main" | "sideboard";
const total = (rows: Deck[Zone]) => rows.reduce((n, row) => n + row.count, 0);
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
  const merge = (rows: Deck[Zone]) => {
    const counts = new Map<string, number>();
    for (const row of rows) counts.set(row.cardDefId, row.count + (counts.get(row.cardDefId) ?? 0));
    return Array.from(counts, ([cardDefId, count]) => ({ cardDefId, count }));
  };
  return { main: merge(deck.main), sideboard: merge(deck.sideboard), commandZone: [...deck.commandZone ?? []] };
}

export function buildDeck(host: HTMLElement, state: MenuState, deps: UiDeps, initialFormat: string,
  initialDeck: number, done: (format: string, index: number) => void) {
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
  const type = select("Filter by type", [["", "All types"], ...["CREATURE", "LAND", "ARTIFACT", "ENCHANTMENT", "INSTANT", "SORCERY", "LUMINARY", "BATTLE"]
    .map((id): [string, string] => [id, id.charAt(0) + id.slice(1).toLowerCase()])]);
  const color = select("Filter by color", [["", "All colors"], ...COLORS.map((c): [string, string] => [c, colorName(c)])]);
  const grid = attrs(el("div", "db-grid"), { role: "region", "aria-label": "Collection results" });
  const summary = attrs(el("span", "lx-hint"), { role: "status" });
  const prev = iconButton("left", "Previous cards", () => { page--; browse(); }, "small");
  const next = iconButton("right", "Next cards", () => { page++; browse(); }, "small");
  const tabs = { main: button("", () => switchZone("main")), sideboard: button("", () => switchZone("sideboard")) };
  const list = attrs(el("div", "db-list"), { "aria-label": "Deck contents", role: "region" });
  const leaders = el("div", "db-leaders");
  const makeup = el("div", "db-makeup");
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
    report.textContent = draft.main.length ? "Checking deck…" : "Add cards from the collection or import a deck list.";
    if (!draft.main.length) return;
    timer = setTimeout(async () => {
      try {
        const result = await editor.check(format, draft);
        if (generation !== current) return;
        const findings = [...result.errors, ...result.warnings];
        const messages = findings.slice(0, 15).map((issue) => {
          for (const { cardDefId } of [...draft.main, ...draft.sideboard]) {
            if (issue.includes(cardDefId)) return issue.replace(cardDefId, () => label(cardDefId));
          }
          return issue;
        });
        const validName = !!name.value.trim();
        const title = !result.valid ? plural(result.errors.length, "error") : !validName ? "Enter a deck name." :
          findings.length ? plural(findings.length, "warning") : "Ready to play";
        report.dataset.state = !result.valid ? "error" : findings.length || !validName ? "" : "valid";
        report.replaceChildren(el("strong", "", title), ...messages.map((issue) => el("p", "", issue)));
        if (findings.length > 15) report.append(el("p", "", "And " + (findings.length - 15) + " more."));
        save.disabled = !result.valid || !validName;
      } catch (e) { if (generation === current) report.textContent = errorText(e); }
    }, 160);
  }

  function change(id: string, delta: number) {
    const entries = draft[zone];
    const row = entries.find((e) => e.cardDefId === id);
    if (row) {
      row.count += delta;
      if (row.count <= 0) {
        entries.splice(entries.indexOf(row), 1);
        if (zone === "main" && format.endsWith("leader")) draft.commandZone = draft.commandZone?.filter((card) => card !== id);
      }
    } else if (delta > 0) {
      if (entries.length >= 1000) {
        report.textContent = "Remove a card first. Each section holds up to 1,000 distinct cards.";
        return;
      }
      entries.push({ cardDefId: id, count: 1 });
    }
    dirty = true;
    redraw();
    validate();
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
    for (const key of ["main", "sideboard"] as const) {
      tabs[key].textContent = (key === "main" ? "Main" : "Sideboard") + " · " + total(draft[key]);
      attrs(tabs[key], { "aria-pressed": zone === key });
    }
    const counts = [0, 0, 0];
    for (const { cardDefId, count } of draft.main) {
      const types = cards.get(cardDefId)?.types ?? [];
      counts[types.includes("LAND") ? 0 : types.includes("CREATURE") ? 1 : 2] += count;
    }
    makeup.replaceChildren(...["Land", "Creature", "Other"].map((text, i) => el("span", "", el("b", "", String(counts[i])), " " + text)));
    const command = draft.commandZone ?? [];
    leaders.replaceChildren(...command.map((id) => el("span", "", icon("command"), label(id))));
    leaders.hidden = !command.length;
    list.replaceChildren(...draft[zone].map(({ cardDefId: id, count }) => {
      const face = cards.get(id);
      const item = attrs(button("db-label", () => face && inspect(face), label(id)), { "aria-label": "Inspect " + label(id) });
      item.disabled = !face;
      const row = el("div", "db-row", item, iconButton("minus", "Remove one " + label(id), () => change(id, -1), "small"),
        el("b", "", String(count)), iconButton("plus", "Add one " + label(id), () => change(id, 1), "small"));
      if (zone === "main" && format.endsWith("leader")) {
        const toggle = iconButton("command", "Command zone · " + label(id), () => {
          draft.commandZone = command.includes(id) ? command.filter((card) => card !== id) : [...command, id];
          dirty = true;
          redraw();
          validate();
        }, "small");
        row.prepend(attrs(toggle, { "aria-pressed": command.includes(id) }));
      }
      row.style.setProperty("--hue", hue(face?.colors ?? []));
      return row;
    }));
    if (!draft[zone].length) list.append(el("p", "lx-hint", zone === "main" ? "Your main deck is empty." : "Your sideboard is empty."));
    if (before) ([...list.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === before) ?? tabs[zone]).focus({ preventScroll: true });
    for (const b of grid.querySelectorAll<HTMLButtonElement>(".db-add")) {
      const id = b.dataset.id!;
      const amount = draft[zone].find((e) => e.cardDefId === id)?.count ?? 0;
      b.textContent = amount ? "+  Add   ·   " + amount + " in " + zone : "+  Add to " + zone;
      b.setAttribute("aria-label", "Add " + label(id) + " to " + zone);
    }
  }

  let results: CardFace[] = [];
  const catalog = state.cards.filter((face) => !face.token && !face.types.includes("TOKEN"));
  function filter() {
    const query = search.value.trim().toLowerCase();
    const cardType = type.value, cardColor = color.value;
    results = catalog.filter((face) => {
      if (cardType && !face.types.includes(cardType)) return false;
      const colors = face.colors.length ? face.colors : [face.landColor ?? "C"];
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
      el("section", "db-catalog",
        el("div", "db-search", el("label", "lx-input", icon("search"), search), type, color, clear),
        el("div", "db-pages", summary, prev, next), grid),
      el("section", "db-draft", el("label", "lx-input", name), el("div", "db-tabs", tabs.main, tabs.sideboard),
        makeup, leaders, list, report, el("div", "actions", button("lx-button", cancel, "Cancel"), save)))));
  load(initialDeck);
  filter();
  sheet.showModal();
  search.focus();
}
const totals = (deck: Deck) => total(deck.main) + " main · " + total(deck.sideboard) + " sideboard";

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
