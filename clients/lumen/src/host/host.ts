// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  RulesEngine, choiceAdvice, demoStack,
  type Answer, type CardView, type ChoiceAdvice, type GameOver, type ImportStep, type Integer, type ManaCost, type PendingChoice, type View,
} from "@fineprint/wasm";
import { Bot } from "./bot";
import { freeTap, partOf, sameEntry, sameTriggers } from "./taps";
import type { CardGaps, DeckCheck, DeckIssue, DomainEvent, Frame, HostApi, LoadStep, MatchRequest, PaymentPreview, Preferences, Verdict } from "./protocol";

const seatId = (n: Integer) => "PLAYER_" + n;
/** Events worth a moment on stage. Anything else is folded into the next one. */
const VISIBLE = new Set([
  "ZoneChangedEvent", "TokenCreatedEvent", "SpellCastEvent", "StackResolvedEvent", "AttackDeclaredEvent",
  "BlockDeclaredEvent", "DamageDealtEvent", "LifeChangedEvent", "CountersChangedEvent", "TriggerPutOnStackEvent",
  "TriggerRemovedEvent", "TransformEvent", "ControlChangedEvent", "AttachmentChangedEvent", "CardsDrawnEvent",
  "PlayerLeftGameEvent", "CardRevealedEvent", "MergeEvent", "MeldEvent", "FaceDownRevealedEvent", "ShortcutAppliedEvent",
  "DieRolledEvent", "CoinFlippedEvent", "VoteCastEvent",
]);
const LIMIT = 100_000;
/** One engine call of an import aims at this time, in milliseconds. */
const SLICE = 50;
const MOST_CARDS = 1 << 20;
/** Rounds of passes in a proposal. The engine drops those that the turn has no use for. */
const ROUNDS = 16;
const LONGEST_PROPOSAL = 256;
const MANA: Record<string, keyof ManaCost> = {
  W: "white", U: "blue", B: "black", R: "red", G: "green", C: "colorless", S: "snow",
};

/** The mana part of a locked cost, or null when it has none or holds a symbol that has no fixed price. */
export function manaPart(lockedTotal: string): ManaCost | null {
  const cost: ManaCost = {};
  let sum = 0;
  for (const [, symbol] of lockedTotal.matchAll(/\{([^{}]*)\}/g)) {
    const key = /^\d{1,6}$/.test(symbol) ? "generic" : Object.hasOwn(MANA, symbol) ? MANA[symbol] : null;
    if (!key) return null;
    const n = key === "generic" ? Number(symbol) : 1;
    cost[key] = Number(cost[key] ?? 0) + n;
    sum += n;
  }
  return sum ? cost : null;
}
/** Missing keys take their defaults. */
const complete = (p: Partial<Preferences>): Preferences => ({
  autoPass: p.autoPass ?? true, autoTap: p.autoTap ?? true, orderGraveyard: p.orderGraveyard ?? false,
  stopOwnSpell: p.stopOwnSpell ?? false, stopEndStep: p.stopEndStep ?? false,
});
/** Every mode list in a part of a card definition, as the ids of its modes. */
function modeLists(value: unknown, into: string[][] = []): string[][] {
  if (Array.isArray(value)) for (const v of value) modeLists(v, into);
  else if (value && typeof value === "object") {
    const { modes } = value as { modes?: unknown };
    if (Array.isArray(modes) && modes.length && modes.every((m) => typeof m?.id === "string")) into.push(modes.map((m) => m.id));
    for (const v of Object.values(value)) modeLists(v, into);
  }
  return into;
}
/** Where the chosen modes stand in their list. Mode ids are opaque, and only unique within one list. */
export function modePlaces(definition: unknown, abilityId: string | null, chosen: readonly string[]): [number, number][] {
  const lists = modeLists((abilityId === null ? null : partOf(definition, abilityId)) ?? definition)
    .filter((ids) => chosen.every((id) => ids.includes(id)));
  return lists.length === 1 ? chosen.map((id) => [lists[0].indexOf(id), lists[0].length]) : [];
}
/** Ids of every object the view names. */
function named(value: unknown, into = new Set<string>()): Set<string> {
  if (Array.isArray(value)) for (const v of value) named(v, into);
  else if (value && typeof value === "object") {
    const { objectId, cardDefId } = value as Record<string, unknown>;
    if (typeof objectId === "string") { if (cardDefId) into.add(objectId); }
    else for (const v of Object.values(value)) named(v, into);
  }
  return into;
}
/** A player's mana in a form that can be compared. */
const poolOf = (view: View, seat: string) => JSON.stringify(
  (view.players.find((p) => p.playerId === seat)?.manaPool ?? []).filter((m) => Number(m.amount) > 0)
    .map((m) => [m.color, String(m.amount), [...(m.restrictions ?? [])].sort()]).map((m) => JSON.stringify(m)).sort(),
);
/** What must be as before for a take-back to count. */
interface Before { stack: number; hand: number; pool: string }

