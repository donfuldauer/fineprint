// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Answer, CardView, Integer, PendingChoice, RulesEngine, Target, View } from "@fineprint/wasm";
import type { Difficulty } from "../ui/contract";

type Combat = { attacking: string | null; blocking: string[]; blocked: boolean | null };
interface Intent {
  ops: Set<string>;
  damage: number;
  toughness: number;
  power: number;
}
const obj = (id: Integer) => "OBJ_" + id;
const has = (c: CardView, keyword: string) =>
  (c.evaluatedCharacteristics?.abilities ?? []).some((a) => a.keyword === keyword);
const isType = (c: CardView, type: string) => !!c.evaluatedCharacteristics?.cardTypes.includes(type);
const manaValue = (c: CardView | undefined) =>
  Number((c?.evaluatedCharacteristics as { manaValue?: Integer } | undefined)?.manaValue ?? 0);
const power = (c: CardView) => Math.max(0, c.evaluatedCharacteristics?.power ?? 0);
const toughness = (c: CardView) => (c.evaluatedCharacteristics?.toughness ?? 0) - c.markedDamage;
const combat = (c: CardView) => c.combatState as Combat;

/** Rough worth of a permanent, in thirds of a card. */
function worth(c: CardView) {
  if (isType(c, "LAND")) return 1.5;
  if (!isType(c, "CREATURE")) return 3;
  let v = 1 + power(c) * 1.4 + Math.max(0, toughness(c)) * 0.8;
  for (const [k, w] of [
    ["FLYING", 1.5], ["LIFELINK", 1.3], ["DEATHTOUCH", 1.6], ["FIRST_STRIKE", 1], ["DOUBLE_STRIKE", 2.5],
    ["TRAMPLE", 0.7], ["VIGILANCE", 0.6], ["INDESTRUCTIBLE", 3], ["HEXPROOF", 1], ["MENACE", 0.8],
  ] as const) if (has(c, k)) v += w;
  return v;
}

/**
 * Plays from its own redacted view and request only, like a remote player would. It reads
 * the structure of card definitions, never their names, so it copes with any collection.
 */
export class Bot {
  private readonly intents = new Map<string, Intent>();
  private window = "";
  private readonly tried = new Set<string>();
  private state: number;

  constructor(
    private readonly engine: RulesEngine,
    private readonly seat: Integer,
    private readonly level: Difficulty,
    seed: number,
  ) {
    this.state = (seed ^ 0x9e3779b9) >>> 0;
  }

  private random() {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }
  private slips(chance: number) {
    return this.level === "apprentice" && this.random() < chance;
  }

  private intent(card: CardView | undefined): Intent {
    const id = card?.cardDefId ?? "";
    let found = this.intents.get(id);
    if (!found) {
      found = { ops: new Set(), damage: 0, toughness: 0, power: 0 };
      const walk = (v: unknown, depth = 0): void => {
        if (!v || typeof v !== "object" || depth > 24) return;
        if (Array.isArray(v)) return v.forEach((x) => walk(x, depth + 1));
        const o = v as Record<string, unknown>;
        if (typeof o.op === "string") found!.ops.add(o.op);
        const literal = (x: unknown) => Number((x as { LITERAL?: Integer } | undefined)?.LITERAL ?? 0);
        if (o.op === "DEAL_DAMAGE") found!.damage = Math.max(found!.damage, literal(o.amount));
        if (o.op === "MODIFY_PT") {
          found!.power += literal(o.power);
          found!.toughness += literal(o.toughness);
        }
        for (const x of Object.values(o)) walk(x, depth + 1);
      };
      try {
        walk(this.engine.getCardDefinition(id));
      } catch {
        // An unknown card is simply unknown.
      }
      this.intents.set(id, found);
    }
    return found;
  }

  /** Proposals in order of preference. The engine validates each one. */
  answers(session: Integer, q: PendingChoice): Answer[] {
    const view = this.engine.getPlayerView(session, this.seat);
    const out: (Answer | null | undefined)[] = [];
    try {
      out.push(...this.think(q, view));
    } catch {
      // A surprising board must never stop the match.
    }
    out.push(q.defaultOnTimeout);
    return out.filter((a): a is Answer => a != null);
  }

