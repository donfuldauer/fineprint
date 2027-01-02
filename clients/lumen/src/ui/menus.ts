// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { BattlefieldId, CardFace, CardStyle, ManaColor, Rarity } from "../contracts";
import { PORTRAITS } from "../portraits";
import type { BestOf, DeckListing, Difficulty, ImportProgress, Loadout, MatchSetup, MenuHandlers, Menus, MenuScreen, MenuState, SeatSetup, Settings, UiDeps } from "./contract";
import { attrs, button, colorName, divider, el, hue, iconButton, picture, playerFace, plural, rich, segmented, sounds, tilt, toggle, type Child } from "./dom";
import { icon, type IconName } from "./icons";
import { buildDeck, catalogOf, confirmAction, type Opening } from "./deckBuilder";
import { deckFront, deckPage } from "./deckPage";
import { asideText, HELD, progressBar } from "./progress";
import { gapLines, unreadNote } from "./reasons";
import { showDetail } from "./sheets";
import { medallion, placePicture, sleevePicture } from "./vistas";
import { KEYWORDS } from "./words";

const COLORS: ManaColor[] = ["W", "U", "B", "R", "G"];
const LEVELS: { value: Difficulty; text: string }[] = [
  { value: "apprentice", text: "Apprentice" }, { value: "adept", text: "Adept" }, { value: "archmage", text: "Archmage" },
];
interface Page { node: HTMLElement; sync?(state: MenuState): void; importing?(): void; dispose?(): void }