/** Trusted in-process match host (REQ-NET-001). Runs inside a worker, also in Node for tests. */
export class MatchHost implements HostApi {
  private engine?: RulesEngine;
  /** The engine that an import fills, with the number of cards for its next call. */
  private filling?: { engine: RulesEngine; at: ImportStep; budget: number };
  private session: Integer = 0;
  private players: Integer[] = [];
  private bots = new Map<Integer, Bot>();
  private humans = new Set<Integer>();
  private viewer: Integer | null = null;
  private prefs: Preferences = complete({});
  private seed = 0n;
  private seq = 0;
  private decisions = 0;
  private over: GameOver | null = null;
  private pending: PendingChoice | null = null;
  private casting: { object: string; chooser: Integer; before: Before } | null = null;
  /** Several people share this device, for the whole match. */
  private shared = false;
  private events: DomainEvent[] = [];
  /** The same moments as a spectator sees them. */
  private public: DomainEvent[] = [];

  load(database: Uint8Array) {
    let at = this.begin(database, null);
    while (at.step !== "DONE") at = this.work(Infinity);
    return { formats: at.formats! };
  }

  // REQ-API-002. The new cards go into an engine of their own, so the current ones stay usable.
  begin(database: Uint8Array, receipt: string | null, update?: Uint8Array): LoadStep {
    this.drop();
    const engine = new RulesEngine();
    try {
      let at = engine.beginCardDatabase(database, { receipt, omitAccepted: true });
      const changes = update && (at = engine.updateCardDatabase(update)).update;
      this.filling = { engine, at, budget: 1 };
      if (!changes) return this.progress(at);
      const news = changes.replaced + changes.added > 0;
      return { ...this.progress(at), update: changes, ...(news ? { database: engine.pendingCardDatabase() } : {}) };
    } catch (error) {
      engine.free();
      throw error;
    }
  }

  work(milliseconds: number): LoadStep {
    const job = this.filling;
    if (!job) throw new Error("No import is running.");
    const start = performance.now();
    try {
      for (let from = start; job.at.step !== "DONE";) {
        const { step } = job.at;
        job.at = job.engine.continueCardDatabase(job.budget);
        const now = performance.now(), took = now - from;
        from = now;
        // Cards take a different time in every step.
        job.budget = job.at.step !== step ? 1
          : Math.max(1, Math.min(MOST_CARDS, job.budget * 8, took > 0 ? Math.floor(job.budget * SLICE / took) : Infinity));
        if (now - start >= milliseconds) break;
      }
      if (job.at.step !== "DONE") return this.progress(job.at);
      const [bad] = job.at.report?.rejected ?? [];
      if (bad) throw new Error(bad.cardDefId + ": " + bad.reason);
      const formats = job.engine.getFormats().map((f) => ({ id: f.formatId, min: f.players.min, max: f.players.max, size: f.deck.minMain }));
      this.engine?.free();
      this.engine = job.engine;
      this.filling = undefined;
      return { ...this.progress(job.at), formats, receipt: job.at.receipt, aside: job.at.setAside?.length ?? 0 };
    } catch (error) {
      this.drop();
      throw error;
    }
  }
  private drop() {
    this.filling?.engine.free();
    this.filling = undefined;
  }
  private progress({ step, done, total, steps }: ImportStep): LoadStep {
    return { step, done, total, steps };
  }