  private think(q: PendingChoice, view: View): (Answer | null)[] {
    const me = "PLAYER_" + this.seat;
    const board = view.zones.battlefield;
    const mine = board.filter((c) => c.controllerId === me);
    const theirs = board.filter((c) => c.controllerId !== me);
    const cards = new Map<string, CardView>();
    for (const c of [...board, ...view.zones.stack, ...view.zones.command, ...Object.values(view.zones.graveyards).flat(),
      ...Object.values(view.zones.hands).flat().filter((c): c is CardView => "objectId" in c)]) cards.set(c.objectId, c);
    const life = view.players.find((p) => p.playerId === me)?.life ?? 20;
    const foes = view.players.filter((p) => p.playerId !== me && p.inGame);
    const foe = [...foes].sort((a, b) => a.life - b.life)[0];

    switch (q.choiceType) {
      case "MULLIGAN_DECISION": {
        const hand = q.payload.hand.map((id) => cards.get(obj(id)));
        const lands = hand.filter((c) => c && isType(c, "LAND")).length;
        const taken = Number(q.payload.mulligansTaken);
        const bottom = Number(q.payload.toBottom);
        if (taken < 2 && (lands < 2 || lands > 5) && hand.length > 0) return ["takeMulligan"];
        const ranked = q.payload.hand.map((id, i) => {
          const c = hand[i];
          const cost = manaValue(c);
          return { id, score: c && isType(c, "LAND") ? (lands > 4 ? 9 : -1) : cost };
        }).sort((a, b) => b.score - a.score);
        return [{ keepHand: { bottom: ranked.slice(0, bottom).map((r) => r.id) } }];
      }
      case "PRIORITY_ACTION":
        return this.priority(q, view, cards, mine, theirs, life);
      case "CHOOSE_TARGETS":
        if (q.payload.slots.some((s) => s.previous)) return [q.defaultOnTimeout];
        return [{ selectTargets: { targets: q.payload.slots.map((s) => this.targets(q, s, cards, me, foe)) } }];
      case "PAY_MANA_AND_COSTS": {
        const p = q.payload;
        if (p.autoPay) return [{ payCosts: { auto_pay: true, methods: [], mana_abilities: [] } }];
        if (p.manaAbilities.length) return [
          { payCosts: { auto_pay: false, methods: [], mana_abilities: p.manaAbilities } },
          p.cancellable ? "cancelAndRollback" : null,
        ];
        return [p.optional ? "declineOptionalPayment" : null, p.cancellable ? "cancelAndRollback" : null];
      }
      case "DECLARE_ATTACKERS":
        return [this.attack(q, cards, mine, theirs, view, life)];
      case "DECLARE_BLOCKERS":
        return [this.block(q, cards, life, me), { submitBlockers: { blocks: [] } }];
      case "SELECT_OBJECTS_FROM_ZONE": {
        const owned = q.payload.candidates.every((id) => cards.get(obj(id))?.controllerId === me);
        const ranked = [...q.payload.candidates].sort((a, b) =>
          this.keep(cards.get(obj(a)), mine) - this.keep(cards.get(obj(b)), mine));
        // Giving something up starts with the worst, choosing from elsewhere with the best.
        const min = Number(q.min);
        return [{ submitObjectSelection: { objects: owned || min === ranked.length
          ? ranked.slice(0, min) : ranked.reverse().slice(0, Number(q.max)) } }];
      }
      case "CHOOSE_OPTIONAL_TRIGGER":
        return ["yes", "no"];
      case "CHOOSE_PLAYER": {
        const target = q.payload.players.find((p) => "PLAYER_" + p === foe?.playerId) ?? q.payload.players[0];
        return [{ submitPlayer: { player: target } }];
      }
      case "CHOOSE_MODES": {
        const n = Math.max(1, Number(q.min));
        const start = Math.floor(this.random() * q.payload.labels.length);
        const all = q.payload.labels.map((_, i) => (i + start) % q.payload.labels.length);
        return all.map((_, i) => ({ selectModes: { modes: [...all.slice(i), ...all.slice(0, i)].slice(0, n).sort((a, b) => a - b) } }));
      }
      case "SHORTCUT_RESPONSE":
        return ["accept"];
      default:
        return [];
    }
  }

