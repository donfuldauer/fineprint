// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  RulesEngine, choiceAdvice, demoStack,
  type Answer, type GameOver, type Integer, type PendingChoice,
} from "@fineprint/wasm";
import { Bot } from "./bot";
import type { DomainEvent, Frame, HostApi, MatchRequest, Preferences } from "./protocol";

const seatId = (n: Integer) => "PLAYER_" + n;
/** Events worth a moment on stage. Anything else is folded into the next one. */
const VISIBLE = new Set([
  "ZoneChangedEvent", "TokenCreatedEvent", "SpellCastEvent", "StackResolvedEvent", "AttackDeclaredEvent",
  "BlockDeclaredEvent", "DamageDealtEvent", "LifeChangedEvent", "CountersChangedEvent", "TriggerPutOnStackEvent",
  "TriggerRemovedEvent", "TransformEvent", "ControlChangedEvent", "AttachmentChangedEvent", "CardsDrawnEvent",
  "PlayerLeftGameEvent", "CardRevealedEvent", "MergeEvent", "MeldEvent", "FaceDownRevealedEvent", "ShortcutAppliedEvent",
]);
const LIMIT = 100_000;

/** Trusted in-process match host (REQ-NET-001). Runs inside a worker, also in Node for tests. */
export class MatchHost implements HostApi {
  private engine?: RulesEngine;
  private session: Integer = 0;
  private players: Integer[] = [];
  private bots = new Map<Integer, Bot>();
  private humans = new Set<Integer>();
  private viewer: Integer | null = null;
  private prefs: Preferences = { autoPass: true, autoTap: true };
  private seed = 0n;
  private seq = 0;
  private decisions = 0;
  private over: GameOver | null = null;
  private pending: PendingChoice | null = null;
  private casting: { object: string; chooser: Integer } | null = null;
  /** Several people share this device, for the whole match. */
  private shared = false;
  private events: DomainEvent[] = [];
  /** The same moments as a spectator sees them. */
  private public: DomainEvent[] = [];

  load(database: Uint8Array) {
    const engine = new RulesEngine();
    const report = engine.registerCardDatabase(database);
    if (report.rejected.length) {
      engine.free();
      throw new Error(report.rejected[0].cardDefId + ": " + report.rejected[0].reason);
    }
    this.engine?.free();
    this.engine = engine;
    return { formats: engine.getFormats().map((f) => ({ id: f.formatId, min: f.players.min, max: f.players.max })) };
  }

  checkDeck(format: string, deck: MatchRequest["decks"][number]) {
    const engine = this.need();
    const preset = engine.getFormats().find((f) => f.formatId === format);
    if (!preset) throw new Error("Choose an available format.");
    const result = engine.validateDeck(deck, { ...preset, banlistRef: null });
    const message = (issue: Record<string, unknown>) => String(issue.message ?? issue.code);
    return { valid: result.valid, errors: result.errors.map(message), warnings: result.warnings.map(message) };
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
    this.session = engine.createMatch({ format, decks: request.decks, startingPlayer: null }, request.seed);
    this.players = engine.getPlayers(this.session);
    this.seed = request.seed;
    this.prefs = request.preferences;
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
    if (q.choiceType !== "PRIORITY_ACTION" || !this.prefs.autoPass || !q.payload.canPass) return null;
    const engine = this.need();
    const window = choiceAdvice(engine, this.session, q.chooser, q.requestId).passWindow;
    if (window === "empty" || window === "mana") return "passPriority";
    const view = engine.getPlayerView(this.session, q.chooser);
    const me = seatId(q.chooser);
    const top = view.zones.stack[0];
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
    this.submit(q, response);
    if (typeof response === "object" && "initiateCast" in response && this.pending)
      this.casting = { object: "OBJ_" + response.initiateCast.object, chooser: q.chooser };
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
      const { payment } = choiceAdvice(this.need(), this.session, chooser, q.requestId);
      if (!payment) return;
      this.submit(q, payment);
    }
  }

  /**
   * Takes back an announced spell (CR 734.1). The engine rolls back at the payment step, so
   * open questions are answered with anything legal first. Nothing of the detour is shown.
   */
  cancel(): Frame {
    const chooser = this.casting?.chooser;
    if (chooser === undefined) throw new Error("Nothing to cancel.");
    const shown = this.events.length, open = this.public.length;
    for (let i = 0; i < 12; i++) {
      const q = this.pending;
      if (!q || q.chooser !== chooser) break;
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
      if (!ok) throw new Error("This spell can no longer be taken back.");
    }
    this.events.length = shown;
    this.public.length = open;
    this.casting = null;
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

  legal(response: Answer): boolean {
    const q = this.pending;
    if (!q || q.chooser !== this.viewer) return false;
    return this.need().explainLegality(this.session, q.chooser, { requestId: q.requestId, response }).legal;
  }
  preferences(p: Preferences) {
    this.prefs = p;
  }
  replay() {
    return this.need().exportReplayLog(this.session);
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
    return {
      seq: ++this.seq,
      view: engine.getPlayerView(this.session, this.audience()),
      stack: demoStack(engine, this.session, this.audience()),
      events,
      mode,
      chooser: q ? seatId(q.chooser) : null,
      pending: mode === "human" ? q : null,
      advice: mode === "human" && q ? choiceAdvice(engine, this.session, q.chooser, q.requestId) : null,
      over: this.over,
      casting: this.casting?.object ?? null,
      canCancel: this.casting !== null && mode === "human",
      decisions: this.decisions,
    };
  }
}