  gaps(ids: string[]): Record<string, CardGaps> {
    const engine = this.need(), gaps: Record<string, CardGaps> = {};
    for (const id of new Set(ids)) for (const row of engine.getCardSupportReport({ cardDefId: id })) {
      if (row.cardDefId !== id || (row.status !== "UNSUPPORTED" && row.status !== "PARTIAL")) continue;
      gaps[id] = { status: row.status, knownGaps: row.knownGaps, residue: row.residue, faults: row.faults };
    }
    return gaps;
  }

  kinds(printed: Record<string, string[]>): Record<string, string> {
    const engine = this.need(), kinds: Record<string, string> = {};
    for (const [id, words] of Object.entries(printed)) {
      let known: string[] = [];
      try {
        known = (engine.getCardDefinition(id) as unknown as { faces: { subtypes?: string[] }[] }).faces[0]?.subtypes ?? [];
      } catch { /* A card that only the deck file has. */ }
      const ours = known.filter((k) => !words.includes(k)), theirs = words.filter((w) => !known.includes(w));
      // Two of them could be meant either way.
      if (ours.length === 1 && theirs.length === 1) kinds[ours[0]] ??= theirs[0];
    }
    return kinds;
  }

  catalog() {
    return this.need().getCardCatalog();
  }

  checkDeck(format: string, deck: MatchRequest["decks"][number]): DeckCheck {
    const engine = this.need();
    const preset = engine.getFormats().find((f) => f.formatId === format);
    if (!preset) throw new Error("Choose an available format.");
    const result = engine.validateDeck(deck, { ...preset, banlistRef: null });
    const errors = result.errors as unknown as DeckIssue[], warnings = result.warnings as unknown as DeckIssue[];
    const ids = [...deck.main, ...deck.sideboard].map((e) => e.cardDefId).concat(deck.commandZone ?? []);
    for (const issue of [...errors, ...warnings]) if (issue.cardDefId) ids.push(issue.cardDefId);
    return { valid: result.valid, errors, warnings, gaps: this.gaps(ids) };
  }

  valid(format: string, decks: MatchRequest["decks"]): boolean {
    const engine = this.need();
    const preset = engine.getFormats().find((f) => f.formatId === format);
    try {
      return !!preset && decks.every((d) => engine.validateDeck(d, { ...preset, banlistRef: null }).valid);
    } catch {
      return false;
    }
  }

  create(request: MatchRequest): Frame {
    const engine = this.need();
    const preset = engine.getFormats().find((f) => f.formatId === request.format);
    if (!preset) throw new Error("Unknown format " + request.format);
    // Local decks come without an external ban list.
    const format = { ...preset, banlistRef: null };
    request.decks.forEach((deck, i) => {
      const result = engine.validateDeck(deck, format);
      if (!result.valid)
        throw new Error("The deck of player " + (i + 1) + " is not legal here: " +
          JSON.stringify(result.errors[0], (_k, v) => (typeof v === "bigint" ? String(v) : v)));
    });
    this.session = engine.createMatch({ format, decks: request.decks, startingPlayer: request.first == null ? null : BigInt(request.first + 1) }, request.seed);
    this.players = engine.getPlayers(this.session);
    this.seed = request.seed;
    this.prefs = complete(request.preferences);
    this.bots.clear();
    this.humans.clear();
    this.players.forEach((p, i) => {
      const seat = request.seats[i];
      if (seat.human) this.humans.add(p);
      else this.bots.set(p, new Bot(engine, p, seat.difficulty, Number(BigInt.asUintN(32, request.seed)) + i * 977));
    });
    this.shared = this.humans.size > 1;
    this.viewer = this.humans.size === 1 ? [...this.humans][0] : null;
    this.over = null;
    this.casting = null;
    this.events = [];
    this.public = [];
    this.seq = this.decisions = 0;
    this.pending = engine.getPendingChoice(this.session);
    return this.frame();
  }

  private need() {
    if (!this.engine) throw new Error("No card database is loaded.");
    return this.engine;
  }
  private audience() {
    return this.viewer ?? "SPECTATOR";
  }
  private isHuman(q: PendingChoice) {
    return this.humans.has(q.chooser);
  }