  private keep(c: CardView | undefined, mine: CardView[]) {
    if (!c) return 0;
    if (isType(c, "LAND")) return mine.filter((m) => isType(m, "LAND")).length >= 6 ? 0 : 5;
    return manaValue(c) + 1;
  }

  private priority(
    q: Extract<PendingChoice, { choiceType: "PRIORITY_ACTION" }>, view: View, cards: Map<string, CardView>,
    mine: CardView[], theirs: CardView[], life: number,
  ): (Answer | null)[] {
    const me = "PLAYER_" + this.seat;
    const { turnNumber, step, phase, activePlayerId } = view.turnInfo;
    const key = [turnNumber, phase, step, view.zones.stack.length].join();
    if (key !== this.window) {
      this.window = key;
      this.tried.clear();
    }
    const myTurn = activePlayerId === me;
    const top = view.zones.stack[0];
    const answers: { score: number; action: Answer; tag: string }[] = [];
    const consider = (score: number, action: Answer, tag: string) => {
      if (score > 0 && !this.tried.has(tag)) answers.push({ score, action, tag });
    };
    const theirCreatures = theirs.filter((c) => isType(c, "CREATURE"));
    const myCreatures = mine.filter((c) => isType(c, "CREATURE"));
    const total = (cs: CardView[]) => cs.reduce((n, c) => n + worth(c), 0);
    for (const action of q.payload.actions) {
      if (typeof action === "string") continue;
      if ("playLand" in action) {
        // Prefer the colour that the hand needs most and the table lacks.
        const card = cards.get(obj(action.playLand.object));
        const same = mine.filter((m) => m.cardDefId === card?.cardDefId).length;
        consider(100 - same, action, "land" + action.playLand.object);
      } else if ("initiateCast" in action) {
        const cast = action.initiateCast;
        const card = cards.get(obj(cast.object));
        if (!card) continue;
        const cost = manaValue(card);
        const it = this.intent(card);
        const tag = "cast" + cast.object;
        if (this.slips(0.18)) continue;
        if (isType(card, "INSTANT") || isType(card, "SORCERY")) {
          const s = this.spell(it, card, { top, me, step, myTurn, mine: myCreatures, theirs: theirCreatures, life, view, total });
          consider(s, action, tag);
        } else if (isType(card, "CREATURE")) {
          consider(top ? 0 : 40 + cost * 3, action, tag);
        } else if (!top) {
          const aura = it.ops.has("ATTACH") || JSON.stringify(card.evaluatedCharacteristics ?? {}).includes("Aura");
          consider(aura && !myCreatures.length ? 0 : 34 + cost, action, tag);
        }
      } else if ("activate" in action) {
        const { object, ability_id } = action.activate;
        const card = cards.get(obj(object));
        const ability = card?.evaluatedCharacteristics?.abilities.find((a) => a.abilityId === ability_id);
        // Mana is tapped while paying. Everything else is tried once per window in my main phase.
        if (!card || isType(card, "LAND") || !ability || top || !myTurn || !phase?.includes("MAIN")) continue;
        const it = this.intent(card);
        if (it.ops.has("NATIVE_EFFECT") && it.ops.size === 1) continue;
        if (it.ops.has("ATTACH") && (!myCreatures.length || card.attachedTo)) continue;
        consider(12, action, "act" + object + ability_id);
      } else if ("specialAction" in action) {
        consider(4, action, "special" + action.specialAction.object);
      }
    }
    answers.sort((a, b) => b.score - a.score);
    const best = answers[0];
    if (!best) return ["passPriority"];
    this.tried.add(best.tag);
    return [best.action, "passPriority"];
  }

