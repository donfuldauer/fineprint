// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The frame that every choice shares: heading, body, primary action, selection state and
// the bridge to the table. choices.ts fills it for each kind of choice.
import type { Answer, Integer, PendingChoice, Target } from "@fineprint/wasm";
import type { CardFace, Halo } from "../contracts";
import type { Decision, DecisionContext, Pick } from "./contract";
import { artwork, attrs, button, byKeyboard, el, iconButton, picture, rich, sounds, type Child } from "./dom";
import { icon } from "./icons";
import { verdictText } from "./reasons";

export type Link = { from: string; to: string; style: "target" | "attack" | "block" };
/** `onTable` is optional: without it, lists of objects always open as a sheet of cards. */
export type Context = DecisionContext & { onTable?(id: string): boolean };

export const objectKey = (id: Integer) => "OBJ_" + id;
export const playerKey = (id: Integer) => "PLAYER_" + id;
export const targetKey = (t: Target) => ("object" in t ? objectKey(t.object) : playerKey(t.player));
export const pickKey = (p: Pick) => ("object" in p ? p.object : p.player);

export interface Primary { text: string; hint?: string; ready: boolean }

/** Ordered selection with a lower and an upper bound. */
export class Selection<T> {
  readonly chosen: number[] = [];
  constructor(readonly items: T[], readonly min: Integer, readonly max: Integer) {}
  toggle(i: number): "added" | "removed" | "full" {
    const at = this.chosen.indexOf(i);
    if (at >= 0) { this.chosen.splice(at, 1); return "removed"; }
    if (BigInt(this.max) === 1n) this.chosen.length = 0;
    else if (this.chosen.length >= this.max) return "full";
    if (this.max <= 0) return "full";
    this.chosen.push(i);
    return "added";
  }
  order(i: number) { return this.chosen.indexOf(i) + 1; }
  get values() { return this.chosen.map((i) => this.items[i]); }
  get complete() { return this.chosen.length >= this.min && this.chosen.length <= this.max; }
  get missing() { return BigInt(this.min) - BigInt(this.chosen.length); }
}

export function range(min: Integer, max: Integer, noun = "") {
  const tail = noun && " " + noun + (BigInt(max) === 1n ? "" : "s");
  if (BigInt(min) === BigInt(max)) return "Choose " + min + tail;
  if (BigInt(min) === 0n) return "Choose up to " + max + tail;
  return "Choose " + min + " to " + max + tail;
}

export interface OptionSpec {
  key?: string;
  label: string;
  node?: Child;
  sub?: Child;
  face?: CardFace | null;
  icon?: Node;
  end?: Child;
  press(): void;
  /** Leaves out aria-pressed for options that act at once. */
  instant?: boolean;
}

export class Panel implements Decision {
  readonly element: HTMLElement;
  readonly kind: PendingChoice["choiceType"];
  readonly sheet = el("div", "sheet");
  readonly head = el("header", "head");
  readonly title: HTMLHeadingElement;
  readonly body = el("div", "body");
  readonly extras = el("div", "extras");
  readonly foot = el("div", "foot");
  readonly primary: HTMLButtonElement;
  onPick: (key: string) => boolean = () => false;
  readHalos: () => Iterable<[string, Halo]> = () => [];
  readBadges: () => Iterable<[string, number]> = () => [];
  readLinks: () => Link[] = () => [];
  private readonly listeners = new Set<() => void>();
  private readonly updates: (() => void)[] = [];
  private readonly alert = el("p", "alert");
  private readonly live = el("p", "lx-sr");
  private state: () => Primary = () => ({ text: "", ready: false });
  private run?: () => void;
  private pointed: string | null = null;
  private busy = false;
  private gone = false;
  private folder?: HTMLButtonElement;
  private legalToken = 0;