  private submit(q: PendingChoice, response: Answer) {
    if (++this.decisions > LIMIT) throw new Error("The match passed the safety limit of " + LIMIT + " decisions.");
    const step = this.need().submitAction(this.session, q.chooser, { requestId: q.requestId, response });
    this.accept(step.pending, step.gameOver);
  }
  private accept(pending: PendingChoice | null, over: GameOver | null) {
    this.events.push(...this.need().getDomainEvents(this.session, this.audience()));
    if (this.shared) this.public.push(...this.need().getDomainEvents(this.session, "SPECTATOR"));
    this.pending = pending;
    this.over = over ?? null;
    if (this.casting && (over || !pending || pending.choiceType === "PRIORITY_ACTION" || pending.chooser !== this.casting.chooser))
      this.casting = null;
  }

  /** One automatic decision. Returns false when a person must act. */
  private auto(): boolean {
    const q = this.pending;
    if (!q || this.over) return false;
    const bot = this.bots.get(q.chooser);
    if (bot) {
      const answers = bot.answers(this.session, q);
      for (const answer of answers) {
        try {
          this.submit(q, answer);
          return true;
        } catch {
          // The engine is the judge. Fall through to a plainer answer.
        }
      }
      const step = this.need().demoBotStep(this.session, BigInt.asUintN(64, ~this.seed));
      this.decisions++;
      this.accept(step.pending, step.gameOver);
      return true;
    }
    const answer = this.obvious(q);
    if (!answer) return false;
    this.submit(q, answer);
    return true;
  }

  /** Decisions that hold no choice, and passes the player asked to skip. */
  private obvious(q: PendingChoice): Answer | null {
    if (q.choiceType === "DECLARE_ATTACKERS" && !q.payload.attackers.some(([, t]) => t.length))
      return { submitAttackers: { attacks: [] } };
    if (q.choiceType === "DECLARE_BLOCKERS" && !q.payload.blockers.some(([, a]) => a.length))
      return { submitBlockers: { blocks: [] } };
    // The order in a graveyard rarely matters, so it is only asked for on request.
    if (q.choiceType === "ORDER_CARDS" && !this.prefs.orderGraveyard
      && q.payload.destinations.length === 1 && q.payload.destinations[0] === "Graveyard") return q.defaultOnTimeout;
    // Nothing fits, and nothing has to.
    if (q.choiceType === "CHOOSE_TARGETS" && q.payload.slots.every((s) => !s.legal.length && !s.current.length && Number(s.min) === 0))
      return { selectTargets: { targets: q.payload.slots.map(() => []) } };
    if (q.choiceType === "SELECT_OBJECTS_FROM_ZONE" && !q.payload.candidates.length && Number(q.min) === 0)
      return { submitObjectSelection: { objects: [] } };
    if (q.choiceType === "ORDER_SIMULTANEOUS_TRIGGERS") {
      const { battlefield } = this.need().getPlayerView(this.session, q.chooser).zones;
      const card = (id: string) => battlefield.find((c) => c.objectId === id && !c.status?.faceDown)?.cardDefId;
      return sameTriggers(q.payload.triggers, card) ? { orderTriggers: { order: q.payload.triggers.map((_, i) => i) } } : null;
    }
    const only = this.single(q);
    if (only) return only;
    if (q.choiceType !== "PRIORITY_ACTION" || !this.prefs.autoPass || !q.payload.canPass) return null;
    const engine = this.need();
    const view = engine.getPlayerView(this.session, q.chooser);
    const me = seatId(q.chooser);
    // Passing would lose the mana the player just made.
    if (view.players.find((p) => p.playerId === me)?.manaPool.some((m) => m.amount > 0)) return null;
    const top = view.zones.stack[0];
    if (this.prefs.stopOwnSpell && top?.controllerId === me) return null;
    if (this.prefs.stopEndStep && view.turnInfo.step === "END") return null;
    const window = choiceAdvice(engine, this.session, q.chooser, q.requestId).passWindow;
    if (window === "empty" || window === "mana") return "passPriority";
    // Let my own spell resolve. Anything of an opponent is worth a pause.
    if (top) return top.controllerId === me ? "passPriority" : null;
    const { step, phase, activePlayerId } = view.turnInfo;
    const mine = activePlayerId === me;
    const combat = view.zones.battlefield.some((c) => (c.combatState as { attacking: string | null } | undefined)?.attacking);
    if (mine) {
      if (phase === "PRECOMBAT_MAIN" || phase === "POSTCOMBAT_MAIN") return null;
      if (step === "DECLARE_BLOCKERS" && combat) return null;
    } else if ((step === "DECLARE_ATTACKERS" && combat) || step === "END") return null;
    return "passPriority";
  }