  private spell(it: Intent, card: CardView, s: {
    top?: CardView; me: string; step: string | null; myTurn: boolean; mine: CardView[]; theirs: CardView[];
    life: number; view: View; total(cs: CardView[]): number;
  }): number {
    const { ops } = it;
    const main = s.myTurn && !!s.view.turnInfo.phase?.includes("MAIN") && !s.top;
    const instant = isType(card, "INSTANT");
    const fight = s.view.zones.battlefield.some((c) => combat(c).attacking);
    if (ops.has("COUNTER_SPELL") || ops.has("COUNTER") || ops.has("COUNTER_SPELL_OR_ABILITY"))
      return s.top && s.top.controllerId !== s.me && manaValue(s.top) >= 2 ? 80 : 0;
    if (s.top) return 0;
    const targeted = !this.global(card);
    if (ops.has("DESTROY") || ops.has("MOVE") || ops.has("EXILE") || (ops.has("DEAL_DAMAGE") && it.damage) || it.toughness < 0) {
      if (!targeted) {
        const dies = (c: CardView) => it.damage ? toughness(c) <= it.damage : !has(c, "INDESTRUCTIBLE") || ops.has("MOVE");
        const gain = s.total(s.theirs.filter(dies)) - s.total(s.mine.filter(dies));
        return main && gain > (this.level === "apprentice" ? 2 : 5) ? 60 : 0;
      }
      const reach = it.damage || (it.toughness < 0 ? -it.toughness : 99);
      const targets = s.theirs.filter((c) => !has(c, "HEXPROOF") && !has(c, "SHROUD") && toughness(c) <= reach &&
        (!has(c, "INDESTRUCTIBLE") || ops.has("MOVE") || it.toughness < 0));
      const best = Math.max(0, ...targets.map(worth));
      const face = Math.min(...s.view.players.filter((p) => p.playerId !== s.me && p.inGame).map((p) => p.life));
      if (it.damage && face <= it.damage) return 95;
      if (best >= (instant ? 3.6 : 4.2)) return main || (instant && (fight || s.step === "END")) ? 52 + best : 0;
      return it.damage && face <= 8 && (main || s.step === "END") ? 20 : 0;
    }
    if (it.power > 0 && (ops.has("MODIFY_PT") || ops.has("CREATE_CONTINUOUS_EFFECT"))) {
      // Combat tricks only when one of mine is in a fight and it matters.
      const involved = s.mine.filter((c) => combat(c).attacking || combat(c).blocking.length);
      return s.step === "DECLARE_BLOCKERS" && involved.length ? 55 : 0;
    }
    if (ops.has("DRAW")) return main && s.life > 4 ? 30 : 0;
    if (ops.has("CREATE_TOKEN")) return main ? 38 : 0;
    return main ? 18 : 0;
  }

  /** True when a spell has no targets and so touches the whole table. */
  private global(card: CardView) {
    try {
      return !JSON.stringify(this.engine.getCardDefinition(card.cardDefId ?? ""), (_k, v) => (typeof v === "bigint" ? Number(v) : v)).includes('"targets"');
    } catch {
      return false;
    }
  }

