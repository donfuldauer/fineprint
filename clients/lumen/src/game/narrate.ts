// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardView, DemoStackEntry, View } from "@fineprint/wasm";
import type { DomainEvent } from "../host/protocol";
import { UNKNOWN } from "./reading";

export interface Line {
  text: string;
  seat: string | null;
  /** The result of chance or a vote, which the table itself does not show. */
  loud?: true;
}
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
  /** Which ability a stack entry is, by the entry's id. */
  private readonly abilities = new Map<string, string>();
  /** The last ability this viewer started, until it shows up on the stack. */
  private started: { source: string; ability: string } | null = null;

  /** A card that was seen face up, also after it left. */
  card(id: string) { return this.seen.get(id); }
  /** Stable id of the ability behind a stack entry, when the viewer was told. */
  ability(entry: string) { return this.abilities.get(entry); }
  start(what: { source: string; ability: string } | null) { this.started = what; }
  /** A card by its match id, such as a leader that dealt damage earlier. */
  byCard(card: string) { return [...this.seen.values()].reverse().find((c) => c.cardId === card); }

  /** Shows abilities on the stack as the card they come from. Never guesses between two cards. */
  attribute(frame: { view: View; stack: DemoStackEntry[]; events: DomainEvent[] }, before: View | null, text: (c: CardView) => string) {
    const z = frame.view.zones;
    const note = (list: CardView[]) => { for (const c of list) if (c.cardDefId && !c.status?.faceDown) this.seen.set(c.objectId, c); };
    note([...z.battlefield, ...z.command, ...z.exile, ...z.stack, ...Object.values(z.graveyards).flat()]);
    for (const e of frame.events)
      if (e.type === "TriggerPutOnStackEvent" && e.stackObjectId && e.abilityId) this.abilities.set(String(e.stackObjectId), String(e.abilityId));
    const top = frame.stack[0], { started } = this;
    // A source that was sacrificed or discarded for the cost has no id any more, or a new one.
    const mine = z.stack[0]?.controllerId === frame.view.viewerId && !this.abilities.has(z.stack[0].objectId) && !this.seen.has(top?.source ?? "");
    if (started && top?.kind === "activated" && z.stack[0] && (top.source === started.source || mine)) {
      this.abilities.set(z.stack[0].objectId, started.ability);
      const card = this.seen.get(started.source);
      if (mine && card && !z.stack[0].cardDefId) this.seen.set(z.stack[0].objectId, card);
      this.started = null;
    }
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

const ZONE: Record<string, string> = { GRAVEYARD: "graveyard", EXILE: "exile", HAND: "hand", LIBRARY: "library", BATTLEFIELD: "battlefield", COMMAND: "command zone" };
const DESIGNATION: Record<string, string> = { monarch: "the crown of the monarch", initiative: "the initiative", citysBlessing: "the city's blessing" };
/** Bookkeeping of the engine that tells a player nothing. */
export const SILENT = ["skipUntap", "indirectPhasing"];
const plain = (id: string) => id.replace(/([a-z])([A-Z])/g, "$1 $2").toLowerCase().replace(/_/g, " ");

/** Turns the visible events of one frame into log lines. Hidden cards stay unnamed. */
export function narrate(events: DomainEvent[], before: View, after: View, name: Name): Line[] {
  const lines: Line[] = [];
  let looked: { line: Line; who: string; where: string; count: number } | null = null;
  const say = (text: string, seat: string | null = null) =>
    lines.push({ text: text.startsWith(UNKNOWN) ? text[0].toUpperCase() + text.slice(1) : text, seat });
  const announce = (text: string, seat: string) => {
    say(text, seat);
    lines.at(-1)!.loud = true;
  };
  const holder = (h: unknown) => String((h as { id?: string | null } | null)?.id ?? "");
  /** Nothing is told of an event whose card this viewer cannot name. */
  const known = (id: unknown) => typeof id === "string" && id !== "" && name(id) !== UNKNOWN;
  const hurt = new Set(events.filter((e) => e.type === "DamageDealtEvent").map((e) => holder(e.target) + "-" + Number(e.amount)));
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
        else if (known(id) && e.from !== "STACK" && ["GRAVEYARD", "EXILE"].includes(String(e.to)) || (known(id) && e.from === "BATTLEFIELD" && e.to === "HAND"))
          say(`${name(id)} goes from the ${ZONE[String(e.from)] ?? plain(String(e.from))} to ${e.to === "EXILE" ? "exile" : "the " + ZONE[String(e.to)]}.`);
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
      case "TriggerRemovedEvent":
        if (known(e.sourceId)) say(`The ability of ${name(String(e.sourceId))} does nothing: ${
          e.reason === "NO_LEGAL_TARGETS" ? "it has no legal target" : "its condition is no longer met"}.`, owner(String(e.sourceId)));
        break;
      case "AbilityActivatedEvent":
        // Tapping for mana is not worth a line. Such an ability never uses the stack.
        if (e.stackObjectId === null) break;
        if (known(e.sourceId) && (after.zones.stack.length > before.zones.stack.length || events.some((x) => x.type === "StackResolvedEvent")))
          say(`${name(String(e.playerId))} uses ${name(String(e.sourceId))}.`, String(e.playerId));
        break;
      case "StackResolvedEvent":
        if (known(e.objectId)) say(`${name(id)} resolves.`, e.controllerId ? String(e.controllerId) : null);
        break;
      case "CostPaidEvent": {
        const used = ((e.objectIds as string[] | undefined) ?? []).filter((x) => known(x) && x !== e.sourceId), hidden = Number(e.withheldObjectCount ?? 0);
        const what = [...used.map(name), ...(hidden ? [hidden === 1 ? UNKNOWN : hidden + " cards you can't see"] : [])];
        // Lands and creatures that only tapped for mana are left out.
        if (what.length && (e.costKinds as string[] | undefined)?.some((k) => !/MANA|^TAP/.test(k))) say(`${name(String(e.playerId))} pays with ${what.join(", ")}.`, String(e.playerId));
        break;
      }
      case "CountersChangedEvent": {
        const to = holder(e.target), n = Number(e.delta);
        if (n && known(to)) say(`${name(to)} ${n > 0 ? "gets" : "loses"} ${plural(Math.abs(n), "counter")}.`);
        break;
      }
      case "LifeChangedEvent": {
        const n = Number(e.delta), who = String(e.playerId);
        if (n && !(n < 0 && hurt.has(who + "-" + -n))) say(`${name(who)} ${n > 0 ? "gains" : "loses"} ${Math.abs(n)} life.`, who);
        break;
      }
      case "FaceDownRevealedEvent":
      case "CardRevealedEvent":
        if (known(e.objectId)) say(`${name(id)} is revealed.`);
        break;
      case "TransformEvent":
        if (known(e.objectId)) say(`${name(id)} transforms.`, owner(id));
        break;
      case "MergeEvent":
      case "MeldEvent":
        if (known(e.resultId)) say(`Cards join into ${name(String(e.resultId))}.`, owner(String(e.resultId)));
        break;
      case "ControlChangedEvent":
        if (known(e.objectId)) say(`${name(String(e.toPlayerId))} takes control of ${name(id)}.`, String(e.toPlayerId));
        break;
      case "AttachmentChangedEvent": {
        const what = String(e.attachmentId ?? ""), to = holder(e.to);
        if (known(what)) say(to ? `${name(what)} is attached to ${name(to)}.` : `${name(what)} is no longer attached.`, owner(what));
        break;
      }
      case "DesignationChangedEvent": {
        const who = holder(e.holder), key = String(e.designation ?? "");
        if (!key || SILENT.includes(key) || !known(who)) break;
        const what = DESIGNATION[key] ?? plain(key), off = e.value === null || e.value === false;
        const n = typeof e.value === "boolean" || e.value === undefined || e.value === null ? "" : ` (${String(e.value)})`;
        say(off ? `${name(who)} no longer has ${what}.` : `${name(who)} now has ${what}${n}.`);
        break;
      }
      case "ShortcutAppliedEvent":
        say(`The sequence that ${name(String(e.playerId))} proposed is played for ${plural(Number(e.iterations ?? 1), "step")}.`, String(e.playerId));
        break;
      case "DieRolledEvent": {
        const natural = Number(e.natural ?? e.result), result = Number(e.result ?? natural);
        announce(`${name(String(e.playerId))} rolls ${natural}${e.sides ? ` on a ${Number(e.sides)}-sided die` : ""}${result === natural ? "" : `, which counts as ${result}`}.`, String(e.playerId));
        break;
      }
      case "CoinFlippedEvent":
        announce(`${name(String(e.playerId))} flips a coin: ${e.heads ? "heads" : "tails"}${typeof e.won === "boolean" ? (e.won ? ", and wins the flip" : ", and loses the flip") : ""}.`, String(e.playerId));
        break;
      case "VoteCastEvent": {
        const what = e.targetId ? name(String(e.targetId)) : e.label ? plain(String(e.label)) : "";
        if (what) announce(`${name(String(e.playerId))} votes for ${what}.`, String(e.playerId));
        break;
      }
      case "LookedAtCardsEvent": {
        const zone = ZONE[String(e.zone)];
        const who = String(e.playerId), where = zone ? " in " + (zone === "exile" ? "exile" : "a " + zone) : "", last = lines.at(-1);
        // Cards that are looked at one by one make one line.
        const more: number = looked && last === looked.line && looked.who === who && looked.where === where ? looked.count : 0;
        if (more) lines.pop();
        const count: number = more + Number(e.count ?? 1);
        say(`${name(who)} looks at ${plural(count, "card")}${where}.`, who);
        looked = { line: lines.at(-1)!, who, where, count };
        break;
      }
      case "EngineFaultEvent":
        say(`The rules engine could not carry something out and went on (${plain(String(e.kind))}).`);
        break;
      case "TokenCreatedEvent":
        say(`${name(id)} appears.`, owner(id));
        break;
      case "CardsDrawnEvent":
        say(`${name(String(e.playerId))} draws ${plural(Number(e.count ?? 1), "card")}.`, String(e.playerId));
        break;
      case "PlayerLeftGameEvent":
        say(`${name(String(e.playerId))} ${e.reason === "CONCEDED" ? "concedes and leaves" : e.reason === "TIMED_OUT" ? "ran out of time and leaves" : "leaves"} the game.`);
        break;
    }
  }
  return lines;
}