  /** The answer to a question that offers a single one. */
  private single(q: PendingChoice): Answer | null {
    switch (q.choiceType) {
      // A card was asked for, and there is none.
      case "CHOOSE_OPTIONAL_TRIGGER": return Number(q.max) === 0 ? "no" : null;
      case "CHOOSE_MODES":
        return q.payload.labels.length === 1 && Number(q.min) === 1 && Number(q.max) === 1 && !q.payload.modeCosts[0] ? { selectModes: { modes: [0] } } : null;
      case "CHOOSE_TARGETS": {
        // All that there is has to be a target. A spell shows it, since it can still be taken back.
        const [slot, ...more] = q.payload.slots, count = slot?.legal.length ?? 0;
        return !this.casting && !q.payload.mayKeepIllegal && !more.length && count && Number(slot.min) === count && Number(slot.max) === count
          ? { selectTargets: { targets: [slot.legal] } } : null;
      }
      case "CHOOSE_PLAYER": return q.payload.players.length === 1 && Number(q.min) === 1 ? { submitPlayer: { player: q.payload.players[0] } } : null;
      case "CHOOSE_REPLACEMENT_EFFECT": return sameEntry(q.payload.event, q.payload.effects) ? { selectReplacement: { index: 0 } } : null;
      case "CHOOSE_COSTS_AND_X": {
        // The way to cast the spell was picked with the action, and nothing else is open.
        const { alternativeCosts, additionalCosts, xRange, symbolSlots, harmonizeCandidates } = q.payload, own = q.defaultOnTimeout;
        return alternativeCosts.length === 1 && !additionalCosts.length && !xRange && !symbolSlots.length && !harmonizeCandidates.length
          && typeof own === "object" && "configureCosts" in own && own.configureCosts.alternative !== null ? own : null;
      }
      default: return null;
    }
  }

  next(): Frame {
    const start = performance.now();
    for (let i = 0; i < 64; i++) {
      if (!this.auto()) break;
      if (this.events.some((e) => VISIBLE.has(e.type))) break;
      if (performance.now() - start > 400) break;
    }
    return this.frame();
  }

  answer(response: Answer): Frame {
    const q = this.pending;
    if (!q || !this.isHuman(q) || q.chooser !== this.viewer) throw new Error("No decision is waiting for you.");
    const cast = typeof response === "object" && "initiateCast" in response ? response.initiateCast : null;
    const before = cast && this.position(q.chooser);
    this.submit(q, response);
    if (cast && before && this.pending) this.casting = { object: "OBJ_" + cast.object, chooser: q.chooser, before };
    this.settlePayment(q.chooser);
    return this.frame();
  }

  // REQ-CAST-001. The engine proposes at most one round of taps and one payment for a
  // spell. Anything it cannot plan stays with the player.
  private settlePayment(chooser: Integer) {
    if (!this.prefs.autoTap) return;
    for (let round = 0; round < 3; round++) {
      const q = this.pending;
      if (q?.choiceType !== "PAY_MANA_AND_COSTS" || q.chooser !== chooser || q.payload.optional) return;
      const payment = choiceAdvice(this.need(), this.session, chooser, q.requestId).payment ?? this.landPayment(q);
      if (!payment) return;
      this.submit(q, payment);
    }
  }
  /** The taps of a payment when all of them are lands that cost nothing else. Anything with a price stays with the player. */
  private landPayment(q: PendingChoice): Answer | null {
    if (q.choiceType !== "PAY_MANA_AND_COSTS" || q.payload.methods.length || !q.payload.cancellable) return null;
    const plan = this.preview(q);
    if (!plan || typeof plan.answer !== "object" || !("payCosts" in plan.answer)) return null;
    const engine = this.need(), { battlefield } = engine.getPlayerView(this.session, q.chooser).zones;
    const free = plan.answer.payCosts.mana_abilities.every(([source, ability]) => {
      const c = battlefield.find((o) => o.objectId === "OBJ_" + source), types = c?.evaluatedCharacteristics?.cardTypes ?? [];
      // A creature that taps can't attack or block, so that is the player's choice.
      return !!c?.cardDefId && types.includes("LAND") && !types.includes("CREATURE")
        && freeTap(ability.startsWith("intrinsic:") ? null : engine.getCardDefinition(c.cardDefId), ability);
    });
    return free ? plan.answer : null;
  }

