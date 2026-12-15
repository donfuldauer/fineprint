// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardView, Integer, View } from "@fineprint/wasm";

export type Child = Node | string | undefined | false | null;

// All dynamic labels, including imported data, are rendered as text nodes.
export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  cls = "",
  ...children: Child[]
) {
  const node = document.createElement(tag);
  node.className = cls;
  for (const child of children) if (child) node.append(child);
  return node;
}

export function button(text: string, onclick: () => void, cls = "") {
  const node = el("button", cls, text);
  node.type = "button";
  node.onclick = onclick;
  return node;
}

export function field(title: string, control: HTMLElement) {
  return el("label", "field", el("span", "", title), control);
}

export function select(labels: string[], index = 0) {
  const input = el("select");
  labels.forEach((text, i) => input.add(new Option(text, String(i))));
  input.selectedIndex = index;
  return input;
}

export function title(text: unknown) {
  return String(text)
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/[_.-]/g, " ")
    .toLowerCase()
    .replace(/\b\w/g, (s) => s.toUpperCase());
}

export const player = (id: Integer) => "PLAYER_" + id;
export const seat = (id: string | Integer) =>
  "Player " + String(id).replace(/^PLAYER_/, "");
export const name = (card: CardView) =>
  title(
    (
      card.evaluatedCharacteristics?.name ||
      card.cardDefId ||
      "Face down"
    ).replace(/^(test|demo)\./, ""),
  );
export function visible(view: View): CardView[] {
  const z = view.zones;
  return [
    ...z.battlefield,
    ...z.stack,
    ...z.command,
    ...z.exile,
    ...Object.values(z.graveyards).flat(),
    ...Object.values(z.hands)
      .flat()
      .filter((card): card is CardView => "objectId" in card),
  ];
}
