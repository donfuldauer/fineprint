// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardFace } from "../contracts";
import type { Decision, Hud, HudHandlers, HudState, SeatState, StackItem, UiDeps, ZoneName } from "./contract";
import { artwork, attrs, button, byKeyboard, dismiss, el, hue, iconButton, modal, picture, plural, rich, sounds, still, toggle, words } from "./dom";
import { icon, type IconName } from "./icons";
import { ask, showDetail, showZone } from "./sheets";
import { showSideboard } from "./sideboard";
import { KEYWORDS, keywordsOf, phaseIndex, PHASES, stepName } from "./words";

const EMOTES: { kind: "hello" | "cheer" | "gasp" | "taunt"; icon: IconName; text: string }[] = [
  { kind: "hello", icon: "wave", text: "Hello" }, { kind: "cheer", icon: "cheer", text: "Well played" },
  { kind: "gasp", icon: "gasp", text: "Whoa" }, { kind: "taunt", icon: "taunt", text: "Is that all?" },
];

/** One player's plate. Built once, then patched, so numbers can animate. */
class Plate {
  readonly element: HTMLElement;
  readonly face: HTMLButtonElement;
  private readonly life = el("b", "life");
  private readonly name = el("span", "name");
  private readonly counts = el("div", "counts");
  private readonly mana = el("div", "mana");
  private readonly marks = el("div", "marks");
  private readonly crest = el("i", "crest");
  private readonly zones = new Map<string, HTMLElement>();
  private shown = NaN;
  private avatar = "";
  private signature = "";
  private roll = 0;

  constructor(seat: SeatState, private readonly deps: UiDeps, on: HudHandlers) {
    this.face = button("face", () => on.player(seat.id), el("i", "halo"), el("span", "pic"), el("i", "ring"), this.crest, this.life);
    this.element = el("section", "lx-plate", this.face, el("div", "side", this.name, this.counts, this.mana, this.marks));
    const zone = (key: "hand" | ZoneName, label: string) => {
      const n = el("b"), inner = [icon(key), n];
      const node = key === "hand" ? el("span", "count", ...inner) : button("count", () => on.zone(seat.id, key as ZoneName), ...inner);
      node.dataset.zone = key;
      node.title = label;
      this.counts.append(node);
      this.zones.set(key, node);
    };
    zone("hand", "Cards in hand");
    zone("library", "Library");
    zone("graveyard", "Graveyard");
    zone("exile", "Exile");
    zone("command", "Command zone");
  }

  update(s: SeatState) {
    const { element: e } = this;
    const signature = JSON.stringify(s);
    if (signature === this.signature) return;
    this.signature = signature;
    e.className = "lx-plate " + (s.mine ? "mine" : "theirs") + (s.active ? " active" : "") + (s.priority ? " priority" : "") + (s.lost ? " lost" : "") + (s.life <= 5 && !s.lost ? " low" : "");
    e.dataset.halo = s.halo;
    e.setAttribute("aria-label", s.name);
    this.name.replaceChildren(s.name, s.human ? "" : icon("bot"));
    this.face.setAttribute("aria-label", `${s.name}, ${s.life} life${s.lost ? ", out of the game" : s.active ? ", taking their turn" : ""}`);
    if (s.avatar !== this.avatar) {
      this.avatar = s.avatar;
      this.face.children[1].replaceChildren(artwork(this.deps.artUrl(s.avatar), "avatar"));
    }
    for (const [key, node] of this.zones) {
      const n = s[key as "hand" | ZoneName], label = node.title.toLowerCase();
      const b = node.querySelector("b")!;
      if (b.textContent !== String(n)) {
        if (b.textContent) { node.classList.remove("bump"); void node.offsetWidth; node.classList.add("bump"); }
        b.textContent = String(n);
      }
      node.setAttribute("aria-label", key === "hand" ? plural(n, "card") + " in hand" : `${words(label)}, ${plural(n, "card")}`);
      if (key === "hand") node.setAttribute("role", "img");
      node.classList.toggle("empty", n === 0);
      if (key === "command" || key === "exile") node.hidden = n === 0 && (key === "command" || !s.mine);
    }
    this.mana.replaceChildren(...s.mana.filter((m) => m.amount > 0).map((m) => {
      const gem = el("span", "gem", this.deps.manaGlyph(m.color, 20), m.amount > 1 && el("b", "", String(m.amount)), m.restricted && el("small", "", "restricted"));
      gem.style.setProperty("--hue", hue([m.color]));
      if (m.restricted) gem.title = "Pays for certain things only";
      return attrs(gem, { role: "img", "aria-label": m.amount + " mana " + m.color + (m.restricted ? ", restricted" : "") });
    }));
    this.marks.replaceChildren(
      ...Object.entries(s.counters).filter(([, n]) => n > 0).map(([kind, n]) => el("span", "tag", words(kind) + " ", el("b", "", String(n)))),
      ...(s.marks ?? []).map((text) => el("span", "tag plain", text)));
    this.setLife(s.life);
  }

