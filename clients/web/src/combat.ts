// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardView, Integer, View } from "@fineprint/wasm";
import type { Pack } from "./main";
import { el, name, player, seat } from "./ui";
import "./combat.css";

type State = { attacking: string | null; blocking: string[]; blocked: boolean | null };
const state = (c: CardView) => c.combatState as State | undefined;

function attacks(view: View) {
  const cards = view.zones.battlefield;
  const blocks = new Map<string, CardView[]>();
  for (const card of cards) {
    for (const id of state(card)?.blocking ?? []) {
      if (!blocks.has(id)) blocks.set(id, []);
      blocks.get(id)!.push(card);
    }
  }
  return cards.flatMap((card) => {
    const target = state(card)?.attacking;
    return target ? [{ card, target, blockers: blocks.get(card.objectId) ?? [] }] : [];
  });
}

type Round = {
  turn: Integer;
  lives: Map<string, number>;
  pairs: Map<string, string>;
  participants: Map<string, string>;
  marked: Map<string, number>;
};

// Keep a compact account of the last combat from public board changes alone.
// A departed permanent need not have died. A life change may have other causes.
export class Combat {
  private round?: Round;
  private last?: { turn: Integer; lines: string[] };
  private readonly people: Set<string>;

  constructor(private readonly pack: Pack, humans: Set<Integer>) {
    this.people = new Set(Array.from(humans, player));
  }

  private label(c: CardView) {
    const label = c.status.faceDown ? "Face down" :
      (c.cardDefId && this.pack.cards?.[c.cardDefId]?.name) || name(c);
    return label + " #" + c.objectId.slice(4);
  }

  private defender(view: View, id: string) {
    if (view.players.some((p) => p.playerId === id)) return seat(id);
    const card = view.zones.battlefield.find((c) => c.objectId === id);
    return card ? this.label(card) : "Departed defender";
  }

  observe(view: View) {
    const lanes = attacks(view);
    if (!this.round && !lanes.length) return;
    const round = this.round ??= {
      turn: view.turnInfo.turnNumber,
      lives: new Map(view.players.map((p) => [p.playerId, p.life])),
      pairs: new Map(),
      participants: new Map(),
      marked: new Map(),
    };
    let attack = false;
    let block = false;
    for (const { card, target, blockers } of lanes) {
      const id = card.objectId;
      if (!round.pairs.has(id) && !this.people.has(card.controllerId)) attack = true;
      if (!round.pairs.has(id) || blockers.length) {
        round.pairs.set(id, this.label(card) + " → " + this.defender(view, target) +
          (blockers.length ? " · Blocked by " + blockers.map((b) => this.label(b)).join(", ") : ""));
      }
      for (const b of blockers)
        if (!round.participants.has(b.objectId) && !this.people.has(b.controllerId)) block = true;
      for (const participant of [card, ...blockers]) {
        round.participants.set(participant.objectId, this.label(participant));
        if (!round.marked.has(participant.objectId))
          round.marked.set(participant.objectId, participant.markedDamage);
      }
    }

    const step = view.turnInfo.step;
    if (!lanes.length || step === "COMBAT_DAMAGE" || step === "FIRST_STRIKE_DAMAGE" ||
        step === "END_OF_COMBAT") {
      const lines = [...round.pairs.values()];
      const battlefield = new Map(view.zones.battlefield.map((c) => [c.objectId, c]));
      for (const [id, label] of round.participants) {
        const card = battlefield.get(id);
        if (!card) lines.push(label + " left the battlefield");
        else if (card.markedDamage > round.marked.get(id)!)
          lines.push(label + " · " + card.markedDamage + " damage marked");
      }
      for (const p of view.players) {
        const before = round.lives.get(p.playerId);
        if (before != null && before !== p.life)
          lines.push(seat(p.playerId) + " life · " + before + " → " + p.life);
      }
      if (lines.length === round.pairs.size) lines.push("All participants remain on the battlefield.");
      this.last = { turn: round.turn, lines };
      if (!lanes.length) this.round = undefined;
    }
    return block ? "blocks" : attack ? "attack" : undefined;
  }

  private changes?: AbortController;

  disconnect() {
    this.changes?.abort();
    this.changes = undefined;
  }