  private position(chooser: Integer): Before {
    const view = this.need().getPlayerView(this.session, chooser), seat = seatId(chooser);
    return { stack: view.zones.stack.length, hand: view.zones.hands[seat]?.length ?? 0, pool: poolOf(view, seat) };
  }

  /**
   * Takes back an announced spell (CR 734.1). The engine rolls back at the payment step, so
   * open questions are answered with anything legal first. Nothing of the detour is shown.
   * If the position is not as before, the frame says so and shows everything that happened.
   */
  cancel(): Frame {
    if (!this.casting) throw new Error("Nothing to cancel.");
    const { chooser, before } = this.casting;
    const shown = this.events.length, open = this.public.length;
    for (let i = 0; i < 12; i++) {
      const q = this.pending;
      // With priority there is nothing left to roll back, and the default would pass.
      if (!q || q.chooser !== chooser || q.choiceType === "PRIORITY_ACTION") break;
      if (q.choiceType === "PAY_MANA_AND_COSTS" && q.payload.cancellable) {
        this.submit(q, "cancelAndRollback");
        break;
      }
      const options: Answer[] = [q.defaultOnTimeout];
      if (q.choiceType === "CHOOSE_TARGETS")
        options.unshift({ selectTargets: { targets: q.payload.slots.map((s) => s.legal.slice(0, Number(s.min))) } });
      const ok = options.some((answer) => {
        try {
          this.submit(q, answer);
          return true;
        } catch {
          return false;
        }
      });
      if (!ok) break;
    }
    const now = this.position(chooser), q = this.pending;
    const back = now.stack === before.stack && now.hand === before.hand
      && ((q?.choiceType === "PRIORITY_ACTION" && q.chooser === chooser) || now.pool === before.pool);
    if (!back) return { ...this.frame(), notCancelled: true };
    this.events.length = shown;
    this.public.length = open;
    this.casting = null;
    return this.frame();
  }

  /** Only in the player's own turn with an empty stack, so that nobody gives up a turn or an answer by it. */
  private canPassTurn(q: PendingChoice, view: View) {
    return q.choiceType === "PRIORITY_ACTION" && q.payload.canPass && q.payload.canProposeShortcut
      && view.turnInfo.activePlayerId === seatId(q.chooser) && !view.zones.stack.length;
  }
  passTurn(): Frame {
    const q = this.pending, engine = this.need();
    if (!q || !this.isHuman(q) || q.chooser !== this.viewer) throw new Error("No decision is waiting for you.");
    const view = engine.getPlayerView(this.session, q.chooser);
    if (!this.canPassTurn(q, view)) throw new Error("The rest of the turn can't be passed now.");
    const seats = view.players.filter((p) => p.inGame).map((p) => p.playerId), at = seats.indexOf(seatId(q.chooser));
    const round = [...seats.slice(at), ...seats.slice(0, at)].map((seat) => BigInt(seat.replace("PLAYER_", "")));
    const rounds = Math.min(ROUNDS, Math.floor(LONGEST_PROPOSAL / round.length));
    const sequence = Array.from({ length: rounds }, () => round).flat().map((player) => ({ player, response: "passPriority" as const }));
    const step = engine.proposeShortcut(this.session, q.chooser, { sequence, until: "END_OF_TURN" });
    this.decisions++;
    this.accept(step.pending, step.gameOver);
    return this.frame();
  }

  reveal(): Frame {
    if (this.pending && this.isHuman(this.pending)) this.viewer = this.pending.chooser;
    return this.frame();
  }