  private targets(
    q: Extract<PendingChoice, { choiceType: "CHOOSE_TARGETS" }>,
    slot: Extract<PendingChoice, { choiceType: "CHOOSE_TARGETS" }>["payload"]["slots"][number], cards: Map<string, CardView>, me: string,
    foe: View["players"][number] | undefined,
  ): Target[] {
    const source = q.reason.source == null ? undefined : cards.get(obj(q.reason.source));
    const it = this.intent(source);
    const helps = (it.power > 0 || it.toughness > 0 || it.ops.has("ATTACH") || it.ops.has("PUT_COUNTERS") || it.ops.has("ADD_KEYWORD")) &&
      !it.damage && !it.ops.has("DESTROY");
    const score = (t: Target) => {
      if ("player" in t) {
        const mine = "PLAYER_" + t.player === me;
        if (helps || (it.ops.has("DRAW") && !it.damage)) return mine ? 20 : -20;
        if (mine) return -50;
        const lethal = it.damage > 0 && foe?.playerId === "PLAYER_" + t.player && foe.life <= it.damage;
        return lethal ? 100 : "PLAYER_" + t.player === foe?.playerId ? 3.4 : 2;
      }
      const c = cards.get(obj(t.object));
      if (!c) return 0;
      const own = c.controllerId === me;
      if (helps) {
        const fighting = combat(c).attacking || combat(c).blocking?.length ? 6 : 0;
        return own ? worth(c) + fighting : -20;
      }
      const kills = it.damage ? toughness(c) <= it.damage : it.toughness < 0 ? toughness(c) <= -it.toughness : !has(c, "INDESTRUCTIBLE") || it.ops.has("MOVE");
      return own ? -30 - worth(c) : kills ? worth(c) + 1 : 0.5;
    };
    const ranked = [...slot.legal].sort((a, b) => score(b) - score(a));
    const min = Number(slot.min);
    const count = Math.max(min, Math.min(Number(slot.max), ranked.filter((t) => score(t) > 0).length));
    if (this.slips(0.15) && ranked.length > 1) ranked.push(ranked.shift()!);
    if (slot.total) {
      const key = (t: Target) => "player" in t ? "p" + t.player : "o" + t.object;
      const values = new Map(slot.total.values.map(({ target, value }) => [key(target), BigInt(value)] as const));
      let left = BigInt(slot.total.max);
      const picked: Target[] = [];
      for (const t of ranked) {
        if (picked.length === count) break;
        const weight = values.get(key(t));
        if (weight !== undefined && weight <= left) {
          picked.push(t);
          left -= weight;
        }
      }
      return picked.length < min ? slot.current : picked;
    }
    if (slot.groups?.length) {
      const key = (t: Target) => "player" in t ? "p" + t.player : "o" + t.object;
      const groups = slot.groups.map((g) => new Set(g.map(key)));
      if (slot.distinctGroups) {
        const picked = new Set<number>();
        const best = ranked.filter((t) => {
          const group = groups.findIndex((g) => g.has(key(t)));
          if (group < 0 || picked.has(group)) return false;
          picked.add(group);
          return true;
        });
        if (best.length < min) return slot.current;
        const desired = Math.max(min, best.filter((t) => score(t) > 0).length);
        return best.slice(0, Math.min(Number(slot.max), desired));
      }
      for (const t of ranked) {
        const pool = groups.find((g) => g.has(key(t)));
        if (!pool) continue;
        const legal = ranked.filter((other) => pool.has(key(other)));
        if (legal.length >= min) return legal.slice(0, count);
      }
      return slot.current;
    }
    return ranked.slice(0, count);
  }

  private attack(
    q: Extract<PendingChoice, { choiceType: "DECLARE_ATTACKERS" }>, cards: Map<string, CardView>,
    mine: CardView[], theirs: CardView[], view: View, life: number,
  ): Answer {
    const me = "PLAYER_" + this.seat;
    const attacks: [Integer, Target][] = [];
    const options = q.payload.attackers.flatMap(([id, targets]) => {
      const card = cards.get(obj(id));
      if (!card || !targets.length) return [];
      const players = targets.filter((t): t is { player: Integer } => "player" in t);
      const lifeOf = (t: { player: Integer }) => view.players.find((p) => p.playerId === "PLAYER_" + t.player)?.life ?? 99;
      const target = [...players].sort((a, b) => lifeOf(a) - lifeOf(b))[0] ?? targets[0];
      return [{ id, card, target }];
    });
    const blockersOf = (t: Target) => theirs.filter((c) => isType(c, "CREATURE") && !c.status.tapped &&
      (!("player" in t) || c.controllerId === "PLAYER_" + t.player));
    const canBlock = (b: CardView, a: CardView) => !has(a, "FLYING") || has(b, "FLYING") || has(b, "REACH");
    // How hard the other side hits back decides how many stay home.
    const counter = theirs.filter((c) => isType(c, "CREATURE") && c.controllerId !== me).reduce((n, c) => n + power(c), 0);
    const foeLife = Math.min(99, ...view.players.filter((p) => p.playerId !== me && p.inGame).map((p) => p.life));
    const evasive = options.filter((o) => !blockersOf(o.target).some((b) => canBlock(b, o.card)));
    const swing = options.reduce((n, o) => n + power(o.card), 0);
    const blockers = options[0] ? blockersOf(options[0].target).length : 0;
    const allIn = evasive.reduce((n, o) => n + power(o.card), 0) >= foeLife ||
      (options.length > blockers && [...options].sort((a, b) => power(a.card) - power(b.card)).slice(0, options.length - blockers)
        .reduce((n, o) => n + power(o.card), 0) >= foeLife);
    let home = mine.filter((c) => isType(c, "CREATURE") && !c.status.tapped).length;
    for (const o of options.sort((a, b) => power(b.card) - power(a.card))) {
      const a = o.card;
      if (power(a) <= 0) continue;
      const foesNow = blockersOf(o.target).filter((b) => canBlock(b, a));
      const strike = has(a, "FIRST_STRIKE") || has(a, "DOUBLE_STRIKE");
      const loses = foesNow.some((b) => !has(a, "INDESTRUCTIBLE") && (power(b) >= toughness(a) || has(b, "DEATHTOUCH")) &&
        !(strike && power(a) >= toughness(b)));
      const trades = foesNow.some((b) => (power(a) >= toughness(b) || has(a, "DEATHTOUCH")) && worth(b) >= worth(a) * 0.9);
      const safe = !loses || (trades && this.level !== "apprentice");
      const needed = !has(a, "VIGILANCE") && counter >= life && home <= Math.ceil(counter / 4);
      const go = allIn || (safe && !needed) || (this.level === "apprentice" && this.random() < 0.35) || (swing >= foeLife * 1.6 && !needed);
      if (go) {
        attacks.push([o.id, o.target]);
        if (!has(a, "VIGILANCE")) home--;
      }
    }
    return { submitAttackers: { attacks } };
  }

