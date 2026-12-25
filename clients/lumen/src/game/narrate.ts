// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardView, DemoStackEntry, View } from "@fineprint/wasm";
import type { DomainEvent } from "../host/protocol";

export interface Line { text: string; seat: string | null }
type Name = (id: string) => string;
const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

type Fight = { attacking?: string | null; blocking?: string[] };
/**
 * Damage to a permanent that died arrives without an id, because the permanent has none any
 * more. The last public view tells which one it was.
 */
export function identify(events: DomainEvent[], before: View, after: View, stack: DemoStackEntry[]): DomainEvent[] {
  const alive = new Set(after.zones.battlefield.map((c) => c.objectId));
  const gone = before.zones.battlefield.filter((c) => !alive.has(c.objectId));
  const fight = (c: CardView) => (c.combatState ?? {}) as Fight;
  const aimed = new Set(stack[0]?.targets ?? []);
  const power = (c: CardView) => c.evaluatedCharacteristics?.power ?? 0;
  const foes = (c: CardView) => before.zones.battlefield.filter((b) =>
    fight(b).blocking?.includes(c.objectId) || fight(c).blocking?.includes(b.objectId));
  return events.map((e) => {
    const target = e.target as { id?: string | null; kind?: string } | undefined;
    if (e.type !== "DamageDealtEvent" || !target || target.id || target.kind !== "OBJECT") return e;
    const fits: ((c: CardView) => boolean)[] = e.combat
      ? [(c) => foes(c).reduce((n, f) => n + power(f), 0) === Number(e.amount), (c) => foes(c).length > 0]
      : [(c) => aimed.has(c.objectId), () => true];
    const at = fits.map((f) => gone.findIndex(f)).find((i) => i >= 0);
    if (at === undefined) return e;
    const [c] = gone.splice(at, 1);
    return { ...e, target: { ...target, id: c.objectId } };
  });
}

/**
 * Remembers every card the viewer has seen face up in a public zone. The engine gives an ability on
 * the stack an object of its own that names no card, and its source may have left since, so this
 * tells which card an ability belongs to.
 */
export class Sources {
  private readonly seen = new Map<string, CardView>();

  /** Shows abilities on the stack as the card they come from. Never guesses between two cards. */
  attribute(frame: { view: View; stack: DemoStackEntry[]; events: DomainEvent[] }, before: View | null, text: (c: CardView) => string) {
    const z = frame.view.zones;
    const note = (list: CardView[]) => { for (const c of list) if (c.cardDefId && !c.status?.faceDown) this.seen.set(c.objectId, c); };
    note([...z.battlefield, ...z.command, ...z.exile, ...z.stack, ...Object.values(z.graveyards).flat()]);
    frame.stack.forEach((entry, i) => {
      const own = z.stack[i];
      if (entry.kind === "spell" || !own || own.cardDefId) return;
      const card = this.seen.get(own.objectId) ?? this.seen.get(entry.source ?? "") ?? (entry.source || !before ? undefined : this.departed(frame, before, text));
      if (!card) return;
      z.stack[i] = { ...own, cardDefId: card.cardDefId, evaluatedCharacteristics: card.evaluatedCharacteristics };
      this.seen.set(own.objectId, z.stack[i]);
    });
  }
  /** The only card that left during this frame and could have triggered. */
  private departed(frame: { view: View; events: DomainEvent[] }, before: View, text: (c: CardView) => string): CardView | undefined {
    const stay = new Set([...frame.view.zones.battlefield, ...frame.view.zones.stack].map((c) => c.objectId));
    const top = frame.events.some((e) => e.type === "StackResolvedEvent") ? before.zones.stack.slice(0, 1) : [];
    const fits = [...top, ...before.zones.battlefield].filter((c) => c.cardDefId && !c.status?.faceDown && !stay.has(c.objectId) && /\b(when|whenever|at)\b/i.test(text(c)));
    return fits.length === 1 ? fits[0] : undefined;
  }
}

/** Turns the visible events of one frame into log lines. Hidden cards stay unnamed. */
export function narrate(events: DomainEvent[], before: View, after: View, name: Name): Line[] {
  const lines: Line[] = [];
  const say = (text: string, seat: string | null = null) => lines.push({ text, seat });
  const owner = (id: string) =>
    [...before.zones.battlefield, ...before.zones.stack, ...after.zones.battlefield, ...after.zones.stack].find((c) => c.objectId === id)?.controllerId ?? null;
  for (const e of events) {
    const id = String(e.objectId ?? "");
    switch (e.type) {
      case "SpellCastEvent":
        say(`${name(String(e.playerId))} casts ${name(id)}.`, String(e.playerId));
        break;
      case "ZoneChangedEvent": {
        const land = e.to === "BATTLEFIELD" && e.from !== "STACK" ? after.zones.battlefield.find((c) => c.objectId === id) : undefined;
        if (land?.evaluatedCharacteristics?.cardTypes.includes("LAND")) say(`${name(land.controllerId)} plays ${name(id)}.`, land.controllerId);
        break;
      }
      case "AttackDeclaredEvent": {
        const a = String(e.attackerId);
        const t = e.target as { id?: string } | string | undefined;
        say(`${name(a)} attacks ${name(typeof t === "string" ? t : String(t?.id ?? ""))}.`, owner(a));
        break;
      }
      case "BlockDeclaredEvent":
        say(`${name(String(e.blockerId))} blocks ${name(String(e.attackerId))}.`, owner(String(e.blockerId)));
        break;
      case "DamageDealtEvent":
        if ((e.target as { id?: string } | undefined)?.id) say(`${name((e.target as { id: string }).id)} takes ${Number(e.amount)} damage.`);
        break;
      case "TriggerPutOnStackEvent":
        if (e.sourceId) say(`${name(String(e.sourceId))} triggers.`, owner(String(e.sourceId)));
        break;
      case "TokenCreatedEvent":
        say(`${name(id)} appears.`, owner(id));
        break;
      case "CardsDrawnEvent":
        say(`${name(String(e.playerId))} draws ${plural(Number(e.count ?? 1), "card")}.`, String(e.playerId));
        break;
      case "PlayerLeftGameEvent":
        say(`${name(String(e.playerId))} leaves the game.`);
        break;
    }
  }
  return lines;
}
