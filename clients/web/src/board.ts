// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardView, DemoStackEntry, Integer, View } from "@fineprint/wasm";
import type { Pack } from "./main";
import { card, manaDisplay } from "./card";
import { stackPanel } from "./stack";
import { el, name, player, seat, title } from "./ui";
import "./battlefield.css";

// Multi-type cards occupy one lane. Creatures face the combat line even
// when they also have a reserve type.
const lanes = [
  "creatures", "lands", "enchantments", "artifacts", "luminaries", "battles", "supports",
] as const;

function zone(c: CardView) {
  const types = c.evaluatedCharacteristics?.cardTypes.map((s) => s.toLowerCase());
  return lanes.find((lane) => types?.includes(lane === "luminaries" ? "luminary" : lane.slice(0, -1))) ?? "supports";
}

// Every relationship is resolved against this viewer's current battlefield and HUDs.
// Missing endpoints stay independent. A malformed cycle cannot hide cards or loop.
function layout(view: View, pack: Pack) {
  const field = view.zones.battlefield;
  const players = new Set(view.players.map((p) => p.playerId));
  const objects = new Map(field.map((c) => [c.objectId, c]));
  const hosts = new Map<string, string>();
  const children = new Map<string, string[]>();
  function link(child: string, host: string) {
    if (child === host || hosts.has(child) || !objects.has(child)) return;
    if (!objects.has(host) && !players.has(host)) return;
    hosts.set(child, host);
    if (!children.has(host)) children.set(host, []);
    children.get(host)!.push(child);
  }
  for (const c of field) {
    if (typeof c.attachedTo === "string") link(c.objectId, c.attachedTo);
  }
  for (const c of field) {
    if (Array.isArray(c.attachments))
      for (const child of c.attachments) link(child, c.objectId);
  }

  function label(id: string) {
    if (players.has(id)) return seat(id);
    const c = objects.get(id)!;
    if (c.status.faceDown) return "Face down";
    return String((c.cardDefId && pack.cards?.[c.cardDefId]?.name) || name(c));
  }

  // Flatten chains under their outer host so each card is one independent button.
  const roots = new Map<string, string>();
  const strips = new Map<string, CardView[]>();
  for (const c of field) {
    const path = new Set<string>();
    let root = c.objectId;
    while (!roots.has(root) && !path.has(root)) {
      path.add(root);
      const next = hosts.get(root);
      if (!next || !objects.has(next)) break;
      root = next;
    }
    root = roots.get(root) ?? root;
    for (const id of path) roots.set(id, root);
    if (c.objectId !== root) {
      if (!strips.has(root)) strips.set(root, []);
      strips.get(root)!.push(c);
    }
  }

  const nodes = new Map<string, HTMLElement>();
  function bind(node: HTMLElement, id: string) {
    nodes.set(id, node);
    const host = hosts.get(id);
    const related = [...(children.get(id) ?? [])];
    if (host) related.push(host);
    if (!related.length) return;
    function highlight(on: boolean) {
      for (const key of [id, ...related]) nodes.get(key)?.classList.toggle("linked", on);
    }
    node.addEventListener("pointerenter", () => highlight(true));
    node.addEventListener("pointerleave", () => highlight(false));
    node.addEventListener("focus", () => highlight(true));
    node.addEventListener("blur", () => highlight(false));
  }

  function tile(c: CardView, holder: string) {
    const host = hosts.get(c.objectId);
    const attached = children.get(c.objectId);
    const details: string[] = [];
    if (host) details.push("Attached to " + label(host));
    if (attached) details.push("Attachments · " + attached.map(label).join(", "));
    const node = card(c, pack, details);
    node.dataset.object = c.objectId;
    node.dataset.controller = c.controllerId;
    if (host) {
      node.dataset.host = host;
      if (players.has(host)) node.append(el("span", "host-seat", "On " + seat(host)));
    }
    if (holder !== c.controllerId) node.append(el("span", "host-seat", seat(c.controllerId)));
    bind(node, c.objectId);
    return node;
  }

  function group(c: CardView) {
    const host = tile(c, c.controllerId);
    const list = strips.get(c.objectId);
    if (!list) return host;
    const group = el("div", "attachment-group", host);
    for (const child of list) {
      const strip = tile(child, c.controllerId);
      strip.classList.add("attached");
      group.append(strip);
    }
    return group;
  }

  return (id: string, hud: HTMLElement) => {
    bind(hud, id);
    const auras = children.get(id);
    if (auras) hud.append(el("small", "hud-attachments", "Attached · " + auras.map(label).join(", ")));
    const permanents = field.filter((c) => c.controllerId === id && roots.get(c.objectId) === c.objectId);
    if (!permanents.length) return el("div", "empty battlefield", "Battlefield");
    const fieldNode = el("div", "cards battlefield");
    for (const kind of lanes) {
      const cards = permanents.filter((c) => zone(c) === kind);
      if (!cards.length) continue;
      const heading = kind === "supports" ? "Other" : title(kind);
      const section = el("section", "field-zone",
        el("h3", "", heading),
        el("div", "zone-cards", ...cards.map(group)),
      );
      section.dataset.zone = kind;
      section.setAttribute("aria-label", heading);
      fieldNode.append(section);
    }
    return fieldNode;
  };
}