  // Only committed assignments come from the viewer. Drafts live exclusively
  // on this decision's board and never enter observe() or the combat report.
  decorate(mat: HTMLElement, view: View) {
    this.disconnect();
    const report = el("div", "combat-readout");
    const lanes = attacks(view);
    if (lanes.length) {
      const tiles = new Map(Array.from(
        mat.querySelectorAll<HTMLElement>(".battlefield .card[data-object]"),
        (tile) => [tile.dataset.object!, tile],
      ));
      const heading = el("h3");
      const counts = el("span", "combat-totals");
      counts.setAttribute("aria-live", "polite");
      const list = el("div", "combat-pairs");
      const summary = el("section", "combat-summary", heading, counts, list);
      const rows = lanes.map(({ card, target, blockers }, i) => {
        const lane = i + 1;
        const attacker = tiles.get(card.objectId);
        if (attacker) {
          attacker.classList.add("attacking");
          attacker.classList.toggle("blocked", !!state(card)?.blocked || !!blockers.length);
          attacker.dataset.blockers = blockers.map((c) => c.objectId).join(" ");
        }
        for (const blocker of blockers) {
          const tile = tiles.get(blocker.objectId);
          if (!tile) continue;
          tile.classList.add("blocking");
          tile.dataset.blocking = state(blocker)!.blocking.filter((id) => tiles.has(id)).join(" ");
        }
        const assignment = el("span", "combat-assignment");
        const row = el("div", "combat-pair",
          el("span", "combat-number", String(lane)),
          el("strong", "", seat(card.controllerId) + " · " + this.label(card) + " → " + this.defender(view, target)),
          assignment,
        );
        row.dataset.attacker = card.objectId;
        row.tabIndex = 0;
        list.append(row);
        return { lane, card, blockers, row, assignment };
      });

      function badge(tile: HTMLElement, text: string, draft: boolean) {
        const bar = tile.querySelector<HTMLElement>(".combat-badge") ?? el("span", "combat-badge");
        bar.textContent = text;
        bar.classList.toggle("provisional", draft);
        if (!bar.parentElement) tile.append(bar);
      }

      const refresh = () => {
        const drafting = mat.dataset.blockDraft === "true";
        summary.dataset.draft = String(drafting);
        heading.textContent = drafting ? "Draft blocks" : "Combat";
        const drafts = new Map<string, CardView[]>();
        if (drafting) {
          for (const card of view.zones.battlefield) {
            const ids = tiles.get(card.objectId)?.dataset.draftBlocking;
            if (!ids) continue;
            for (const id of ids.split(" ")) {
              if (!drafts.has(id)) drafts.set(id, []);
              drafts.get(id)!.push(card);
            }
          }
        }
        let open = 0;
        const assignments = new Map<string, number[]>();
        for (const { lane, card, blockers, row, assignment } of rows) {
          const id = card.objectId;
          const pending = (drafts.get(id) ?? []).filter((c) => !blockers.includes(c));
          const paired = [...blockers, ...pending];
          const blocked = !!state(card)?.blocked || !!paired.length;
          const draft = pending.length > 0;
          if (!blocked) open++;
          row.dataset.state = draft ? "draft" : blocked ? "blocked" : "unblocked";
          const assigned = (cards: CardView[]) =>
            cards.map((b) => this.label(b) + " · " + seat(b.controllerId)).join(", ");
          assignment.textContent = paired.length ? [
            blockers.length ? "Blocked by " + assigned(blockers) : "",
            draft ? "Draft · " + assigned(pending) : "",
          ].filter(Boolean).join(" / ") : blocked ? "Blocked · blocker left" : "Unblocked";
          const tile = tiles.get(id);
          if (tile) {
            const status = draft ? "Draft" : blocked ? "Blocked" : "Open";
            badge(tile, lane + " · " + status, draft);
          }
          for (const blocker of paired) {
            if (!assignments.has(blocker.objectId)) assignments.set(blocker.objectId, []);
            assignments.get(blocker.objectId)!.push(lane);
          }
        }
        for (const [id, tile] of tiles) {
          const numbers = assignments.get(id);
          if (numbers) {
            const draft = drafting && !!tile.dataset.draftBlocking;
            badge(tile, (draft ? "Draft " : "Block ") + numbers.join(", "), draft);
          } else if (!tile.classList.contains("attacking")) {
            tile.querySelector(".combat-badge")?.remove();
          }
        }
        const n = assignments.size;
        counts.textContent = rows.length + (rows.length === 1 ? " attacker" : " attackers") +
          " · " + n + (n === 1 ? " blocker" : " blockers") + " · " + open + " unblocked";
      };
      this.changes = new AbortController();
      mat.addEventListener("blockchange", refresh, { signal: this.changes.signal });
      refresh();
      report.append(summary);
    }
    if (this.last) {
      report.append(el("section", "combat-outcome",
        el("h3", "", "Combat report · Turn " + this.last.turn),
        ...this.last.lines.map((line) => el("div", "", line))));
    }
    return report;
  }
}