  concede(): Frame {
    const seat = this.viewer ?? (this.pending && this.isHuman(this.pending) ? this.pending.chooser : null);
    if (seat === null) throw new Error("Only a seated player can concede.");
    const step = this.need().concede(this.session, seat);
    this.humans.delete(seat);
    // A shared table goes on without the seat, which only watches from here.
    this.viewer = null;
    this.casting = null;
    this.accept(step.pending ?? this.need().getPendingChoice(this.session), step.gameOver);
    return this.frame();
  }

  legal(response: Answer): Verdict {
    const q = this.pending;
    if (!q || q.chooser !== this.viewer) return { legal: false, failures: [], redacted: false, invalidChoice: false };
    const { legal, failures, redacted, invalidChoice } =
      this.need().explainLegality(this.session, q.chooser, { requestId: q.requestId, response });
    return { legal, failures, redacted, invalidChoice };
  }
  preferences(p: Partial<Preferences>) {
    this.prefs = complete(p);
  }
  replay() {
    return this.need().exportReplayLog(this.session);
  }

  /**
   * The cards a decision lets its chooser look at (REQ-CORE-004). `shown` comes from the engine, which
   * tells the chooser only what they may know. Of a library only candidates of this request count, never
   * a face-down card. For an order, the chooser must know the card already.
   */
  private revealed(q: PendingChoice, view: View, shown: ChoiceAdvice["shown"]): Record<string, CardView> {
    const out: Record<string, CardView> = Object.fromEntries(shown.map(({ card }) => [card.objectId, card]));
    const ids = q.choiceType === "SELECT_OBJECTS_FROM_ZONE" ? q.payload.candidates
      : q.choiceType === "ORDER_CARDS" ? q.payload.cards : null;
    if (!ids?.length) return out;
    const known = named(view.zones);
    const wanted = ids.map((n) => "OBJ_" + n).filter((id) => !known.has(id) && !out[id]);
    if (!wanted.length) return out;
    const { libraries } = this.need().getOmniscientState(this.session).zones;
    const cards = new Map<string, { card: CardView; owner: string }>();
    for (const [owner, list] of Object.entries(libraries)) if (Array.isArray(list)) for (const card of list) cards.set(card.objectId, { card, owner });
    const copies = new Map<string, string[]>();
    for (const id of wanted) {
      const found = cards.get(id);
      if (!found || found.card.status?.faceDown !== false) continue;
      if (q.choiceType === "ORDER_CARDS") {
        const { owner } = found;
        if (!copies.has(owner)) {
          const list = view.zones.libraries[owner]?.knownContents;
          copies.set(owner, Array.isArray(list) ? [...list] : []);
        }
        const left = copies.get(owner)!, at = left.indexOf(found.card.cardDefId ?? "");
        if (at < 0) continue;
        left.splice(at, 1);
      }
      out[id] = found.card;
    }
    return out;
  }
  /** Cards that lie where the candidates do but can't be chosen, such as the rest of a hand the player looks at. */
  private beside(q: PendingChoice, shown: ChoiceAdvice["shown"]): string[] {
    if (q.choiceType !== "SELECT_OBJECTS_FROM_ZONE") return [];
    const asked = new Set(q.payload.candidates.map((n) => "OBJ_" + n)), place = (s: (typeof shown)[number]) => s.zone + s.card.ownerId;
    const zones = new Set(shown.filter((s) => asked.has(s.card.objectId)).map(place));
    return shown.filter((s) => zones.has(place(s)) && !asked.has(s.card.objectId)).map((s) => s.card.objectId);
  }
  /** Where the offered modes stand on their card. The engine names them by id and leaves out those that can't be chosen. */
  private offeredModes(q: PendingChoice, view: View): [number, number][] {
    if (q.choiceType !== "CHOOSE_MODES") return [];
    const z = view.zones, asking = [this.casting?.object, q.reason.source === null ? undefined : "OBJ_" + q.reason.source];
    const all = [...z.stack, ...z.battlefield, ...z.command, ...z.exile, ...Object.values(z.graveyards).flat(), ...Object.values(z.hands).flat()];
    const card = asking.map((id) => id && all.find((c) => "objectId" in c && c.objectId === id)?.cardDefId).find(Boolean);
    if (!card) return [];
    const places = modePlaces(this.need().getCardDefinition(card), null, q.payload.labels);
    return places;
  }
  /** What the view tells about chosen modes, as places in the lists of their cards. */
  private modes(view: View, stack: ReturnType<typeof demoStack>): Record<string, [number, number][]> {
    const out: Record<string, [number, number][]> = {};
    view.zones.stack.forEach((entry, i) => {
      const told = entry.announcement;
      if (!told?.modes.length) return;
      const source = stack[i]?.source;
      const card = entry.cardDefId ?? [...view.zones.battlefield, ...view.zones.command, ...view.zones.exile, ...Object.values(view.zones.graveyards).flat()]
        .find((c) => c.objectId === source)?.cardDefId;
      const places = card ? modePlaces(this.need().getCardDefinition(card), told.abilityId, told.modes) : [];
      if (places.length) out[entry.objectId] = places;
    });
    return out;
  }
  /** Taps that pay the cost in one click. Only shown: the player decides (REQ-CAST-001). */
  private preview(q: PendingChoice): PaymentPreview | null {
    if (q.choiceType !== "PAY_MANA_AND_COSTS") return null;
    const cost = manaPart(q.payload.lockedTotal);
    if (!cost) return null;
    try {
      const engine = this.need();
      for (const { activations } of engine.previewAutoTap(this.session, q.chooser, cost)) {
        if (!activations.length) continue;
        const answer: Answer = {
          payCosts: { auto_pay: q.payload.autoPay, methods: [], mana_abilities: activations.map((a) => [a.source, a.abilityId]) },
        };
        if (engine.explainLegality(this.session, q.chooser, { requestId: q.requestId, response: answer }).legal)
          return { answer, sources: [...new Set(activations.map((a) => "OBJ_" + a.source))] };
      }
    } catch {
      // Without a plan the player pays by hand.
    }
    return null;
  }