/** Redraw the current viewer's table, including its public and private zones. */
export function board(
  view: View, pack: Pack, humans: Set<Integer>, format: string, entries: DemoStackEntry[],
): HTMLElement {
  const field = layout(view, pack);
  const { zones: z, turnInfo: t } = view;
  const board = el("section", "mat");
  const row = (cards: CardView[]) =>
    el("div", "cards", ...cards.map((c) => {
      const tile = card(c, pack);
      tile.dataset.object = c.objectId;
      return tile;
    }));
  const shelf = (text: string, cards: CardView[]) =>
    el(
      "details",
      "shelf",
      el("summary", "", text + " · " + cards.length),
      row(cards),
    );
  const players = [...view.players].sort(
    (a, b) =>
      Number(a.playerId === view.viewerId) -
      Number(b.playerId === view.viewerId),
  );
  if (players.length > 2) board.classList.add("multi");
  for (const p of players) {
    const id = p.playerId,
      mine = id === view.viewerId;
    const human = Array.from(humans).some((h) => player(h) === id);
    const hud = el(
      "div",
      "hud",
      el("strong", "life", String(p.life)),
      el(
        "div",
        "",
        el("strong", "", seat(id)),
        el("small", "", mine ? "Your seat" : human ? "Human" : "Bot"),
      ),
      el("div", "pile", "Hand " + p.handCount),
      el("div", "pile", "Library " + p.libraryCount),
      el("div", "pile", "Grave " + z.graveyards[id].length),
      manaDisplay(p),
      id === t.activePlayerId && el("span", "active", "Active"),
      !p.inGame && el("span", "active", "Out"),
    );
    hud.dataset.player = id;
    if (id === t.priorityPlayerId) hud.append(el("span", "active", "Priority"));
    const index = view.players.indexOf(p);
    if (format === "paired-teams")
      hud.append(el("span", "role", "Team " + (Math.floor(index / 2) + 1)));
    if (format === "raid-boss")
      hud.append(el("span", "role", index === 0 ? "Raid Boss" : "Coalition"));
    const companion = (p.designations as { companion?: string } | undefined)?.companion;
    if (companion)
      hud.append(el("span", "role", "Companion · " +
        (pack.cards?.[companion]?.name || title(companion))));
    for (const [key, value] of Object.entries(p.counters ?? {})) {
      if (value) hud.append(el("span", "pile", title(key) + " × " + value));
    }
    for (const [source, amount] of Object.entries(
      p.leaderDamageTaken ?? {},
    )) {
      if (amount > 0)
        hud.append(
          el("div", "pile", "Leader · " + title(source) + " · " + amount),
        );
    }
    const leaders = z.command.filter((c) => c.ownerId === id);
    if (leaders.length)
      hud.append(
        el(
          "small",
          "leaders",
          "Command · " + leaders.map(name).join(", "),
        ),
      );
    const battlefield = field(id, hud);
    const area = el(
      "section",
      "side" + (mine ? " mine" : ""),
      hud,
      battlefield,
    );
    area.dataset.seat = id;
    if (p === players.at(-1)) area.classList.add("near");
    if (id === t.activePlayerId) area.dataset.active = "true";
    if (id === t.priorityPlayerId) area.dataset.priority = "true";
    const hand = z.hands[id];
    if (mine) {
      const cards = hand.filter((h): h is CardView => "objectId" in h);
      const visible = el(
        "section",
        "hand",
        el("h3", "", "Your hand · " + cards.length),
        row(cards),
      );
      visible.dataset.hand = id;
      area.append(visible);
    } else {
      const known = hand
        .filter((c) => c.cardDefId)
        .map((c) => title(c.cardDefId));
      if (known.length)
        area.append(el("small", "", "Known in hand · " + known.join(", ")));
    }
    const lib = z.libraries[id];
    if (Array.isArray(lib.knownContents) && lib.knownContents.length) {
      area.append(
        el(
          "details",
          "shelf",
          el("summary", "", "Known in library"),
          el("p", "", lib.knownContents.map(title).join(", ")),
          ...Object.entries(lib.knownPositions ?? {}).map(([i, n]) =>
            el("p", "", "Position " + (Number(i) + 1) + " · " + title(n)),
          ),
        ),
      );
    }
    if (z.graveyards[id].length)
      area.append(shelf("Graveyard", z.graveyards[id]));
    board.append(area);
    if (p === players[players.length - 2]) {
      board.append(stackPanel(view, pack, entries));
    }
  }
  for (const [id, reveals] of Object.entries(z.agendaReveals ?? {}))
    board.append(
      el(
        "div",
        "leaders",
        seat(id) +
          " revealed " +
          reveals.map((key) => pack.cards?.[key]?.name ?? key).join(", "),
      ),
    );
  if (z.ante?.length)
    board.append(
      el(
        "div",
        "leaders",
        "Ante · " +
          z.ante
            .map(
              (c) =>
                seat(c.ownerId) +
                " · " +
                (pack.cards?.[c.cardDefId]?.name ?? title(c.cardDefId)),
            )
            .join(" / "),
      ),
    );
  if (z.command.length) board.append(shelf("Command", z.command));
  if (z.exile.length) board.append(shelf("Exile", z.exile));
  return board;
}
