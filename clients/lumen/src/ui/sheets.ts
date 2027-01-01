// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Modal sheets that the menus and the HUD share: one card in detail, a zone, a question.
import type { CardFace, CardStyle } from "../contracts";
import type { UiDeps } from "./contract";
import { attrs, button, divider, el, iconButton, modal, picture, plural, rich, sounds, tilt, toggle, words } from "./dom";
import { KEYWORDS, keywordsOf } from "./words";

const STYLES: { value: CardStyle; text: string }[] = [
  { value: "standard", text: "Classic" }, { value: "borderless", text: "Borderless" }, { value: "comic", text: "Comic" },
  { value: "glass", text: "Stained glass" }, { value: "retro", text: "Retro" },
];

export interface DetailOptions {
  notes?: string[];
  /** What the engine cannot do yet for a card on this sheet, one line each. */
  unread?(face: CardFace): string[] | Promise<string[]>;
  /** Offers the five treatments and foil. */
  customize?(style: CardStyle, foil: boolean): void;
  /** Steps to the previous or next card of a list. */
  browse?(by: number): CardFace | null;
  onclose?(): void;
}

/** Starts at the heading, so a tall sheet is read from the top. */
function open(sheet: HTMLDialogElement) {
  sheet.showModal();
  const heading = sheet.querySelector("h2");
  if (heading) heading.tabIndex = -1;
  heading?.focus({ preventScroll: true });
  sheet.scrollTop = 0;
}

/** Text of a card with symbols, one paragraph per line. */
export function rules(face: CardFace, deps: Pick<UiDeps, "manaGlyph">) {
  return el("div", "prose rules", ...face.text.split("\n").filter(Boolean).map((line) => el("p", "", rich(line, deps.manaGlyph, 17))));
}

export function showDetail(host: HTMLElement, deps: UiDeps, first: CardFace, options: DetailOptions = {}) {
  const sheet = modal(host, "lx-detail", first.name, options.onclose);
  sounds(sheet, deps.sound);
  const body = el("div", "layout");
  const close = iconButton("close", "Close", () => sheet.close(), "close");
  close.dataset.sfx = "back";
  sheet.append(body, close);
  const step = (by: number) => { const next = options.browse?.(by); if (next) paint(next); };
  if (options.browse) {
    sheet.append(iconButton("left", "Previous card", () => step(-1), "prev"), iconButton("right", "Next card", () => step(1), "next"));
    sheet.addEventListener("keydown", (e) => {
      if ((e.target as Element).closest("[role=radiogroup], input")) return;
      if (e.key === "ArrowLeft") step(-1);
      if (e.key === "ArrowRight") step(1);
    });
  }
  function paint(face: CardFace) {
    sheet.setAttribute("aria-label", face.name);
    const stage = el("div", "stage");
    const show = (f: CardFace) => stage.replaceChildren(tilt(picture(deps.portrait, f, 420, "big"), 14));
    show(face);
    const known = keywordsOf(face).map((id) => KEYWORDS[id]);
    const info: HTMLElement = el("div", "info lx-glass",
      el("div", "names", el("h2", "", face.name), face.cost && el("span", "cost", rich(face.cost, deps.manaGlyph, 26))),
      el("p", "typeline", el("span", "", face.typeLine), el("span", "rarity " + face.rarity, words(face.rarity))),
      divider(), face.text ? rules(face, deps) : null);
    if (face.flavor) info.append(el("p", "flavor", face.flavor));
    if (face.power !== null && face.toughness !== null) {
      const changed = (face.basePower ?? face.power) !== face.power || (face.baseToughness ?? face.toughness) !== face.toughness;
      info.append(el("p", "stats", el("b", "", face.power + " / " + face.toughness), changed && el("span", "", "Printed as " + face.basePower + " / " + face.baseToughness)));
    }
    if (known.length) info.append(el("dl", "glossary", ...known.flatMap(([name, help]) => [el("dt", "", name), el("dd", "", help)])));
    if (options.notes?.length) info.append(divider("Right now"), el("ul", "notes", ...options.notes.map((n) => el("li", "", rich(n, deps.manaGlyph, 15)))));
    const above = info.lastElementChild!;
    const warn = (lines: string[]) => { if (lines.length) above.after(divider("Not fully read"), el("ul", "notes unread", ...lines.map((line) => el("li", "", line)))); };
    const unread = options.unread?.(face) ?? [];
    if (Array.isArray(unread)) warn(unread);
    else unread.then(warn, () => {});
    if (options.customize) {
      let { style, foil } = face;
      const list = attrs(el("div", "treatments"), { role: "radiogroup", "aria-label": "Card treatment" });
      const buttons = STYLES.map((s, i) => {
        const b = button("treatment", () => { style = s.value; apply(); }, picture(deps.portrait, { ...face, style: s.value, foil: false }, 90), el("span", "", s.text));
        b.setAttribute("role", "radio");
        b.addEventListener("keydown", (e) => {
          const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
          if (!by) return;
          const next = buttons[(i + by + STYLES.length) % STYLES.length];
          next.focus();
          next.click();
        });
        list.append(b);
        return b;
      });
      const mark = () => buttons.forEach((b, i) => { b.setAttribute("aria-checked", String(STYLES[i].value === style)); b.tabIndex = STYLES[i].value === style ? 0 : -1; });
      const apply = () => { mark(); show({ ...face, style, foil }); options.customize!(style, foil); };
      mark();
      info.append(divider("Treatment"), list, toggle("Foil finish", foil, (on) => { foil = on; apply(); }));
    }
    body.replaceChildren(stage, info);
  }
  paint(first);
  open(sheet);
  return sheet;
}