  private frame(): Frame {
    const engine = this.need();
    const q = this.over ? null : this.pending;
    let mode: Frame["mode"] = this.over ? "over" : "auto";
    if (q && this.isHuman(q)) {
      // A shared screen never shows a hand before its owner confirms (REQ-CORE-004).
      if (this.viewer !== q.chooser && !this.obvious(q)) {
        this.viewer = null;
        mode = "handoff";
      } else if (this.viewer === q.chooser && !this.obvious(q)) mode = "human";
    }
    if (this.over && this.shared) this.viewer = null;
    // The next person at a shared screen gets the public events only.
    const events = this.shared && this.viewer === null ? this.public : this.events;
    this.events = [];
    this.public = [];
    const view = engine.getPlayerView(this.session, this.audience());
    const advice = mode === "human" && q ? choiceAdvice(engine, this.session, q.chooser, q.requestId) : null;
    const revealed = mode === "human" && q ? this.revealed(q, view, advice?.shown ?? []) : {};
    const beside = mode === "human" && q ? this.beside(q, advice?.shown ?? []) : [];
    const offered = mode === "human" && q ? this.offeredModes(q, view) : [];
    const paymentPreview = mode === "human" && q && !advice?.payment ? this.preview(q) : null;
    const stack = demoStack(engine, this.session, this.audience());
    const modes = this.modes(view, stack);
    return {
      seq: ++this.seq,
      view,
      stack,
      events,
      mode,
      chooser: q ? seatId(q.chooser) : null,
      pending: mode === "human" ? q : null,
      advice,
      over: this.over,
      casting: this.casting?.object ?? null,
      canCancel: this.casting !== null && mode === "human",
      decisions: this.decisions,
      ...(Object.keys(revealed).length ? { revealed } : {}),
      ...(beside.length ? { beside } : {}),
      ...(offered.length ? { modePlaces: offered } : {}),
      ...(paymentPreview ? { paymentPreview } : {}),
      ...(Object.keys(modes).length ? { modes } : {}),
      ...(mode === "human" && q && this.canPassTurn(q, view) ? { canPassTurn: true as const } : {}),
    };
  }
}