export function createMenus(root: HTMLElement, deps: UiDeps, on: MenuHandlers): Menus {
  const host = attrs(el("div", "lx lx-menus"), { hidden: true });
  root.append(host);
  sounds(host, deps.sound);
  let state!: MenuState, screen: MenuScreen = "home", page: Page | null = null, shape = "";
  // Choices on the play screen survive a visit to another screen.
  let setup: { format: string; seats: SeatSetup[]; seed: bigint; field: BattlefieldId | "auto" } | null = null;
  let running: ImportProgress | null = null, notice = "", good = false;
  const filter = { colors: new Set<string>(), type: "", rarity: "" as Rarity | "", text: "" };

  const saveLoadout = (change: Partial<Loadout>) => { state = { ...state, loadout: { ...state.loadout, ...change } }; on.loadout(state.loadout); };
  const saveSettings = (change: Partial<Settings>) => { state = { ...state, settings: { ...state.settings, ...change } }; applySettings(state.settings); on.settings(state.settings); };

  function go(next: MenuScreen) {
    deps.sound.sfx(next === "home" ? "ui.back" : "ui.open");
    render(next);
  }
  /** What a page is built from. While this stays the same a page only syncs. */
  const outline = (s: MenuState) => JSON.stringify([s.collection, s.aside == null, s.resumable, s.cards.map((c) => c.id), s.decks.map((d) => d.name), s.formats.map((f) => f.id)]);

  function render(next: MenuScreen) {
    page?.dispose?.();
    screen = next;
    shape = outline(state);
    host.dataset.screen = next;
    page = { home, play, decks, gallery, cosmetics, settings, help }[next]();
    host.replaceChildren(page.node);
    page.node.scrollTop = 0;
    on.preview({ screen: next });
    const focus = page.node.querySelector<HTMLElement>("[data-first]") ?? page.node.querySelector<HTMLElement>("h1");
    if (focus && !document.querySelector("dialog[open]")) focus.focus({ preventScroll: true });
  }

  /** Header, scrolling body and an optional footer for every screen except home. */
  function shell(cls: string, title: string, sub: Child, body: Child[], foot?: Child) {
    const back = iconButton("back", "Back to the main menu", () => go("home"), "back");
    back.dataset.sfx = "back";
    const h = el("h1", "", title);
    h.tabIndex = -1;
    return el("main", "screen " + cls, el("header", "bar", back, h, sub && el("div", "sub", sub)), el("div", "scroll", ...body), foot && el("footer", "foot", foot));
  }

  /** The format of the decks page follows the one of the play page. */
  let shelfFormat = "";
  const deckFormat = () => state.formats.find((f) => f.id === (shelfFormat || setup?.format)) ?? state.formats[0];

  /** Makes a deck the player's own for the next match. */
  function takeDeck(format: string, index: number) {
    const info = state.formats.find((f) => f.id === format)!;
    const { defaults } = state.decksFor(format);
    if (setup?.format !== format) {
      setup = { format, seed: roll(), field: state.loadout.battlefield,
        seats: Array.from({ length: info.min }, (_, i) => ({ human: i === 0, deck: defaults[i] ?? 0, difficulty: "adept" })) };
    }
    setup.seats[0].deck = index;
    saveLoadout({ deck: index });
  }
  /** Opens the deck builder. Afterwards the player is back where they came from. */
  function editDeck(opening: Opening) {
    if (!state.editor) return;
    const left = state.editor.draft(), from = screen;
    if (left && !opening.draft) {
      if (left.format === opening.format && left.localId && left.localId === opening.listing?.localId) opening = { ...opening, draft: left };
      else return confirmAction(host, "You have an unsaved deck", "“" + (left.name || "New deck") + "” is not saved yet. Go on with it, or discard it and open the other deck?",
        "Continue unsaved deck", () => editDeck({ format: left.format, draft: left }), "Discard it", () => { state.editor!.keep(null); editDeck(opening); });
    }
    news.replaceChildren();
    const sheet = buildDeck(host, state, deps, opening, (format, index) => {
      if (!state.decksFor(format).decks[index]?.unfinished) takeDeck(format, index);
      shelfFormat = format;
    }, news);
    sheet.addEventListener("close", () => {
      if (from === "play" || from === "decks") render(from);
      on.leaveBuilder?.();
    });
  }
  /** Tells in the deck builder that new cards wait for it. */
  const news = attrs(el("div", "db-held"), { "aria-live": "polite" });
  function tellBuilder() {
    if (running?.held === "builder")
      return news.replaceChildren(el("p", "", HELD.builder), button("lx-button", () => on.cancelImport(), "Cancel import"));
    const focused = news.contains(document.activeElement);
    news.replaceChildren();
    if (focused) news.closest("dialog")?.querySelector<HTMLElement>("input[type=search]")?.focus();
  }
  /** Opens the player's chosen deck from the play page, and the list of decks from anywhere else. */
  const editorButton = () => state.editor && button("lx-button", () => {
    const format = setup?.format ?? state.formats[0]?.id;
    if (screen !== "play" || !format) return go("decks");
    const listing = state.decksFor(format).decks[setup!.seats[0].deck];
    editDeck({ format, listing });
  }, icon("library"), screen === "play" ? "Edit deck" : "Decks");

  /* --------------------------------------------------------------- decks */
  function decks(): Page {
    const format = deckFormat();
    if (!state.editor || !format) return { node: shell("decks", "Decks", null, [el("p", "lx-hint", "This collection has no playable format.")]) };
    const { sub, body } = deckPage(host, state, deps, {
      format: format.id, open: editDeck, play: (id, index) => { takeDeck(id, index); go("play"); },
      removed: (id, index) => { if (setup?.format === id) for (const s of setup.seats) s.deck = s.deck === index ? 0 : s.deck - Number(s.deck > index); },
      refresh: (id) => { shelfFormat = id; const top = page?.node.querySelector(".scroll")?.scrollTop ?? 0; render("decks"); page!.node.querySelector(".scroll")!.scrollTop = top; },
    });
    return { node: shell("decks", "Decks", sub, body) };
  }

  /* ---------------------------------------------------------------- home */
  function home(): Page {
    const items: [string, string, IconName, () => void][] = [
      ["Play", "Choose a deck and take a seat", "swords", () => go("play")],
      ["Gallery", plural(state.cards.length, "card") + " in five treatments", "library", () => go("gallery")],
      ["Atelier", "Table, companion, sleeve, portrait", "spark", () => go("cosmetics")],
      ["Learn", "Your first turn and every keyword", "book", () => go("help")],
      ["Settings", "Sound, picture and comfort", "gear", () => go("settings")],
    ];
    if (state.editor) items.splice(1, 0, ["Deck builder", "Build, edit or import a list", "hand", () => go("decks")]);
    if (state.resumable) items.unshift(["Resume", "Return to the match in progress", "play", () => on.resume()]);
    const list = el("nav", "choices", ...items.map(([name, hint, sign, run], i) => {
      const b = button("choice" + (i ? "" : " first"), run, el("i", "gem"), el("span", "text", el("b", "", name), el("small", "", hint)), icon(sign));
      b.style.setProperty("--i", String(i));
      if (!i) b.dataset.first = "";
      return b;
    }));
    list.setAttribute("aria-label", "Main menu");
    list.addEventListener("keydown", (e) => {
      const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (!by) return;
      e.preventDefault();
      const all = [...list.querySelectorAll("button")], at = all.indexOf(document.activeElement as HTMLButtonElement);
      all[(at + by + all.length) % all.length].focus();
    });
    const who = button("who", () => go("cosmetics"), playerFace(deps.artUrl, state.loadout.avatar),
      el("span", "text", el("b", "", state.loadout.name || "Player"), el("small", "", state.collection)));
    who.setAttribute("aria-label", "Your profile: " + (state.loadout.name || "Player"));
    const mark = el("h1", "wordmark", el("span", "lx-sr", "Lumen"));
    for (const c of "LUMEN") mark.append(attrs(el("span", "", c), { "aria-hidden": "true" }));
    return {
      node: el("main", "home", el("div", "scrim"), el("div", "column",
        el("div", "brand", el("span", "crest"), mark, el("p", "", el("i"), "A Fine Print table", el("i"))), list, who)),
    };
  }

  /* ---------------------------------------------------------------- play */
  function play(): Page {
    const format = state.formats.find((f) => f.id === setup?.format) ?? state.formats[0];
    if (!format) return { node: shell("play", "Play", null, [el("p", "lx-hint", "This collection has no playable format.")]) };
    const { decks, defaults } = state.decksFor(format.id);
    const ready = (i: number) => !!decks[i] && !decks[i].unfinished;
    const safe = (n: number | undefined) => (n !== undefined && ready(n) ? n : Math.max(0, decks.findIndex((_, i) => ready(i))));
    const seat = (i: number): SeatSetup => ({ human: i === 0, deck: safe(i === 0 && !setup ? state.loadout.deck ?? defaults[0] : defaults[i] ?? i % Math.max(1, decks.length)), difficulty: "adept" });
    if (!setup || setup.format !== format.id)
      setup = { format: format.id, seats: Array.from({ length: format.min }, (_, i) => seat(i)), seed: roll(), field: state.loadout.battlefield };
    const plan = setup;
    for (const s of plan.seats) s.deck = safe(s.deck);

    /** Keeps the player's own deck and skill choices when the new format has room for them. */
    function changeFormat(id: string) {
      const f = state.formats.find((x) => x.id === id)!, next = state.decksFor(id), mine = decks[plan.seats[0].deck]?.name;
      const kept = next.decks.findIndex((d) => d.name === mine);
      setup = {
        ...plan, format: id,
        seats: Array.from({ length: f.min }, (_, i) => ({ human: plan.seats[i]?.human ?? i === 0, difficulty: plan.seats[i]?.difficulty ?? "adept", deck: i === 0 && kept >= 0 ? kept : next.defaults[i] ?? 0 })),
      };
      render("play");
    }

    const lead = el("section", "decks");
    const seats = el("section", "seats");
    const start = button("lx-primary", begin, el("b", "", "Start the match"), el("small"));
    const warning = attrs(el("div", "warning"), { "aria-live": "polite" });

    /** Says which chosen cards hold lines that do nothing (REQ-ING-008). Only the answer for the present choice counts. */
    let asked = "";
    function warn() {
      const choices = plan.seats.map((s) => s.deck), key = choices.join();
      if (!state.gaps || !decks.length || key === asked) return;
      asked = key;
      state.gaps.decks(plan.format, choices).then((gaps) => {
        if (key !== asked) return;
        const found = Object.entries(gaps);
        if (!found.length) return warning.replaceChildren();
        const names = new Map(state.cards.map((c) => [c.id, c.name]));
        warning.replaceChildren(el("details", "unread lx-glass", el("summary", "", icon("warning"), unreadNote(found.length)),
          el("ul", "", ...found.map(([id, gap]) => el("li", "", el("b", "", names.get(id) ?? id), ...gapLines(gap).map((line) => el("p", "", line)))))));
      }, () => {
        if (key !== asked) return;
        asked = "";
        warning.replaceChildren();
      });
    }

    const known = catalogOf(state);
    const frontOf = (d: DeckListing) => deckFront(deps, d, known.get(d.cover ?? "")?.face, d.colors);
    function deckCard(d: DeckListing, i: number) {
      const colors = d.colors ?? [];
      const b = button("lx-deck", () => { plan.seats[0].deck = i; saveLoadout({ deck: i }); preview(i); paint(); },
        frontOf(d), el("span", "shade"),
        el("span", "words", el("span", "colors", ...colors.map((c) => deps.manaGlyph(c, 22))), el("b", "", d.name), el("small", "", d.unfinished ? "Not ready to play" : d.description)), el("i", "edge"));
      b.disabled = !!d.unfinished;
      attrs(b, { role: "radio" });
      b.style.setProperty("--hue", hue(colors));
      b.style.setProperty("--i", String(i));
      b.addEventListener("pointerenter", () => preview(i));
      return tilt(b, 10);
    }
    const preview = (i: number) => { const id = decks[i]?.id as BattlefieldId | undefined; if (id && deps.battlefields.some((f) => f.id === id)) on.preview({ battlefield: id, screen: "play" }); };
    // With four decks or fewer each gets a tall picture. A long list becomes a scrolling shelf.
    const shelf = attrs(el("div", "shelf"), { role: "radiogroup", "aria-label": "Your deck" });
    decks.forEach((d, i) => shelf.append(deckCard(d, i)));
    if (!decks.length) shelf.append(el("div", "bare lx-glass", el("p", "prose", "None of the supplied decks fits " + format.name + ". Build one to play."),
      state.editor && button("lx-button", () => editDeck({ format: format.id }), icon("library"), "Build a deck")));
    shelf.style.setProperty("--n", String(Math.max(1, decks.length)));
    arrows(shelf);
    lead.append(divider("Your deck"), shelf);

    function rowFor(s: SeatSetup, i: number) {
      const d = decks[s.deck], name = i ? "Player " + (i + 1) : "You";
      const pick = (by: number) => { do s.deck = (s.deck + by + decks.length) % decks.length; while (!ready(s.deck)); paint(); };
      const prev = button("lx-round small", () => pick(-1), icon("left")), next = button("lx-round small", () => pick(1), icon("right"));
      prev.setAttribute("aria-label", "Previous deck for " + name);
      next.setAttribute("aria-label", "Next deck for " + name);
      prev.disabled = next.disabled = decks.filter((_, n) => ready(n)).length < 2;
      const cover = d ? frontOf(d) : el("span", "lx-art cover");
      const row = el("div", "seat", cover, el("div", "text", el("small", "", name), attrs(el("b", "", d?.name ?? "No deck"), { "aria-live": "polite" })), el("div", "switch", prev, next),
        segmented(name + " is played by", [{ value: false, text: "Bot", node: icon("bot") }, { value: true, text: "Person", node: icon("person") }], s.human, (v) => { s.human = v; paint(); }, "kind"),
        segmented("Skill of " + name, LEVELS, s.difficulty, (v) => { s.difficulty = v; }, "level"));
      row.style.setProperty("--hue", hue(d?.colors ?? []));
      row.querySelector<HTMLElement>(".level")!.inert = s.human;
      row.classList.toggle("human", s.human);
      return row;
    }
    function paint() {
      [...shelf.children].forEach((b, i) => { b.setAttribute("aria-checked", String(i === plan.seats[0].deck)); (b as HTMLElement).tabIndex = i === plan.seats[0].deck ? 0 : -1; });
      const focus = document.activeElement?.closest(".seats") ? [...seats.querySelectorAll("button")].indexOf(document.activeElement as HTMLButtonElement) : -1;
      const own = plan.seats[0];
      seats.replaceChildren(
        divider(plan.seats.length > 2 ? "Opponents" : "Opponent"),
        ...plan.seats.slice(1).map((s, i) => rowFor(s, i + 1)),
        toggle("Let a bot play my deck", !own.human, (v) => { own.human = !v; paint(); }, "Sit back and watch the match"),
      );
      if (focus >= 0) seats.querySelectorAll("button")[focus]?.focus();
      const people = plan.seats.filter((s) => s.human).length;
      (start.lastElementChild as HTMLElement).textContent = !people ? "Watch the bots play" : people > 1 ? "Shared device: hands stay hidden between turns" : decks[own.deck]?.name ?? "";
      start.disabled = !plan.seats.every((x) => ready(x.deck));
      length.hidden = plan.seats.length !== 2;
      warn();
    }
    function begin() {
      const { format: id, seats: s, seed, field } = plan;
      const match: MatchSetup = { format: id, seed, seats: s.map((x) => ({ ...x })), battlefield: field, bestOf: s.length === 2 ? state.loadout.bestOf : 1 };
      // A fresh table next time, unless the player typed a seed on purpose.
      if (!pinned) plan.seed = roll();
      on.start(match);
    }
    let pinned = false;
    const seedInput = attrs(el("input"), { inputmode: "numeric", autocomplete: "off", spellcheck: "false", "aria-label": "Match seed" });
    seedInput.value = String(plan.seed);
    seedInput.oninput = () => {
      const ok = /^\d{1,20}$/.test(seedInput.value.trim()) && BigInt(seedInput.value) <= 0xffffffffffffffffn;
      attrs(seedInput, { "aria-invalid": !ok });
      if (ok) { plan.seed = BigInt(seedInput.value); pinned = true; }
      start.disabled = !ok || !plan.seats.every((x) => ready(x.deck));
    };
    const shuffle = iconButton("dice", "New seed", () => { plan.seed = roll(); pinned = false; seedInput.value = String(plan.seed); seedInput.oninput!(new Event("input") as InputEvent); deps.sound.sfx("card.shuffle"); }, "small");

    const places = attrs(el("div", "places"), { role: "radiogroup", "aria-label": "Battlefield" });
    const fields: { id: BattlefieldId | "auto"; name: string; note: string }[] = [
      { id: "auto", name: "Match my deck", note: "The home of your deck" }, ...deps.battlefields.map((f) => ({ id: f.id, name: f.name, note: f.tagline })),
    ];
    for (const f of fields) {
      const b = button("place", () => { plan.field = f.id; mark(); saveLoadout({ battlefield: f.id }); if (f.id !== "auto") on.preview({ battlefield: f.id, screen: "play" }); else preview(plan.seats[0].deck); },
        f.id === "auto" ? el("span", "auto", icon("spark")) : placePicture(f.id, 280, 158), el("b", "", f.name));
      b.title = f.note;
      attrs(b, { role: "radio" });
      places.append(b);
    }
    arrows(places);
    const mark = () => [...places.children].forEach((b, i) => { const yes = fields[i].id === plan.field; b.setAttribute("aria-checked", String(yes)); (b as HTMLElement).tabIndex = yes ? 0 : -1; });
    mark();

    const length = el("div", "field", el("span", "", "Match"),
      segmented<BestOf>("Match length", [{ value: 1, text: "Best of 1" }, { value: 3, text: "Best of 3" }], state.loadout.bestOf, (bestOf) => saveLoadout({ bestOf })),
      el("p", "lx-hint blurb", "Best of 3 goes to the first with two wins. Between games you can swap cards with your sideboard."));
    const rulesBox = el("section", "options", divider("Table"),
      state.formats.length > 1 ? el("div", "field", el("span", "", "Format"), segmented("Format", state.formats.map((f) => ({ value: f.id, text: f.name })), format.id, (id) => changeFormat(id), "wrap"), el("p", "lx-hint blurb", format.blurb)) : el("p", "lx-hint", format.blurb),
      format.max > format.min ? el("div", "field", el("span", "", "Players"), segmented("Players", Array.from({ length: format.max - format.min + 1 }, (_, i) => ({ value: format.min + i, text: String(format.min + i) })), plan.seats.length, (n) => {
        while (plan.seats.length > n) plan.seats.pop();
        while (plan.seats.length < n) plan.seats.push(seat(plan.seats.length));
        paint();
      }, "wrap")) : null,
      length, places,
      el("div", "field", el("span", "", "Seed"), el("label", "lx-input seed", seedInput), shuffle));
    paint();
    return { node: shell("play", "Play", editorButton(), [lead, el("div", "lower", seats, rulesBox)], el("div", "go", warning, start)) };
  }

  /* ------------------------------------------------------------- gallery */
  function gallery(): Page {
    const grid = el("div", "wall"), total = attrs(el("p", "lx-hint total"), { "aria-live": "polite" });
    const cells = new Map<string, { node: HTMLButtonElement; face: CardFace }>();
    let page = 0;
    const pageSize = 72;
    const watcher = new IntersectionObserver((seen) => {
      for (const e of seen) if (e.isIntersecting) { watcher.unobserve(e.target); draw((e.target as HTMLElement).dataset.id!); }
    }, { rootMargin: "300px" });
    const draw = (id: string) => {
      const cell = cells.get(id);
      if (!cell) return;
      cell.node.replaceChildren(picture(deps.portrait, cell.face, 230));
    };
    let visible: CardFace[] = [];
    function match(f: CardFace) {
      if (filter.type && !f.types.includes(filter.type)) return false;
      if (filter.rarity && f.rarity !== filter.rarity) return false;
      if (filter.colors.size) {
        const own: string[] = f.colors.length ? f.colors : f.landColors?.length ? f.landColors : ["C"];
        if (![...filter.colors].every((c) => own.includes(c))) return false;
      }
      const q = filter.text.trim().toLowerCase();
      return !q || [f.name, f.typeLine, f.text].some((t) => t.toLowerCase().includes(q));
    }
    const prev = iconButton("left", "Previous gallery page", () => { page--; sift(); }, "small");
    const next = iconButton("right", "Next gallery page", () => { page++; sift(); }, "small");
    function refilter() { page = 0; sift(); }
    const pageCount = el("span");
    const pages = el("div", "db-pages", prev, pageCount, next);
    function sift() {
      visible = state.cards.filter(match);
      const count = Math.ceil(visible.length / pageSize);
      page = Math.min(page, Math.max(0, count - 1));
      pages.hidden = count < 2;
      prev.disabled = !page;
      next.disabled = page + 1 >= count;
      pageCount.textContent = (page + 1) + " / " + count;
      watcher.disconnect();
      grid.replaceChildren();
      cells.clear();
      visible.slice(page * pageSize, (page + 1) * pageSize).forEach(mount);
      total.textContent = visible.length === state.cards.length ? plural(visible.length, "card") : visible.length + " of " + plural(state.cards.length, "card");
      none.hidden = visible.length > 0;
      reset.hidden = !filter.colors.size && !filter.type && !filter.rarity && !filter.text;
    }
    function open(id: string) {
      const now = () => visible.findIndex((f) => f.id === current);
      let current = id;
      const face = cells.get(id)!.face;
      on.preview({ card: face, screen: "gallery" });
      showDetail(host, deps, face, {
        unread: async (f) => {
          const gap = (await state.gaps?.cards([f.id]))?.[f.id];
          return gap ? gapLines(gap) : [];
        },
        browse: (by) => { const f = visible[(now() + by + visible.length) % visible.length]; if (!f) return null; current = f.id; on.preview({ card: f, screen: "gallery" }); return f; },
        customize: (style: CardStyle, foil: boolean) => {
          const updated = { ...visible[now()], style, foil };
          visible[now()] = updated;
          saveLoadout({ styles: { ...state.loadout.styles, [current]: style }, foils: { ...state.loadout.foils, [current]: foil } });
          on.preview({ card: updated, screen: "gallery" });
        },
        onclose: () => {
          on.preview({ card: null, screen: "gallery" });
          if (!cells.has(current) && now() >= 0) { page = Math.floor(now() / pageSize); sift(); }
          cells.get(current)?.node.focus();
        },
      });
    }
    function mount(f: CardFace, i: number) {
      const node = button("lx-pickcard", () => open(f.id), el("span", "lx-card"));
      node.setAttribute("aria-label", f.name + ", " + f.typeLine);
      node.dataset.id = f.id;
      node.style.setProperty("--i", String(Math.min(i, 18)));
      cells.set(f.id, { node, face: f });
      grid.append(tilt(node, 11));
      watcher.observe(node);
    }
    const none = el("p", "empty", "No card matches these filters.");
    const search = attrs(el("input"), { type: "search", placeholder: "Name, type or rules text", "aria-label": "Search cards" });
    search.value = filter.text;
    search.oninput = () => { filter.text = search.value; refilter(); };
    const colors = attrs(el("div", "colors"), { role: "group", "aria-label": "Colors" });
    for (const c of [...COLORS, "C" as const]) {
      const b = button("gem", () => { if (!filter.colors.delete(c)) filter.colors.add(c); b.setAttribute("aria-pressed", String(filter.colors.has(c))); refilter(); }, deps.manaGlyph(c, 26));
      attrs(b, { "aria-pressed": filter.colors.has(c), "aria-label": colorName(c), title: colorName(c) });
      colors.append(b);
    }
    const types = ["CREATURE", "INSTANT", "SORCERY", "ENCHANTMENT", "ARTIFACT", "LAND"].filter((t) => state.cards.some((c) => c.types.includes(t)));
    const type = () => segmented("Card type", [{ value: "", text: "All" }, ...types.map((t) => ({ value: t, text: t.charAt(0) + t.slice(1).toLowerCase() }))], filter.type, (v) => { filter.type = v; refilter(); });
    const rarity = () => segmented("Rarity", [{ value: "" as const, text: "Any" }, ...(["common", "uncommon", "rare", "mythic"] as const).map((r) => ({ value: r, text: r.charAt(0).toUpperCase() + r.slice(1), node: el("i", "pip " + r) }))], filter.rarity, (v) => { filter.rarity = v; refilter(); });
    const bar = el("div", "filters");
    const reset = button("lx-button", () => { filter.colors.clear(); filter.type = filter.rarity = filter.text = ""; search.value = ""; fill(); refilter(); }, "Clear filters");
    const fill = () => {
      colors.querySelectorAll("button").forEach((b) => b.setAttribute("aria-pressed", "false"));
      bar.replaceChildren(el("label", "lx-input", icon("search"), search), colors, type(), rarity(), reset);
    };
    fill();
    [...colors.children].forEach((b, i) => b.setAttribute("aria-pressed", String(filter.colors.has([...COLORS, "C"][i]))));
    sift();
    return {
      node: shell("gallery", "Gallery", el("div", "db-gallery", total, editorButton()), [bar, pages, grid, none]),
      sync: sift,
      dispose: () => watcher.disconnect(),
    };
  }

  /* ----------------------------------------------------------- cosmetics */
  function cosmetics(): Page {
    const group = <T,>(cls: string, label: string, items: { value: T; name: string; note?: string; node: Node }[], value: () => T, choose: (v: T) => void) => {
      const box = attrs(el("div", "wares " + cls), { role: "radiogroup", "aria-label": label });
      const caption = el("p", "lx-hint caption");
      const mark = () => items.forEach((it, i) => {
        const yes = it.value === value(), b = box.children[i] as HTMLElement;
        b.setAttribute("aria-checked", String(yes));
        b.tabIndex = yes ? 0 : -1;
        if (yes) caption.textContent = it.note ? it.name + ". " + it.note : it.name;
      });
      for (const it of items) {
        const b = button("ware", () => { choose(it.value); mark(); }, el("span", "view", it.node), el("b", "", it.name));
        if (it.note) b.title = it.note;
        attrs(b, { role: "radio" });
        box.append(b);
      }
      mark();
      if (!box.querySelector('[tabindex="0"]')) (box.firstElementChild as HTMLElement | null)?.setAttribute("tabindex", "0");
      arrows(box);
      return el("section", "ware-group", divider(label), caption, box);
    };
    const name = attrs(el("input"), { maxlength: 24, autocomplete: "nickname", "aria-label": "Your name", placeholder: "Your name" });
    name.value = state.loadout.name;
    name.onchange = () => saveLoadout({ name: name.value.trim() });
    return {
      node: shell("cosmetics", "Atelier", el("label", "lx-input name", icon("person"), name), [
        group("fields", "Battlefield", [{ value: "auto" as BattlefieldId | "auto", name: "Match my deck", note: "The home of the deck you play", node: el("span", "auto", icon("spark")) },
          ...deps.battlefields.map((f) => ({ value: f.id as BattlefieldId | "auto", name: f.name, note: f.tagline, node: placePicture(f.id, 320, 180) as Node }))],
        () => state.loadout.battlefield, (v) => { saveLoadout({ battlefield: v }); if (v !== "auto") on.preview({ battlefield: v, screen: "cosmetics" }); }),
        group("companions", "Companion", [...deps.companions.map((c) => ({ value: c.id as Loadout["companion"], name: c.name, note: c.tagline, node: medallion(c.id) })), { value: null, name: "None", note: "Play alone", node: medallion(null) }],
          () => state.loadout.companion, (v) => { saveLoadout({ companion: v }); on.preview({ companion: v, screen: "cosmetics" }); }),
        group("sleeves", "Sleeve", deps.sleeves.map((s) => ({ value: s.id, name: s.name, note: s.tagline, node: tilt(sleevePicture(s.id, 220), 14) })),
          () => state.loadout.sleeve, (v) => { saveLoadout({ sleeve: v }); on.preview({ sleeve: v, screen: "cosmetics" }); }),
        group("avatars", "Portrait", PORTRAITS.map((p) => ({ value: p.id, name: p.name, node: playerFace(deps.artUrl, p.id) })), () => state.loadout.avatar, (v) => saveLoadout({ avatar: v })),
      ]),
    };
  }

  /* ------------------------------------------------------------ settings */
  function settings(): Page {
    const slider = (label: string, min: number, max: number, step: number, value: number, text: (v: number) => string, change: (v: number) => void) => {
      const input = attrs(el("input"), { type: "range", min, max, step, "aria-label": label }), out = el("output");
      input.value = String(value);
      const paint = () => { const v = Number(input.value); out.textContent = text(v); input.setAttribute("aria-valuetext", text(v)); input.style.setProperty("--at", ((v - min) / (max - min)) * 100 + "%"); };
      input.oninput = () => { paint(); change(Number(input.value)); };
      paint();
      return el("label", "slide", el("span", "", label), input, out);
    };
    const percent = (v: number) => Math.round(v * 100) + "%";
    const volume = (key: "master" | "music" | "effects" | "ambience", label: string) =>
      slider(label, 0, 1, 0.05, state.settings.volumes[key], (v) => (v ? percent(v) : "Off"), (v) => saveSettings({ volumes: { ...state.settings.volumes, [key]: v } }));
    const s = state.settings;
    const problem = attrs(el("p", "alert", notice), { role: "alert" });
    const file = (label: string, hint: string, accept: string) => {
      const input = attrs(el("input"), { type: "file", accept, "aria-label": label }), name = el("small", "", hint);
      input.onchange = () => { name.textContent = input.files?.[0]?.name ?? hint; ready(); };
      return { input, node: el("label", "file", icon("upload"), el("span", "text", el("b", "", label), name), input) };
    };
    const db = file("Card database", "A .fpdb file", ".fpdb"), list = file("Deck list", "A .json file", ".json,application/json");
    const update = state.aside == null ? null : file("Card update", "A .fpup file", ".fpup");
    update?.input.addEventListener("change", () => {
      const [picked] = update.input.files ?? [];
      // The same file can be picked again.
      update.input.value = "";
      if (picked) on.updateCollection(picked);
    });
    const bring = button("lx-button", () => {
      const [a, b] = [db.input.files?.[0], list.input.files?.[0]];
      if (a && b) on.importCollection(a, b);
    }, "Import");
    const ready = () => { bring.disabled = !db.input.files?.length || !list.input.files?.length; };
    ready();
    const restore = button("lx-button", () => on.restoreCollection(), "Use the showcase set");
    const cancel = button("lx-button", () => on.cancelImport(), "Cancel");
    const { bar, count, paint: fill } = progressBar("Import progress");
    const steps = el("ol", "import-steps"), said = attrs(el("p", "lx-sr"), { role: "status" });
    const held = el("p", "prose");
    const panel = el("div", "importing", steps, bar, count, held);
    let drawn = "";
    /** Follows the import. Only a new step is announced, and focus moves only when its button goes away. */
    function importing() {
      const p = running, focus = document.activeElement;
      const lost = p ? focus === bring || db.node.contains(focus) || list.node.contains(focus) || !!update?.node.contains(focus) : focus === cancel;
      for (const node of [db.node, list.node, bring, update?.node]) if (node) node.hidden = !!p;
      panel.hidden = cancel.hidden = !p;
      restore.disabled = !!p;
      if (problem.textContent !== notice) problem.textContent = notice;
      problem.className = good ? "alert good" : "alert";
      if (p) {
        const at = p.held ? p.steps.length : p.current;
        if (drawn !== p.steps.join("\n")) {
          drawn = p.steps.join("\n");
          steps.replaceChildren(...p.steps.map((text) => el("li", "", icon("check"), text)));
        }
        [...steps.children].forEach((li, i) => {
          attrs(li, { "aria-current": i === at ? "step" : null });
          li.className = i < at ? "done" : i === at ? "now" : "";
        });
        bar.hidden = count.hidden = !!p.held;
        held.hidden = !p.held;
        held.textContent = p.held ? HELD[p.held] : "";
        fill(p);
        const text = p.held ? HELD[p.held] : `Step ${at + 1} of ${p.steps.length}: ${p.steps[at]}`;
        if (said.textContent !== text) said.textContent = text;
      } else said.textContent = "";
      if (lost) (p ? cancel : bring.disabled ? update?.input ?? db.input : bring).focus({ preventScroll: true });
    }
    importing();
    const waiting = el("p", "alert"), sync = ({ aside }: MenuState) => { waiting.textContent = aside ? asideText(aside) : ""; };
    sync(state);
    return {
      importing, sync,
      node: shell("settings", "Settings", null, [el("div", "columns",
        el("section", "card lx-glass", el("h2", "", "Sound"), volume("master", "Everything"), volume("music", "Music"), volume("effects", "Effects"), volume("ambience", "Ambience")),
        el("section", "card lx-glass", el("h2", "", "Picture"),
          el("div", "field", el("span", "", "Quality"), segmented("Quality", (["auto", "low", "medium", "high", "ultra"] as const).map((v) => ({ value: v, text: v.charAt(0).toUpperCase() + v.slice(1) })), s.quality, (v) => saveSettings({ quality: v }), "wrap")),
          slider("Text size", 0.9, 1.4, 0.05, s.textScale, percent, (v) => saveSettings({ textScale: v })),
          toggle("Less motion", s.reducedMotion, (v) => saveSettings({ reducedMotion: v }), "No shaking, flashes or long flights"),
          toggle("Patterned highlights", s.patternHalos, (v) => saveSettings({ patternHalos: v }), "Shapes as well as colors around cards")),
        el("section", "card lx-glass", el("h2", "", "Play"),
          slider("Speed", 0.6, 1.6, 0.1, s.speed, (v) => v.toFixed(1) + "×", (v) => saveSettings({ speed: v })),
          toggle("Automatic pass", s.autoPass, (v) => saveSettings({ autoPass: v }), "Skips stops where you can do nothing"),
          toggle("Automatic payment", s.autoTap, (v) => saveSettings({ autoTap: v }), "Taps lands for you when the choice is safe"),
          toggle("Choose graveyard order when several cards go there together", s.orderGraveyard, (v) => saveSettings({ orderGraveyard: v }), "Otherwise the engine picks an order"),
          toggle("Stop on my own spells", s.stopOwnSpell, (v) => saveSettings({ stopOwnSpell: v }), "Lets you answer your own spell or ability"),
          toggle("Stop at end step", s.stopEndStep, (v) => saveSettings({ stopEndStep: v }), "A last chance to act in every turn")),
        el("section", "card lx-glass", el("h2", "", "Collection"), el("p", "lx-hint", "In use: " + state.collection),
          waiting, update?.node ?? null,
          el("p", "lx-hint", "Import a card database that you built yourself. It stays on this device, is remembered for the next start and is not signed, so use only files you trust."),
          db.node, list.node, panel, el("div", "row", bring, cancel, restore), el("p", "lx-hint", "Going back to the showcase set also forgets the cards you imported."), problem, said))]),
    };
  }

  /* ---------------------------------------------------------------- help */
  function help(): Page {
    const step = (n: number, title: string, text: string) => el("li", "", el("i", "", String(n)), el("div", "", el("b", "", title), el("p", "", rich(text, deps.manaGlyph, 18))));
    const key = (keys: string[], text: string) => el("div", "", el("dt", "", ...keys.map((k) => el("kbd", "", k))), el("dd", "", text));
    return {
      node: shell("help", "Learn", null, [el("div", "columns",
        el("section", "card lx-glass first-turn", el("h2", "", "Your first turn"), el("ol", "steps",
          step(1, "Look at your hand", "Seven cards. Lands make mana, everything else costs it. Two to five lands is a good start."),
          step(2, "Play a land", "One each turn. Click it, or drag it to the table."),
          step(3, "Cast something", "The symbols beside the name of a card are its price: {1}{G} is one green mana and one of any color. Cards you can afford glow."),
          step(4, "Attack", "Creatures wait one turn, then they can attack. Your opponent chooses who blocks."),
          step(5, "Pass the turn", "The bright button always says what happens next. Bring the other side from 20 life to 0 to win."))),
        el("section", "card lx-glass", el("h2", "", "The stack"), el("p", "prose", "Spells wait on the right side of the screen before they happen, and both players may answer. The newest one is on top and happens first."),
          el("h2", "", "Controls"), el("dl", "keys",
            key(["Space", "Enter"], "Press the bright button"), key(["Esc"], "Close, or take back a spell you are casting"), key(["Tab"], "Move through every choice in the panel"),
            key(["L"], "Open the match log"), key(["Click"], "Play, choose, attack or block"), key(["Hold", "Right click"], "Read a card up close"))),
        el("section", "card lx-glass wide", el("h2", "", "Keywords"), el("dl", "words", ...Object.values(KEYWORDS).map(([name, text]) => el("div", "", el("dt", "", name), el("dd", "", text))))))]),
    };
  }

  const keys = (e: KeyboardEvent) => {
    if (!host.isConnected) return removeEventListener("keydown", keys);
    if (host.hidden || e.key !== "Escape" || document.querySelector("dialog[open]") || screen === "home") return;
    e.stopImmediatePropagation();
    go("home");
  };
  addEventListener("keydown", keys);
  // The table behind the menu must not see keys that belong to the menu.
  host.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") e.stopPropagation(); });

  return {
    show(next, s) {
      state = s;
      applySettings(s.settings);
      host.hidden = false;
      render(next);
    },
    update(s) {
      if (!state) { state = s; return; }
      state = s;
      applySettings(s.settings);
      if (host.hidden) return;
      if (outline(s) !== shape) render(screen);
      else page?.sync?.(s);
    },
    hide() {
      host.hidden = true;
      page?.dispose?.();
      page = null;
      host.replaceChildren();
    },
    get visible() { return !host.hidden; },
    get screen() { return host.hidden ? null : screen; },
    get building() { return !!host.querySelector("dialog.lx-builder[open]"); },
    importing(progress, text, fine = false) {
      running = progress;
      notice = text;
      good = fine;
      page?.importing?.();
      tellBuilder();
    },
    error(message) {
      host.querySelector(".lx-error")?.remove();
      const node = attrs(el("div", "lx-error lx-glass", icon("warning"), el("p", "", message)), { role: "alert" });
      node.append(iconButton("close", "Dismiss", () => node.remove(), "small"));
      host.append(node);
      deps.sound.sfx("ui.error");
    },
    busy(on) {
      host.querySelector(".lx-busy")?.remove();
      if (on) host.append(attrs(el("div", "lx-busy lx-glass", icon("hourglass"), el("p", "", "Thinking…")), { role: "status" }));
    },
  };
}

function roll() {
  const n = crypto.getRandomValues(new Uint32Array(2));
  // Short enough to read out loud, wide enough never to repeat by accident.
  return (BigInt(n[0]) * 4294967296n + BigInt(n[1])) % 1_000_000_000_000n;
}

/** Arrow keys inside a radio group of pictures. */
function arrows(box: HTMLElement) {
  box.addEventListener("keydown", (e) => {
    const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!by) return;
    e.preventDefault();
    const all = [...box.children] as HTMLElement[], next = all[(all.indexOf(document.activeElement as HTMLElement) + by + all.length) % all.length];
    next.focus();
    next.click();
  });
}

function applySettings(s: Settings) {
  const { dataset, style } = document.documentElement;
  dataset.lxStill = String(s.reducedMotion);
  style.setProperty("--lx-text", String(Math.min(1.4, Math.max(0.9, s.textScale || 1))));
}