export function showZone(host: HTMLElement, deps: UiDeps, title: string, faces: CardFace[], captions: string[] = [], unread: string[][] = [], plays: ((() => void) | null)[] = []) {
  const sheet = modal(host, "lx-zone", title);
  sounds(sheet, deps.sound);
  const grid = el("div", "grid");
  faces.forEach((face, i) => {
    const play = plays[i], caption = play ? "Can be played" : captions[i];
    const read = () => {
      let at = i;
      showDetail(host, deps, face, { browse: (by) => faces[(at = (at + by + faces.length) % faces.length)], unread: () => unread[at] ?? [] });
    };
    const b = button("lx-pickcard" + (play ? " playable" : ""), play ? () => { sheet.close(); play(); } : read, picture(deps.portrait, face, 210), caption && el("small", "caption", caption));
    if (play) b.addEventListener("contextmenu", (e) => { e.preventDefault(); read(); });
    b.setAttribute("aria-label", [face.name, caption].filter(Boolean).join(", "));
    b.style.setProperty("--i", String(Math.min(i, 16)));
    grid.append(tilt(b, 8));
  });
  if (!faces.length) grid.append(el("p", "empty", "No cards here yet."));
  const close = iconButton("close", "Close", () => sheet.close(), "close");
  close.dataset.sfx = "back";
  sheet.append(el("div", "layout", el("header", "", el("h2", "", title), el("p", "lx-hint", plural(faces.length, "card") + (plays.some(Boolean) ? ". Click a glowing card to play it, right click to read it." : ""))), divider(), grid), close);
  open(sheet);
  return sheet;
}

export function ask(host: HTMLElement, deps: UiDeps, title: string, text: string, yes: string, run: () => void, danger = false) {
  const sheet = modal(host, "lx-ask", title);
  sounds(sheet, deps.sound);
  const no = button("lx-button", () => sheet.close(), "Go back");
  no.dataset.sfx = "back";
  sheet.append(el("div", "box lx-glass", el("h2", "", title), el("p", "prose", text),
    el("div", "row", no, button("lx-button" + (danger ? " danger" : ""), () => { sheet.close(); run(); }, yes))));
  sheet.showModal();
}