  private block(
    q: Extract<PendingChoice, { choiceType: "DECLARE_BLOCKERS" }>, cards: Map<string, CardView>, life: number, me: string,
  ): Answer {
    const attackers = new Map<string, { id: Integer; card: CardView; by: Integer[] }>();
    for (const [, ids] of q.payload.blockers) for (const id of ids) {
      const card = cards.get(obj(id));
      if (card) attackers.set(obj(id), { id, card, by: [] });
    }
    const incoming = () => [...cards.values()].filter((c) => combat(c)?.attacking === me && !attackers.get(c.objectId)?.by.length)
      .reduce((n, c) => n + power(c), 0);
    const free = new Map(q.payload.blockers.map(([id, ids]) => [id, ids] as const));
    const assign = (blocker: Integer, a: { by: Integer[] }) => {
      a.by.push(blocker);
      free.delete(blocker);
    };
    const wins = (b: CardView, a: CardView) => power(b) >= toughness(a) || has(b, "DEATHTOUCH");
    const dies = (b: CardView, a: CardView) => !has(b, "INDESTRUCTIBLE") && (power(a) >= toughness(b) || has(a, "DEATHTOUCH")) &&
      !(has(b, "FIRST_STRIKE") && wins(b, a));
    const order = [...attackers.values()].sort((x, y) => worth(y.card) - worth(x.card));
    for (const a of order) {
      if (has(a.card, "MENACE") || this.slips(0.3)) continue;
      const choices = [...free].filter(([, ids]) => ids.includes(a.id)).map(([id]) => ({ id, card: cards.get(obj(id))! })).filter((x) => x.card)
        .map((x) => {
          const kill = wins(x.card, a.card) && !has(a.card, "INDESTRUCTIBLE");
          const lost = dies(x.card, a.card);
          return { ...x, value: (kill ? worth(a.card) : 0) - (lost ? worth(x.card) : 0) + (!lost ? 1 + power(a.card) * 0.4 : 0) };
        }).sort((x, y) => y.value - x.value);
      if (choices[0]?.value > 0.4) assign(choices[0].id, a);
    }
    // Chump only to survive.
    for (const a of order.sort((x, y) => power(y.card) - power(x.card))) {
      if (incoming() < life) break;
      if (a.by.length || has(a.card, "MENACE")) continue;
      const cheap = [...free].filter(([, ids]) => ids.includes(a.id)).map(([id]) => ({ id, card: cards.get(obj(id))! }))
        .sort((x, y) => worth(x.card) - worth(y.card))[0];
      if (cheap) assign(cheap.id, a);
    }
    const blocks = [...attackers.values()].flatMap((a) => a.by.map((b): [Integer, Integer[]] => [b, [a.id]]));
    return { submitBlockers: { blocks } };
  }
}