  private setLife(next: number) {
    const from = this.shown;
    this.shown = next;
    cancelAnimationFrame(this.roll);
    this.life.classList.toggle("long", String(next).length > 2);
    if (Number.isNaN(from) || from === next || still()) { this.life.textContent = String(next); if (Number.isNaN(from) || from === next) return; }
    const tone = next > from ? "gain" : "loss", { element: e } = this;
    e.classList.remove("gain", "loss");
    void e.offsetWidth;
    e.classList.add(tone);
    const delta = el("span", "delta " + tone, (next > from ? "+" : "−") + Math.abs(next - from));
    delta.addEventListener("animationend", () => delta.remove());
    this.face.append(delta);
    if (still()) return;
    const start = performance.now(), span = Math.min(700, 180 + Math.abs(next - from) * 60);
    const tick = (now: number) => {
      const k = Math.min(1, (now - start) / span);
      this.life.textContent = String(Math.round(from + (next - from) * (1 - (1 - k) ** 3)));
      if (k < 1) this.roll = requestAnimationFrame(tick);
    };
    this.roll = requestAnimationFrame(tick);
  }
}

export function createHud(root: HTMLElement, deps: UiDeps, on: HudHandlers): Hud {
  const plates = new Map<string, Plate>();
  const top = attrs(el("div", "lx-foes"), { role: "group", "aria-label": "Opponents" });
  const mine = el("div", "lx-me");

  /* ---- turn and phases */
  const turn = el("span", "turn"), now = el("b", "now"), sky = attrs(el("span", "sky"), { hidden: true });
  const track = attrs(el("ol", "track"), { "aria-hidden": "true" });
  const PHASE_ICONS: IconName[] = ["sun", "diamond", "swords", "diamond", "moon"];
  const beats = PHASES.map((phase, i) => {
    const pips = phase.steps.length > 1 ? el("span", "pips", ...phase.steps.map(() => el("i"))) : null;
    const li = el("li", phase.id, el("span", "node", icon(PHASE_ICONS[i])), pips);
    li.title = phase.name;
    track.append(li);
    return { li, pips };
  });
  const phases = el("div", "lx-phases", el("div", "line", turn, sky, now), track);
  const announce = attrs(el("p", "lx-sr"), { "aria-live": "polite" });

  /* ---- the stack */
  const stackList = el("ol", "items");
  const stack = attrs(el("section", "lx-stack", el("h2", "", "Stack"), stackList), { "aria-label": "Stack" });
  const entries = new Map<string, HTMLElement>();
  /** The newest words for each entry. They can grow while it waits. */
  const waits = new Map<string, StackItem>();

  /* ---- decision dock */
  const waiting = el("div", "lx-waiting", el("span", "dots", el("i"), el("i"), el("i")), el("b"));
  const slot = el("div", "slot");
  const dock = el("div", "lx-dock", slot, waiting, phases);
  let current: Decision | null = null;

  /* ---- corner tools */
  const unread = el("i", "dot");
  const tools = el("nav", "lx-tools");
  tools.setAttribute("aria-label", "Match");
  const menuButton = iconButton("menu", "Match menu", openMenu);
  const logButton = iconButton("log", "Match log (L)", () => setLog(!logOpen));
  logButton.append(unread);
  const pauseButton = iconButton("pause", "Pause", () => on.pause(!state?.paused));
  const autoButton = iconButton("skip", "Pass automatically when nothing can be done", () => on.autoPass(!state?.autoPass));
  tools.append(menuButton, logButton, pauseButton, autoButton);
  const ticker = attrs(el("p", "lx-ticker"), { "aria-hidden": "true" });

  /* ---- log */
  const logList = attrs(el("ol", "entries"), { role: "log", tabindex: 0, "aria-label": "Match log" });
  const logClose = iconButton("close", "Close the log", () => { setLog(false); logButton.focus(); }, "small");
  const log = el("aside", "lx-log lx-glass", el("header", "", el("h2", "", "Match log"), logClose), logList);
  log.hidden = true;
  let logOpen = false, lastLog = -1;

  /* ---- emotes */
  const emoteButton = iconButton("emote", "Emotes", () => setWheel(!!wheel.hidden), "emote");
  const wheel = attrs(el("div", "lx-wheel"), { role: "group", "aria-label": "Emotes" });
  EMOTES.forEach((e, i) => {
    const b = button("wedge", () => { setWheel(false); on.emote(e.kind); }, icon(e.icon), el("span", "", e.text));
    b.style.setProperty("--i", String(i));
    wheel.append(b);
  });
  wheel.hidden = true;
  mine.append(emoteButton, wheel);

  /* ---- transient things */
  const banners = attrs(el("div", "lx-banner"), { role: "status" });
  const toasts = attrs(el("div", "lx-toasts"), { role: "status" });
  const peek = attrs(el("div", "lx-inspect"), { "aria-hidden": "true" });
  peek.hidden = true;

  const hud = attrs(el("div", "lx lx-hud", top, stack, dock, mine, tools, ticker, log, peek, banners, toasts, announce), { hidden: true });
  root.append(hud);
  sounds(hud, deps.sound);

  let state: HudState | null = null;
  let bannerTimer = 0, tickerTimer = 0, inspected: CardFace | null = null, cover: HTMLDialogElement | null = null, over: HTMLDialogElement | null = null, side: HTMLDialogElement | null = null, broken: HTMLDialogElement | null = null;

  hud.addEventListener("keydown", (e) => {
    if ((e.key === "Enter" || e.key === " ") && (e.target as Element).closest("button, input")) e.stopPropagation();
    if (e.key === "Escape" && closeSmall()) e.stopPropagation();
  });
  hud.addEventListener("click", (e) => { if (e.detail > 0) (e.target as Element).closest<HTMLElement>("button")?.blur(); });
  const keys = (e: KeyboardEvent) => {
    if (!hud.isConnected) return removeEventListener("keydown", keys);
    if (hud.hidden || e.ctrlKey || e.metaKey || e.altKey || (e.target as Element).closest?.("input, dialog")) return;
    if (e.key === "l" || e.key === "L") setLog(!logOpen);
  };
  addEventListener("keydown", keys);
  const outside = (e: PointerEvent) => {
    if (!hud.isConnected) return removeEventListener("pointerdown", outside);
    if (!wheel.hidden && !mine.contains(e.target as Node)) setWheel(false);
  };
  addEventListener("pointerdown", outside);

  function closeSmall() {
    if (!wheel.hidden) { setWheel(false); emoteButton.focus(); return true; }
    if (logOpen) { setLog(false); logButton.focus(); return true; }
    return false;
  }
  function setWheel(open: boolean) {
    wheel.hidden = !open;
    emoteButton.setAttribute("aria-expanded", String(open));
    if (open && byKeyboard()) wheel.querySelector("button")!.focus();
  }
  function setLog(open: boolean) {
    logOpen = open;
    log.hidden = !open;
    logButton.setAttribute("aria-expanded", String(open));
    if (open) { unread.hidden = true; ticker.classList.remove("on"); logList.scrollTop = logList.scrollHeight; }
  }

  function openMenu() {
    const sheet = modal(hud, "lx-pause", "Match menu");
    sounds(sheet, deps.sound);
    const go = (text: string, name: IconName, run: () => void, cls = "") => button("item " + cls, () => { sheet.close(); run(); }, icon(name), el("span", "", text));
    const s = state;
    sheet.append(el("div", "box lx-glass", el("h2", "", "Paused"),
      go("Back to the table", "play", () => {}),
      go("Match log", "log", () => setLog(true)),
      go("Main menu and settings", "gear", () => on.menu()),
      toggle("Automatic pass", s?.autoPass ?? false, (v) => on.autoPass(v), "Skips stops where you can do nothing"),
      s?.canConcede ? go("Concede", "flag", () => ask(hud, deps, s.series ? "Concede this game?" : "Concede this match?", s.series ? "Your opponent wins this game. The match goes on unless this decides it." : "Your opponents win and the match ends now.", "Concede", () => on.concede(), true), "danger") : null));
    sheet.showModal();
  }

  function paintStack(items: StackItem[]) {
    const seen = new Set(items.map((i) => i.key));
    waits.clear();
    for (const i of items) waits.set(i.key, i);
    for (const [key, node] of entries) {
      if (seen.has(key)) continue;
      entries.delete(key);
      node.classList.add("leaving");
      node.inert = true;
      setTimeout(() => node.remove(), still() ? 0 : 320);
    }
    items.forEach((item, i) => {
      let node = entries.get(item.key);
      if (!node) {
        const art = el("span", "art", item.face ? picture(deps.portrait, item.face, 120) : icon(item.kind));
        const b = button("entry", () => {
          const it = waits.get(item.key) ?? item;
          if (it.face) showDetail(hud, deps, it.face, { notes: [...(it.text ? ["This ability: " + it.text] : []), it.controller + " controls this", ...(it.targets.length ? ["Targets " + it.targets.join(", ")] : [])], unread: () => it.unread ?? [] });
        }, art, el("span", "text", el("small", "", icon(item.kind), el("span")), el("b"), el("span", "say"), el("span", "to")));
        node = el("li", item.mine ? "mine" : "theirs", b);
        node.style.setProperty("--hue", hue(item.face?.colors ?? []));
        const enter = () => on.stackHover(item.key), leave = () => on.stackHover(null);
        b.addEventListener("pointerenter", enter);
        b.addEventListener("pointerleave", leave);
        b.addEventListener("focus", enter);
        b.addEventListener("blur", leave);
        entries.set(item.key, node);
      }
      node.style.setProperty("--i", String(i));
      node.classList.toggle("next", i === 0);
      const [small, title, say, to] = node.querySelector(".text")!.children as unknown as HTMLElement[];
      title.textContent = item.title;
      say.replaceChildren(rich(item.text ?? "", deps.manaGlyph, 13));
      say.hidden = !item.text;
      say.title = item.text ?? "";
      small.lastElementChild!.textContent = (i === 0 ? "Next · " : "") + item.controller;
      to.textContent = item.targets.length ? item.targets.join(", ") : "";
      to.hidden = !item.targets.length;
      if (stackList.children[i] !== node) stackList.insertBefore(node, stackList.children[i] ?? null);
    });
    stack.hidden = !items.length && !stackList.children.length;
    stack.classList.toggle("empty", !items.length);
    stack.firstElementChild!.textContent = items.length > 1 ? "Stack · " + items.length : "Stack";
  }

  function paintLog(rows: HudState["log"]) {
    const have = logList.childElementCount ? Number((logList.lastElementChild as HTMLElement).dataset.id) : -1;
    if (rows.length && have >= 0 && !rows.some((r) => r.id === have)) logList.replaceChildren();
    const from = logList.childElementCount ? have : -1;
    const near = logList.scrollHeight - logList.scrollTop - logList.clientHeight < 40;
    for (const r of rows) if (r.id > from || !logList.childElementCount) {
      const li = el("li", r.tone, rich(r.text, deps.manaGlyph, 14));
      li.dataset.id = String(r.id);
      logList.append(li);
    }
    while (logList.childElementCount > 400) logList.firstElementChild!.remove();
    if (near) logList.scrollTop = logList.scrollHeight;
    const last = rows.at(-1);
    if (!last || last.id === lastLog) return;
    lastLog = last.id;
    if (logOpen) return;
    unread.hidden = false;
    ticker.replaceChildren(rich(last.text, deps.manaGlyph, 13));
    ticker.classList.add("on");
    clearTimeout(tickerTimer);
    tickerTimer = window.setTimeout(() => ticker.classList.remove("on"), 4200);
  }

  function update(next: HudState) {
    const before = state;
    state = next;
    hud.classList.toggle("spectating", next.spectating);
    hud.classList.toggle("handless", !next.hands);
    const me = next.seats.find((s) => s.mine) ?? (next.spectating ? next.seats[0] : undefined);
    for (const [id, p] of plates) if (!next.seats.some((s) => s.id === id)) { p.element.remove(); plates.delete(id); }
    const foes = next.seats.filter((s) => s !== me);
    for (const s of next.seats) {
      let p = plates.get(s.id);
      if (!p) { p = new Plate(s, deps, on); plates.set(s.id, p); }
      p.update(s);
      const home = s === me ? mine : top;
      p.element.classList.toggle("mine", s === me);
      p.element.classList.toggle("theirs", s !== me);
      if (p.element.parentElement !== home) if (s === me) mine.prepend(p.element); else top.append(p.element);
    }
    foes.forEach((s, i) => { const node = plates.get(s.id)!.element; if (top.children[i] !== node) top.insertBefore(node, top.children[i] ?? null); });
    top.dataset.count = String(foes.length);
    hud.classList.toggle("crowd", foes.length > 1);
    emoteButton.hidden = next.spectating;

    turn.textContent = next.turn > 0 ? "Turn " + next.turn : "Before turn 1";
    now.textContent = stepName(next.step);
    sky.hidden = !next.dayNight;
    if (next.dayNight && before?.dayNight !== next.dayNight)
      sky.replaceChildren(icon(next.dayNight === "DAY" ? "sun" : "moon"), next.dayNight === "DAY" ? "Day" : "Night");
    phases.classList.toggle("mine", next.mine);
    const at = phaseIndex(next.step);
    beats.forEach(({ li, pips }, i) => {
      li.classList.toggle("lit", i === at);
      li.classList.toggle("past", at >= 0 && i < at);
      const step = PHASES[i].steps.indexOf(next.step === "FIRST_STRIKE_DAMAGE" ? "COMBAT_DAMAGE" : next.step);
      [...(pips?.children ?? [])].forEach((p, k) => p.classList.toggle("on", i === at && k <= step));
    });
    if (before && (before.turn !== next.turn || before.step !== next.step))
      announce.textContent = `${next.mine ? "Your turn" : next.seats.find((s) => s.active)?.name ?? "Turn " + next.turn}: ${stepName(next.step)}`;

    paintStack(next.stack);
    paintLog(next.log);
    waiting.hidden = !!current || !next.status;
    waiting.lastElementChild!.textContent = next.status;
    waiting.classList.toggle("paused", next.paused);
    pauseButton.hidden = !next.spectating;
    if (before?.paused !== next.paused) {
      pauseButton.replaceChildren(icon(next.paused ? "play" : "pause"));
      attrs(pauseButton, { "aria-label": next.paused ? "Play" : "Pause", title: next.paused ? "Play" : "Pause" });
    }
    autoButton.hidden = next.spectating;
    autoButton.setAttribute("aria-pressed", String(next.autoPass));
  }

  function setDecision(d: Decision | null) {
    const had = !!current?.element.contains(document.activeElement);
    if (current && current !== d) current.element.remove();
    current = d;
    hud.classList.toggle("wide", d?.layout === "wide");
    waiting.hidden = !!d || !state?.status;
    if (!d) return;
    if (d.layout === "wide") hud.append(d.element);
    else slot.replaceChildren(d.element);
    // Take focus only from someone who works in the panel already, or nowhere at all with keys.
    const idle = !document.activeElement || document.activeElement === document.body;
    if (!document.querySelector("dialog[open]") && (had || (byKeyboard() && idle)))
      d.element.querySelector<HTMLElement>(d.layout === "wide" ? "h2" : ".lx-primary:not(:disabled), h2")?.focus({ preventScroll: true });
  }

  function inspect(face: CardFace | null, anchor?: { x: number; y: number }, notes: string[] = [], unread: string[] = []) {
    if (!face) { inspected = null; peek.hidden = true; return; }
    if (inspected !== face) {
      inspected = face;
      const known = keywordsOf(face).slice(0, 4).map((id) => el("p", "", el("b", "", KEYWORDS[id][0]), " " + KEYWORDS[id][1]));
      const side = [...known, ...notes.slice(0, 5).map((n) => el("p", "note", rich(n, deps.manaGlyph, 13))), ...unread.map((line) => el("p", "note unread", line))];
      peek.replaceChildren(picture(deps.portrait, face, 300), ...(side.length ? [el("div", "side lx-glass", ...side)] : []));
    }
    peek.hidden = false;
    const at = anchor ?? { x: innerWidth / 2, y: innerHeight / 2 }, w = peek.offsetWidth, h = peek.offsetHeight, gap = 28, pad = 10;
    const right = at.x + gap + w + pad <= innerWidth, left = at.x - gap - w >= pad;
    const x = right ? at.x + gap : left ? at.x - gap - w : Math.max(pad, Math.min(innerWidth - w - pad, at.x - w / 2));
    // Without room beside the pointer the card goes above or below it, never under it.
    const y = right || left ? at.y - h / 2 : at.y > innerHeight / 2 ? at.y - gap - h : at.y + gap;
    peek.classList.toggle("flip", !right && left);
    peek.style.translate = `${Math.round(x)}px ${Math.round(Math.max(pad, Math.min(innerHeight - h - pad, y)))}px`;
  }

  return {
    show() { hud.hidden = false; },
    hide() {
      hud.hidden = true;
      inspect(null);
      setLog(false);
      setWheel(false);
      for (const d of hud.querySelectorAll("dialog")) dismiss(d);
      // A closed sheet gives the focus back to the button that opened it. Firefox keeps it there although
      // the table is hidden, and Space would press that button in the next game.
      if (hud.contains(document.activeElement)) (document.activeElement as HTMLElement).blur();
    },
    update,
    decision: setDecision,
    banner(title, subtitle, tone) {
      clearTimeout(bannerTimer);
      const card = el("div", "card " + tone, el("i", "streak"), el("b", "", title), subtitle && el("span", "", subtitle), el("i", "streak"));
      banners.replaceChildren(card);
      bannerTimer = window.setTimeout(() => card.remove(), 1700);
    },
    toast(text, tone = "info") {
      const node = el("p", "lx-glass " + tone, icon(tone === "error" ? "warning" : "lens"), el("span", "", text));
      toasts.append(node);
      while (toasts.childElementCount > 3) toasts.firstElementChild!.remove();
      if (tone === "error") deps.sound.sfx("ui.error");
      setTimeout(() => { node.classList.add("leaving"); setTimeout(() => node.remove(), 300); }, Math.max(2600, text.length * 65));
    },
    inspect,
    detail(face, notes, unread = []) { inspect(null); showDetail(hud, deps, face, { notes, unread: () => unread }); },
    zone(title, faces, captions, unread, plays) { inspect(null); showZone(hud, deps, title, faces, captions, unread, plays); },
    handoff(name) {
      dismiss(cover);
      cover = null;
      if (name === null) return;
      inspect(null);
      cover = modal(hud, "lx-handoff", "Pass the device to " + name);
      cover.dataset.sticky = "true";
      const sheet = cover;
      sounds(sheet, deps.sound);
      const ready = button("lx-primary", () => { dismiss(sheet); if (cover === sheet) cover = null; on.reveal(); }, el("b", "", "Show my cards"), el("small", "", "Only " + name + " should be looking"));
      sheet.append(el("div", "box", el("span", "seal", icon("lens")), el("p", "", "Pass the device to"), el("h2", "", name), ready));
      sheet.showModal();
    },
    trouble(what) {
      dismiss(broken);
      broken = null;
      if (!what) return;
      inspect(null);
      broken = modal(hud, "lx-ask", "The rules engine did not answer");
      broken.dataset.sticky = "true";
      const sheet = broken;
      sounds(sheet, deps.sound);
      const close = (run: () => void) => () => { dismiss(sheet); if (broken === sheet) broken = null; run(); };
      sheet.append(el("div", "box lx-glass", el("h2", "", "The rules engine did not answer"), el("p", "prose", what.reason),
        el("div", "row", button("lx-button", close(what.leave), "Back to menu"), what.retry && button("lx-button", close(what.retry), "Try again"))));
      sheet.showModal();
    },
    gameOver(result) {
      dismiss(over);
      over = null;
      if (!result) return;
      inspect(null);
      over = modal(hud, "lx-over " + (result.won === null ? "drawn" : result.won ? "won" : "lost"), result.title);
      over.dataset.sticky = "true";
      const sheet = over;
      sounds(sheet, deps.sound);
      const leave = (run: () => void) => () => { dismiss(sheet); if (over === sheet) over = null; run(); };
      const hash = el("p", "hash", "Match record ", el("code", "", result.hash));
      hash.title = "Two players with the same record saw exactly the same game.";
      sheet.append(el("i", "rays"), el("div", "box",
        el("span", "seal", icon(result.won ? "trophy" : result.won === null ? "table" : "moon")),
        el("h2", "", result.title), result.match && el("p", "score", result.match.score), el("p", "prose", result.reason),
        el("dl", "figures", ...([["Turns", String(result.turns)], ...result.stats] as [string, string][]).map(([k, v]) => el("div", "", el("dd", "", v), el("dt", "", k)))),
        el("div", "row", button("lx-primary", leave(() => on.rematch()), el("b", "", result.match?.goesOn ? "Next game" : "Play again")), button("lx-button", () => on.saveReplay(), "Save replay"), button("lx-button", leave(() => on.leave()), result.match?.goesOn ? "Leave the match" : "Main menu")),
        hash));
      sheet.showModal();
    },
    sideboard(request) {
      dismiss(side);
      side = null;
      if (!request) return;
      inspect(null);
      side = showSideboard(hud, deps, request);
    },
    anchor(player) {
      const r = plates.get(player)?.face.getBoundingClientRect();
      return r && r.width ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : { x: innerWidth / 2, y: innerHeight / 2 };
    },
    insets() {
      const zero = { top: 0, right: 0, bottom: 0, left: 0 };
      if (!current || current.layout === "wide" || hud.hidden) return zero;
      const r = current.element.getBoundingClientRect();
      if (!r.width) return zero;
      // On a narrow screen the panel spans the bottom, otherwise it takes a corner on the right.
      return r.width > innerWidth * 0.7 ? { ...zero, bottom: Math.round(innerHeight - r.top) } : { ...zero, right: Math.round(innerWidth - r.left) };
    },
  };
}