  constructor(readonly q: PendingChoice, readonly ctx: Context, readonly layout: "dock" | "wide", title: string) {
    this.kind = q.choiceType;
    this.title = el("h2", "", title);
    this.title.tabIndex = -1;
    this.title.id = "lx-choice-" + String(q.requestId).replace(/\W/g, "");
    this.element = attrs(el("section", "lx lx-decision " + layout), {
      role: layout === "wide" ? "dialog" : "group", "aria-labelledby": this.title.id, "data-kind": q.choiceType,
    });
    this.primary = button("lx-primary", () => this.confirm(), el("b"), el("small"));
    this.primary.dataset.role = "primary";
    this.alert.setAttribute("role", "alert");
    this.live.setAttribute("aria-live", "polite");
    this.head.append(this.title);
    this.sheet.append(this.head, this.body, this.alert, this.extras);
    this.foot.append(this.primary);
    if (layout === "dock") this.sheet.classList.add("lx-glass");
    else {
      this.head.append(this.peekButton());
      this.foot.prepend(this.extras);
    }
    this.element.append(this.sheet, this.foot, this.live);
    if (ctx.cancel) this.extra("Take back", ctx.cancel, "back");
    sounds(this.element, ctx.sound);
    // A focused control answers its own keys. Anything else bubbles up to the game.
    this.element.addEventListener("keydown", (e) => {
      const t = e.target as HTMLElement;
      if ((e.key === "Enter" || e.key === " ") && t.closest("button, input")) e.stopPropagation();
    });
    // After a mouse click Space should confirm, not press the same option again.
    this.element.addEventListener("click", (e) => {
      const b = (e.target as Element).closest("button");
      if (b && e.detail > 0) b.blur();
    });
  }

  /* ---- Decision */
  pick(what: Pick) { return !this.gone && this.onPick(pickKey(what)); }
  halos() {
    const map = new Map<string, Halo>();
    if (this.q.reason.source !== null) map.set(objectKey(this.q.reason.source), "source");
    for (const [k, v] of this.readHalos()) map.set(k, v);
    if (this.pointed && map.has(this.pointed) && map.get(this.pointed) !== "selected") map.set(this.pointed, "source");
    return map;
  }
  badges() { return new Map(this.readBadges()); }
  links() { return this.readLinks(); }
  confirm() {
    if (this.gone || !this.run || !this.state().ready) return false;
    this.run();
    return true;
  }
  onChange(fn: () => void) { this.listeners.add(fn); }
  dispose() {
    this.gone = true;
    this.listeners.clear();
    this.element.remove();
  }

  /* ---- building */
  /** Runs now and after every change. */
  watch(fn: () => void) { this.updates.push(fn); fn(); }
  changed() {
    this.alert.textContent = "";
    for (const fn of this.updates) fn();
    this.tell();
  }
  private tell() { for (const fn of this.listeners) fn(); }
  say(text: string) { this.live.textContent = text; }
  fail(text: string) {
    this.alert.textContent = text;
    this.ctx.sound.sfx("ui.error");
    this.foot.classList.remove("nudge");
    void this.foot.offsetWidth;
    this.foot.classList.add("nudge");
  }
  send(answer: Answer) {
    if (this.busy || this.gone) return;
    this.busy = true;
    // A refused answer leaves this panel in place, so it must become usable again.
    setTimeout(() => { this.busy = false; }, 900);
    this.ctx.send(answer);
  }
  /** The main button. `state` says what it reads and whether it can be pressed. */
  main(state: () => Primary, run: () => void) {
    this.state = state;
    this.run = run;
    const [text, hint] = this.primary.children as unknown as HTMLElement[];
    this.watch(() => {
      const s = state();
      text.textContent = s.text;
      hint.textContent = s.hint ?? "";
      hint.hidden = !s.hint;
      this.primary.disabled = !s.ready;
    });
  }
  noMain() { this.foot.remove(); }
  note(text: string, cls = "lx-hint") {
    const p = el("p", cls, rich(text, this.ctx.manaGlyph, 15));
    this.body.append(p);
    return p;
  }
  extra(text: string, run: () => void, sfx = "") {
    const b = button("lx-button", run, text);
    if (sfx) b.dataset.sfx = sfx;
    this.extras.append(b);
    return b;
  }
  /** Names for a list of objects or players. Twins get a number so they stay distinct. */
  names(keys: string[]): Map<string, string> {
    const unique = [...new Set(keys)], total = new Map<string, number>(), seen = new Map<string, number>();
    for (const k of unique) { const n = this.ctx.label(k); total.set(n, (total.get(n) ?? 0) + 1); }
    return new Map(unique.map((k) => {
      const n = this.ctx.label(k), at = (seen.get(n) ?? 0) + 1;
      seen.set(n, at);
      return [k, total.get(n)! > 1 ? n + " · " + at : n];
    }));
  }
  private point(node: HTMLElement, key?: string) {
    if (!key) return;
    const on = () => { this.pointed = key; this.tell(); };
    const off = () => { if (this.pointed === key) { this.pointed = null; this.tell(); } };
    node.addEventListener("pointerenter", on);
    node.addEventListener("pointerleave", off);
    node.addEventListener("focus", on);
    node.addEventListener("blur", off);
  }
  /** The picture of a card, or the portrait of a player. */
  thumb(key: string | undefined, face?: CardFace | null) {
    if (face) return el("span", "thumb", picture(this.ctx.portrait, face, 90));
    const url = key?.startsWith("PLAYER") && this.ctx.avatar?.(key);
    return url ? el("span", "thumb", artwork(url, "avatar")) : null;
  }
  /** A row for docked lists. */
  row(o: OptionSpec) {
    const face = o.face === undefined && o.key ? this.ctx.face(o.key) : o.face;
    const lead = this.thumb(o.key, face) ?? (o.icon ? el("span", "thumb glyph", o.icon) : null);
    const b = button("lx-option", o.press, lead,
      el("span", "text", el("b", "", o.node ?? o.label), o.sub && el("small", "", o.sub)), o.end && el("span", "end", o.end), el("i", "mark"));
    if (!o.instant) b.setAttribute("aria-pressed", "false");
    this.point(b, o.key);
    return b;
  }
  /** A large card for sheets. */
  card(o: OptionSpec, width = 230) {
    const face = o.face === undefined && o.key ? this.ctx.face(o.key) : o.face ?? null;
    const b = button("lx-pickcard", o.press, picture(this.ctx.portrait, face, width), el("i", "mark"), el("span", "name", o.label), o.sub && el("small", "", o.sub));
    if (!o.instant) b.setAttribute("aria-pressed", "false");
    this.point(b, o.key);
    return b;
  }
  mark(node: HTMLElement, order: number, numbered: boolean) {
    node.setAttribute("aria-pressed", String(order > 0));
    const mark = node.querySelector<HTMLElement>(".mark")!;
    mark.replaceChildren(order > 0 ? (numbered ? String(order) : icon("check")) : "");
    if (order > 0 && numbered) mark.setAttribute("aria-label", "number " + order);
  }
  list(label: string, cls = "list") {
    const box = attrs(el("div", cls), { role: "group", "aria-label": label });
    this.body.append(box);
    return box;
  }
  /** Lets the player put a long list away while they use the table. */
  foldable(rows: number) {
    const compact = matchMedia("(max-height: 480px), (max-width: 600px)").matches;
    const b = iconButton("down", "Show or hide the list", () => set(!this.sheet.classList.contains("folded")), "small");
    const set = (folded: boolean) => {
      this.sheet.classList.toggle("folded", folded);
      b.setAttribute("aria-expanded", String(!folded));
    };
    this.folder?.remove();
    this.folder = b;
    this.head.append(b);
    set(rows > 0 && (compact || rows > 5) && !byKeyboard());
  }
  private peekButton() {
    const b = button("lx-button peek", () => {
      const peeking = this.element.classList.toggle("peeking");
      b.lastChild!.textContent = peeking ? "Back to the choice" : "View table";
      b.setAttribute("aria-pressed", String(peeking));
    }, icon("eye"), el("span", "", "View table"));
    b.setAttribute("aria-pressed", "false");
    return b;
  }
  /** Asks the engine quietly and shows a hint while the draft breaks a rule. */
  check(answer: () => Answer, text: string) {
    const words = el("span"), warn = el("p", "warn", icon("warning"), words);
    warn.setAttribute("role", "status");
    warn.hidden = true;
    this.alert.before(warn);
    this.watch(() => {
      const token = ++this.legalToken;
      setTimeout(() => {
        if (token !== this.legalToken || this.gone) return;
        this.ctx.legal(answer()).then((v) => {
          if (token !== this.legalToken) return;
          // The engine's own reasons say more than the usual hint.
          words.textContent = v.failures.length ? verdictText(v) : text + (v.redacted ? " Something hidden also affects this." : "");
          warn.hidden = v.legal;
        }, () => {});
      }, 90);
    });
  }
}
