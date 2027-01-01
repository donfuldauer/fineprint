// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, Quaternion, Raycaster, Vector2, Vector3, type PerspectiveCamera } from "three";
import type { CardView, View } from "@fineprint/wasm";
import type {
  ArrowHandle, ArrowStyle, CardFace, CardObject, Cards, Halo, ManaColor, SleeveId, Sound, StageEvent, Updatable, Vfx,
} from "../contracts";
import type { DomainEvent, Frame } from "../host/protocol";
import type { Stage } from "../stage/stage";
import type { Decision, Loadout } from "../ui/contract";
import { Actor, ease, flat, HIDDEN, pose, Timeline, type Pose } from "./motion";
import { arrange, area, hand, handHit, handPoint, pile, seating, tilt, type Seating, type Slot } from "./layout";
import { faceOf, keywordsOf, type Pack } from "./pack";

type Combat = { attacking: string | null; blocking: string[]; blocked: boolean | null };
const combat = (c: CardView) => (c.combatState ?? { attacking: null, blocking: [], blocked: null }) as Combat;
const LAND_BURST = { W: "holy", U: "frost", B: "smoke", R: "ember", G: "leaf", C: "dust" } as const;
const isType = (c: CardView | undefined, t: string) => !!c?.evaluatedCharacteristics?.cardTypes.includes(t);
const HAND_LIMIT = 24;
const BACK_SCALE = 0.62;

export interface TableDeps {
  stage: Stage;
  cards: Cards;
  vfx: Vfx;
  sound: Sound;
  pack: Pack;
  loadout: Loadout;
  /** World point in front of a seat's portrait. */
  seatPoint(id: string): Vector3;
  react(event: StageEvent): void;
  sleeveOf(seat: string): SleeveId;
  /** The hits have landed, so the new life totals may show. */
  settled(view: View): void;
}
interface Link { from: string; to: string; style: ArrowStyle }

/** The cards of one match in 3D. It turns each frame into motion and then into a resting layout. */
export class Table implements Updatable {
  readonly timeline = new Timeline();
  private readonly actors = new Map<string, Actor>();
  /** Object id to actor key, for every object on stage. */
  private keys = new Map<string, string>();
  private readonly backs = new Map<string, Actor[]>();
  private readonly libraries = new Map<string, Actor[]>();
  private readonly spare: CardObject[] = [];
  private view: View | null = null;
  private seats: Seating = { near: "", far: [], tall: false };
  /** Set before the first frame. Later changes go through `reshape`. */
  tall = false;
  private slots = new Map<string, Slot>();
  private handIds: string[] = [];
  private readonly arrows = new Map<string, { handle: ArrowHandle; link: Link }>();
  private stackLinks: Link[] = [];
  private decision: Decision | null = null;
  private readonly ray = new Raycaster();
  private hovered: string | null = null;
  private lit = new Set<string>();
  private dragged: { id: string; point: Vector3 } | null = null;
  private closed = false;
  focus = -1;
  compact = false;
  readonly stats = { damage: 0, biggest: 0, drawn: 0, fallen: 0, cast: 0 };

  constructor(private readonly deps: TableDeps, private viewer: string | null) {
    deps.stage.add(this);
    deps.stage.add(this.timeline);
  }

  /* ---------------------------------------------------------------- lookup */

  actorOf(id: string): Actor | undefined {
    const key = this.keys.get(id);
    return key === undefined ? undefined : this.actors.get(key);
  }
  object(id: string): CardView | undefined {
    const z = this.view?.zones;
    if (!z) return undefined;
    const all = [z.battlefield, z.stack, z.command, z.exile, ...Object.values(z.graveyards), ...Object.values(z.hands)];
    for (const list of all) for (const c of list) if ("objectId" in c && c.objectId === id) return c as CardView;
    return undefined;
  }
  face(id: string): CardFace | null {
    const c = this.object(id);
    return c ? this.dress(c) : null;
  }
  private dress(c: CardView): CardFace | null {
    // My cosmetics only change my own cards.
    const mine = c.ownerId === this.seats.near && this.viewer !== null;
    return faceOf(c, this.deps.pack, mine ? this.deps.loadout : undefined);
  }
  private point(id: string): Vector3 | null {
    if (id.startsWith("PLAYER_")) return this.deps.seatPoint(id);
    const a = this.actorOf(id);
    return a ? a.position.clone().add(new Vector3(0, 0.14, 0)) : null;
  }
  private mine(seat: string | undefined | null) {
    return seat === this.seats.near;
  }
  private colors(c: CardView | undefined): ManaColor[] {
    const f = c && this.dress(c);
    if (!f) return [];
    return f.colors.length ? f.colors : (f.landColors ?? []).filter((x) => x !== "C");
  }
  private sfx(name: Parameters<Sound["sfx"]>[0], at?: Vector3, gain = 1, delay = 0) {
    this.deps.sound.sfx(name, { pan: at ? Math.max(-0.8, Math.min(0.8, at.x / 9)) : 0, gain, delay });
  }

  /* --------------------------------------------------------------- casting */

  private take(): CardObject {
    const card = this.spare.pop() ?? this.deps.cards.create();
    card.setDissolve(0);
    card.setFlash(0);
    card.setPointer(null);
    card.group.visible = true;
    this.deps.stage.scene.add(card.group);
    return card;
  }
  private actor(sleeve: SleeveId): Actor {
    const actor = new Actor(this.take(), this.timeline);
    actor.card.setSleeve(sleeve);
    return actor;
  }
  private retire(actor: Actor) {
    const { card } = actor;
    actor.castShadows(true);
    card.group.removeFromParent();
    if (this.spare.length < 40) this.spare.push(card);
    else card.dispose();
  }

  /** Where a card seems to come from when it has no actor yet. */
  private origin(c: CardView, zone: string): Pose {
    const from = c.controllerId || c.ownerId;
    if (zone === "hand") return { ...pile(c.ownerId, this.seats, "library"), rotation: HIDDEN.clone() };
    const back = this.backs.get(from)?.at(-1);
    if (back) return back.current();
    return { position: handPoint(from, this.seats), rotation: tilt(), scale: BACK_SCALE };
  }

  /* --------------------------------------------------------------- present */

  /** Plays the change from the last frame to this one and resolves when play may go on. */
  async present(frame: Frame) {
    if (this.closed) return;
    const before = this.view;
    const { view, events } = frame;
    this.seats = seating(view, this.viewer, this.tall);
    if (!before) {
      await this.sync(view, true);
      this.links(frame);
      return;
    }
    const top = before.zones.stack[0];
    const resolved = events.some((e) => e.type === "StackResolvedEvent") ? top : undefined;
    const damage = events.filter((e) => e.type === "DamageDealtEvent");
    if (damage.some((e) => e.combat)) await this.clash(before, damage.filter((e) => e.combat));
    if (resolved) await this.resolve(resolved, view, damage.filter((e) => !e.combat));
    else if (damage.some((e) => !e.combat)) for (const e of damage) if (!e.combat) this.wound(e, null);
    this.lives(before, view);
    await this.depart(before, view);
    await this.sync(view, false, events);
    for (const e of events) {
      if (e.type === "CardsDrawnEvent" && this.mine(String(e.playerId))) this.stats.drawn += Number(e.count ?? 1);
      if (e.type === "CountersChangedEvent") {
        const id = (e.target as { id?: string } | undefined)?.id;
        const at = id && this.point(id);
        if (at) {
          this.deps.vfx.number(at, (Number(e.delta) > 0 ? "+" : "") + Number(e.delta), "buff");
          this.sfx("buff", at);
        }
      }
      if (e.type === "TriggerPutOnStackEvent" && e.sourceId) {
        const at = this.point(String(e.sourceId));
        if (at) this.deps.vfx.shockwave(at, { radius: 1.1, duration: 0.45 });
      }
    }
    this.links(frame);
  }

  private wound(e: DomainEvent, from: Vector3 | null) {
    const id = String((e.target as { id?: string } | undefined)?.id ?? "");
    const at = this.point(id);
    const amount = Number(e.amount ?? 0);
    if (!at) return;
    const direction = from ? at.clone().sub(from).setY(0).normalize() : new Vector3(0, 1, 0);
    this.deps.vfx.impact(at, direction, amount);
    // Portraits count their own losses.
    if (!id.startsWith("PLAYER_")) this.deps.vfx.number(at, "-" + amount, "damage");
    this.sfx(amount >= 4 ? "hit.heavy" : "hit.light", at);
    this.actorOf(id)?.card.setFlash(1, new Color(0xff8866));
    const card = this.actorOf(id)?.card;
    if (card) void this.timeline.run(0.3, (t) => card.setFlash(1 - t, new Color(0xff8866)));
    this.deps.react({ type: "impact", power: amount, at, mine: this.mine(id) || this.mine(this.object(id)?.controllerId) });
    if (!this.mine(id)) this.stats.damage += id.startsWith("PLAYER_") ? amount : 0;
    this.stats.biggest = Math.max(this.stats.biggest, amount);
  }

  /** Attackers lift, tilt, lunge into what they hit and recoil. */
  private async clash(before: View, damage: DomainEvent[]) {
    const board = before.zones.battlefield;
    const struck = new Set(damage.map((e) => String((e.target as { id?: string } | undefined)?.id ?? "")));
    const fights = board.filter((c) => combat(c).attacking).map((c) => {
      const blockers = board.filter((b) => combat(b).blocking.includes(c.objectId));
      const target = blockers[0]?.objectId ?? combat(c).attacking!;
      return { c, blockers, target };
    }).filter((f) => struck.has(f.target) || struck.has(f.c.objectId) || f.blockers.some((b) => struck.has(b.objectId)));
    const byTarget = new Map(damage.map((e) => [String((e.target as { id?: string } | undefined)?.id ?? ""), e]));
    const told = new Set<string>();
    const gap = fights.length > 5 ? 0.09 : 0.2;
    await Promise.all(fights.map(async ({ c, blockers, target }, i) => {
      const actor = this.actorOf(c.objectId);
      const goal = this.point(target);
      if (!actor || !goal) return;
      const start = actor.current();
      await actor.hold((async () => {
        await this.timeline.wait(i * gap);
        const away = goal.clone().sub(start.position).setY(0);
        const reach = away.length();
        away.normalize();
        const lean = new Quaternion().setFromAxisAngle(new Vector3(away.z, 0, -away.x), 0.42).multiply(start.rotation);
        // Anticipation, strike, a beat of contact, recoil.
        await actor.move({ position: start.position.clone().addScaledVector(away, -0.4).setY(1.05), rotation: lean.clone().slerp(start.rotation, 1.6), scale: start.scale * 1.08 }, 0.2, ease.out);
        this.sfx("attack.whoosh", start.position);
        await actor.move({ position: start.position.clone().addScaledVector(away, Math.max(0.3, reach - (blockers.length ? 0.72 : 0.35))).setY(goal.y + 0.35), rotation: lean, scale: start.scale * 1.12 }, 0.13, ease.in);
        for (const id of [target, ...blockers.map((b) => b.objectId), c.objectId]) {
          const e = byTarget.get(id);
          if (e && !told.has(id)) {
            told.add(id);
            this.wound(e, start.position);
          }
        }
        if (blockers.length) this.sfx("block", goal);
        for (const b of blockers) {
          const other = this.actorOf(b.objectId);
          if (!other) continue;
          const rest = other.current();
          void other.move({ ...rest, position: rest.position.clone().addScaledVector(away, 0.34).setY(0.35) }, 0.09, ease.out)
            .then(() => other.move(rest, 0.26, ease.back));
        }
        await this.timeline.wait(0.07);
        await actor.move(start, 0.34, ease.back, 0.35);
      })());
    }));
    // Damage that no attacker told, for example from more blockers than one.
    for (const [id, e] of byTarget) if (!told.has(id)) this.wound(e, null);
  }

  /** The top of the stack happens. */
  private async resolve(top: CardView, view: View, damage: DomainEvent[]) {
    const { vfx } = this.deps;
    const actor = this.actorOf(top.objectId);
    const meta = this.deps.pack.cards?.[top.cardDefId ?? ""];
    const colors = this.colors(top);
    const permanent = view.zones.battlefield.some((c) => c.cardId && c.cardId === top.cardId);
    const from = actor?.position.clone() ?? this.point(this.stackSource(top) ?? "") ?? new Vector3(5, 2, 0);
    if (actor && !permanent) {
      this.sfx("resolve", from);
      await this.timeline.run(0.22, (t) => actor.card.setFlash(Math.sin(t * Math.PI) * 0.4));
    }
    if (meta?.sweep && top.cardId && !permanent) {
      this.deps.react({ type: "sweep", at: new Vector3(0, 0, 0) });
      await vfx.sweep(meta.sweep, new Vector3(0, 0, 0));
      for (const e of damage) this.wound(e, null);
      return;
    }
    if (!damage.length) {
      // Point out what a spell touched even when it deals no damage.
      const goals = this.stackLinks.filter((l) => l.from === top.objectId).map((l) => this.point(l.to)).filter((p) => p !== null);
      await Promise.all(goals.slice(0, 4).map((to) => vfx.bolt(from, to, { colors, power: 1 })));
      return;
    }
    if (damage.length > 4) return damage.forEach((e) => this.wound(e, from));
    await Promise.all(damage.map(async (e) => {
      const to = this.point(String((e.target as { id?: string } | undefined)?.id ?? ""));
      if (to) await vfx.bolt(from, to, { colors, power: Number(e.amount ?? 1) });
      this.wound(e, from);
    }));
  }
  private readonly sources = new Map<string, string>();
  private stackSource(c: CardView) {
    return this.sources.get(c.objectId);
  }

  /** Permanents that leave the battlefield, told by how they leave. */
  private async depart(before: View, after: View) {
    const { vfx } = this.deps;
    const stay = new Set(after.zones.battlefield.map((c) => c.objectId));
    const leaving = before.zones.battlefield.filter((c) => !stay.has(c.objectId));
    const where = (c: CardView) => {
      const same = (x: { cardId?: string }) => c.cardId && x.cardId === c.cardId;
      if (Object.values(after.zones.graveyards).some((g) => g.some(same))) return "graveyard";
      if (after.zones.exile.some(same)) return "exile";
      if (Object.values(after.zones.hands).some((h) => h.some((x) => "objectId" in x && same(x as CardView)))) return "hand";
      return "gone";
    };
    await Promise.all(leaving.map(async (c, i) => {
      const actor = this.actorOf(c.objectId);
      if (!actor) return;
      const at = actor.position.clone();
      const to = where(c);
      const colors = this.colors(c);
      if (to === "hand") return;
      await actor.hold((async () => {
        await this.timeline.wait(Math.min(i * 0.07, 0.5));
        const token = !!this.deps.pack.cards?.[c.cardDefId ?? ""]?.token;
        const returned = to === "gone" && !token && after.players.some((p) => p.playerId === c.ownerId &&
          p.handCount > (before.players.find((b) => b.playerId === p.playerId)?.handCount ?? 0));
        if (returned) {
          // Back into a hand that this viewer cannot see.
          await actor.move({ position: handPoint(c.ownerId, this.seats), rotation: tilt(), scale: BACK_SCALE }, 0.45, ease.inOut, 1.2);
        } else if (to === "exile") {
          this.sfx("exile", at);
          await vfx.banish(actor.card);
        } else {
          this.sfx("death", at, 0.9);
          if (isType(c, "CREATURE")) {
            this.stats.fallen++;
            this.deps.react({ type: "death", colors, mine: this.mine(c.controllerId), at });
          }
          await vfx.destroy(actor.card, colors);
        }
      })());
      this.drop(c.objectId);
    }));
  }
  private drop(id: string) {
    const key = this.keys.get(id);
    const actor = key === undefined ? undefined : this.actors.get(key);
    if (key === undefined || !actor) return;
    this.actors.delete(key);
    this.keys.delete(id);
    this.retire(actor);
  }

  private lives(before: View, after: View) {
    this.deps.settled(after);
    for (const p of after.players) {
      const old = before.players.find((b) => b.playerId === p.playerId);
      const delta = p.life - (old?.life ?? p.life);
      if (!delta) continue;
      const at = this.deps.seatPoint(p.playerId);
      if (delta > 0) this.deps.vfx.burst("holy", at, { count: 18, power: 0.7 });
      this.sfx(delta > 0 ? "life.gain" : "life.loss", at, 0.8);
      this.deps.react({ type: "life", delta, mine: this.mine(p.playerId), at });
    }
  }

  /* ------------------------------------------------------------------ sync */

  private keyOf(c: CardView) {
    return c.cardId ?? c.objectId;
  }

  /** Finds the slot of every card on the table. */
  private place(view: View) {
    this.slots = arrange(view, this.seats);
    const ownHand = this.viewer ? (view.zones.hands[this.viewer] ?? []).filter((c): c is CardView => "objectId" in c) : [];
    const present: { c: CardView; zone: string }[] = [
      ...view.zones.battlefield.map((c) => ({ c, zone: "battlefield" })),
      ...view.zones.stack.map((c) => ({ c, zone: "stack" })),
      ...ownHand.map((c) => ({ c, zone: "hand" })),
    ];
    for (const p of view.players) {
      // Graveyards come top card first.
      const grave = view.zones.graveyards[p.playerId]?.[0];
      if (grave) this.lay(grave, "graveyard", p.playerId, present);
      const exile = view.zones.exile.filter((c) => c.ownerId === p.playerId).at(-1);
      if (exile) this.lay(exile, "exile", p.playerId, present);
      view.zones.command.filter((c) => c.ownerId === p.playerId).slice(0, 4).forEach((c, i) => {
        this.lay(c, "command", p.playerId, present);
        const slot = this.slots.get(c.objectId)!;
        slot.pose.position.x += (this.mine(p.playerId) ? -1 : 1) * i * 0.3;
        slot.pose.position.y += i * 0.02;
      });
    }
    return { ownHand, present };
  }
  /** The window turned between tall and wide. */
  reshape(tall: boolean) {
    if (tall === this.tall) return;
    this.tall = tall;
    if (!this.view || this.closed) return;
    this.seats = { ...this.seats, tall };
    for (const { c } of this.place(this.view).present) {
      const slot = this.slots.get(c.objectId);
      if (slot) this.actorOf(c.objectId)?.setHome(slot.pose);
    }
    this.piles(this.view, true);
  }

  /** Brings the actors in line with a view and plays arrivals. */
  private async sync(view: View, first: boolean, events: DomainEvent[] = []) {
    const before = this.view;
    const { vfx, pack } = this.deps;
    this.view = view;
    const { ownHand, present } = this.place(view);
    // Keep an actor when the same card changes zones, under its new object id.
    const keys = new Map<string, string>();
    const wanted = new Set<string>();
    for (const { c } of present) {
      let key = this.keyOf(c);
      if (wanted.has(key)) key = c.objectId;
      keys.set(c.objectId, key);
      wanted.add(key);
    }
    for (const [key, actor] of [...this.actors]) {
      if (wanted.has(key)) continue;
      this.actors.delete(key);
      void this.leave(actor, key, before, view);
    }
    this.keys = keys;
    const order = ownHand.map((c) => c.objectId);
    this.handIds = [...this.handIds.filter((id) => order.includes(id)), ...order.filter((id) => !this.handIds.includes(id))];
    this.focus = Math.min(this.focus, this.handIds.length - 1);
    const zoneBefore = new Map<string, string>();
    if (before) {
      for (const c of before.zones.battlefield) zoneBefore.set(this.keyOf(c), "battlefield");
      for (const c of before.zones.stack) zoneBefore.set(this.keyOf(c), "stack");
      for (const h of Object.values(before.zones.hands)) for (const c of h) if ("objectId" in c) zoneBefore.set(this.keyOf(c as CardView), "hand");
    }
    const arrivals: (() => Promise<void>)[] = [];
    let drawn = 0;
    for (const { c, zone } of present) {
      const key = keys.get(c.objectId)!;
      let actor = this.actors.get(key);
      const from = zoneBefore.get(key);
      const token = !!pack.cards?.[c.cardDefId ?? ""]?.token || events.some((e) => e.type === "TokenCreatedEvent" && e.objectId === c.objectId);
      const created = !actor;
      if (!actor) {
        actor = this.actor(this.deps.sleeveOf(c.ownerId));
        this.actors.set(key, actor);
        const slot = this.slots.get(c.objectId);
        if (token && zone === "battlefield" && slot) actor.setHome({ ...slot.pose, scale: 0.01, position: slot.pose.position.clone().setY(1.2) }, true);
        else if (slot && zone !== "battlefield" && zone !== "stack") actor.setHome(slot.pose, true);
        else actor.setHome(this.origin(c, zone), true);
      }
      const { card } = actor;
      card.setFace(this.dress(c));
      const slot = this.slots.get(c.objectId);
      const mode = slot?.mode ?? "card";
      actor.castShadows(zone !== "hand");
      actor.stiffness = zone === "hand" ? 15 : 10;
      if (slot) actor.setHome(slot.pose, first && zone !== "hand");
      if (zone === "hand") {
        card.setMode("card", created);
        if (created) {
          const wait = drawn++ * (first ? 0.12 : 0.16);
          const a = actor;
          void a.hold(this.timeline.wait(wait).then(() => { if (!this.closed) this.sfx("card.draw", a.position, 0.8); }));
        }
      } else if (zone === "battlefield" && from !== "battlefield" && !first) {
        const a = actor, home = slot!.pose;
        arrivals.push(() => this.arrive(c, a, home, token, created));
      } else {
        card.setMode(mode, first);
        if (zone === "stack" && from !== "stack") {
          const color = this.colors(c)[0] ?? "C";
          if (!c.cardId) {
            // An ability, not a spell.
            this.sfx("resolve", actor.position, 0.6);
            continue;
          }
          if (isType(c, "LAND")) continue;
          this.stats.cast += this.mine(c.controllerId) ? 1 : 0;
          this.sfx("card.play", actor.position);
          this.sfx(`cast.${color}`, slot!.pose.position, 0.9, 0.05);
          this.deps.react({ type: "cast", colors: this.colors(c), mine: this.mine(c.controllerId) });
          const a = actor;
          arrivals.push(async () => {
            await a.move(slot!.pose, 0.42, ease.out, 0.5);
            vfx.shockwave(slot!.pose.position.clone(), { radius: 1.4, duration: 0.5 });
          });
        }
      }
    }
    this.piles(view, first);
    this.status();
    const attackers = view.zones.battlefield.filter((c) => combat(c).attacking && !combat(before?.zones.battlefield.find((b) => b.objectId === c.objectId) ?? c).attacking);
    if (attackers.length) {
      this.sfx("attack.declare");
      this.deps.react({ type: "attack", count: attackers.length, mine: this.mine(attackers[0].controllerId) });
      for (const c of attackers) {
        const at = this.point(c.objectId);
        if (at) vfx.burst("dust", at, { count: 10, power: 0.6 });
      }
      await this.timeline.wait(0.35);
    }
    // Big arrivals one after another, plain ones overlapping.
    for (const go of arrivals) {
      const run = go();
      if (arrivals.length > 1) await Promise.race([run, this.timeline.wait(0.16)]);
      else await run;
      this.pending.push(run);
    }
    await Promise.all(this.pending.splice(0));
  }
  private readonly pending: Promise<void>[] = [];

  private lay(c: CardView, zone: "graveyard" | "exile" | "command", seat: string, present: { c: CardView; zone: string }[]) {
    present.push({ c, zone });
    this.slots.set(c.objectId, { mode: "card", pose: pile(seat, this.seats, zone) });
  }

  private async arrive(c: CardView, actor: Actor, home: Pose, token: boolean, created: boolean) {
    const { vfx, pack } = this.deps;
    const meta = pack.cards?.[c.cardDefId ?? ""];
    const colors = this.colors(c);
    const mine = this.mine(c.controllerId);
    const at = home.position.clone();
    const { card } = actor;
    if (isType(c, "LAND")) {
      card.setMode("tile");
      this.sfx("card.play", at, 0.8);
      await actor.move(home, 0.42, ease.inOut, 0.9);
      this.sfx(`land.${colors[0] ?? "C"}`, at);
      vfx.shockwave(at, { radius: 1.3, duration: 0.6 });
      vfx.burst(LAND_BURST[colors[0] ?? "C"], at, { count: 16, power: 0.6 });
      return;
    }
    if (token && created) {
      card.setMode("tile", true);
      this.sfx("token", at);
      vfx.burst(colors[0] === "G" ? "leaf" : colors[0] === "B" ? "smoke" : "arcane", at, { count: 24, power: 0.8 });
      await actor.move(home, 0.4, ease.back);
      return;
    }
    if (created) card.setMode("card", true);
    const above: Pose = { position: at.clone().add(new Vector3(0, 2.1, 0)), rotation: flat(), scale: home.scale };
    card.setMode("tile");
    await actor.move(above, 0.34, ease.out, 0.4);
    if (meta?.signature) {
      this.deps.react({ type: "enter", colors, mine, at, signature: meta.signature });
      await actor.hold(vfx.signature(meta.signature, card, at, mine));
      return;
    }
    const big = isType(c, "CREATURE") && (c.evaluatedCharacteristics?.power ?? 0) >= 4;
    const landed = actor.hold(vfx.arrive(card, at, colors, big));
    void this.timeline.wait(big ? 0.33 : 0.19).then(() => this.deps.react({ type: "enter", colors, mine, at }));
    await landed;
  }

  /** A card that no longer has a place: under its pile, or gone. */
  private async leave(actor: Actor, key: string, before: View | null, after: View) {
    const all = before ? [...before.zones.stack, ...before.zones.battlefield, ...Object.values(before.zones.hands).flat()] : [];
    const card = all.find((c): c is CardView => "objectId" in c && this.keyOf(c as CardView) === key);
    if (card && !this.closed) {
      const id = card.cardId;
      const grave = after.players.find((p) => after.zones.graveyards[p.playerId]?.some((c) => c.cardId === id));
      const to = grave ? pile(grave.playerId, this.seats, "graveyard") : { ...pile(card.ownerId, this.seats, "library"), rotation: HIDDEN };
      await actor.move({ ...to, scale: to.scale * 0.9 }, 0.35, ease.inOut, 0.6);
    }
    this.retire(actor);
  }

  /** Card backs: libraries, and hands that the viewer cannot see. */
  private piles(view: View, first: boolean) {
    for (const p of view.players) {
      const sleeve = this.deps.sleeveOf(p.playerId);
      const base = pile(p.playerId, this.seats, "library");
      const layers = p.libraryCount ? Math.min(5, 1 + Math.floor(p.libraryCount / 13)) : 0;
      this.fill(this.libraries, p.playerId, layers, sleeve, (i) => ({
        position: base.position.clone().add(new Vector3(0, i * 0.05, 0)), rotation: HIDDEN, scale: base.scale,
      }), base, true);
      const hidden = this.viewer === p.playerId ? 0 : Math.min(p.handCount, HAND_LIMIT);
      const a = area(p.playerId, this.seats);
      this.fill(this.backs, p.playerId, hidden, sleeve, (i) => {
        const k = i - (hidden - 1) / 2;
        const step = Math.min(0.36 * a.scale, (a.half * 1.2) / Math.max(1, hidden));
        const near = a.near;
        return {
          position: new Vector3(a.x + (near ? 0 : this.seats.far.length > 1 ? a.half * 0.4 : this.tall ? 2.6 : 3.5) + k * step, (near ? 1.2 : 0.9) - Math.abs(k) * 0.02 + i * 0.004, near ? (this.tall ? 5.6 : 6.4) : (this.tall ? -5.2 : -4.75) - a.scale * 0.35),
          rotation: tilt().multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 1, 0), Math.PI)).multiply(new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), k * 0.05)),
          scale: BACK_SCALE * a.scale,
        };
      }, base, first);
    }
  }
  private fill(group: Map<string, Actor[]>, seat: string, count: number, sleeve: SleeveId, at: (i: number) => Pose, from: Pose, jump: boolean) {
    const list = group.get(seat) ?? [];
    group.set(seat, list);
    while (list.length > count) this.retire(list.pop()!);
    while (list.length < count) {
      const actor = this.actor(sleeve);
      actor.card.setFace(null);
      actor.card.setMode("card", true);
      actor.card.setStatus({ halo: "none", keywords: [], damage: 0, counters: {}, tapped: false, summoningSick: false, badge: 0, faceDown: true, flipped: false, phasedOut: false });
      actor.setHome({ ...from, rotation: HIDDEN }, true);
      if (!jump) this.sfx("card.draw", from.position, 0.5, list.length * 0.05);
      list.push(actor);
    }
    list.forEach((actor, i) => actor.setHome(at(i), jump));
  }

  /* ---------------------------------------------------------------- status */

  setDecision(d: Decision | null) {
    this.decision = d;
    d?.onChange(() => {
      if (this.decision === d) this.status();
    });
    this.status();
  }
  /** Damage, counters, keywords, halos and badges on every card, and the arrows. */
  private status() {
    const view = this.view;
    if (!view) return;
    const halos = this.decision?.halos();
    const badges = this.decision?.badges();
    const zones = new Map(view.zones.battlefield.map((c) => [c.objectId, true]));
    for (const id of this.keys.keys()) {
      const actor = this.actorOf(id);
      const c = this.object(id);
      if (!actor || !c) continue;
      const onTable = zones.has(id);
      const fight = combat(c);
      let halo: Halo = halos?.get(id) ?? "none";
      if (halo === "none" && this.decision?.kind === "PRIORITY_ACTION" && this.pileOf(id).some((below) => halos!.has(below.objectId))) halo = "playable";
      if (halo === "none" && onTable) halo = fight.attacking ? "attacking" : fight.blocking.length ? "blocking" : "none";
      if (this.lit.has(id)) halo = "source";
      actor.card.setStatus({
        tapped: onTable && c.status.tapped, summoningSick: onTable && c.summoningSick && isType(c, "CREATURE"),
        damage: c.markedDamage, counters: c.counters, keywords: onTable ? keywordsOf(c) : [], halo,
        badge: badges?.get(id) ?? 0, faceDown: c.status.faceDown,
        flipped: onTable && c.status.flipped, phasedOut: onTable && c.status.phasedOut,
      });
    }
    this.arrowsNow();
  }
  private links(frame: Frame) {
    this.stackLinks = [];
    this.sources.clear();
    frame.stack.forEach((entry, i) => {
      const from = entry.object ?? entry.source ?? frame.view.zones.stack[i]?.objectId;
      const shown = frame.view.zones.stack[i]?.objectId;
      if (shown && entry.source) this.sources.set(shown, entry.source);
      if (!from) return;
      for (const to of entry.targets) if (to && !/^STACK_/.test(to)) this.stackLinks.push({ from: shown ?? from, to, style: "stack" });
        else if (to) {
          const other = frame.view.zones.stack[Number(to.replace("STACK_", ""))]?.objectId;
          if (other) this.stackLinks.push({ from: shown ?? from, to: other, style: "stack" });
        }
    });
    this.arrowsNow();
  }
  private arrowsNow() {
    const wanted = new Map<string, Link>();
    const add = (l: Link) => wanted.set(l.style + l.from + ">" + l.to, l);
    this.stackLinks.forEach(add);
    this.decision?.links().forEach(add);
    if (this.decision?.kind !== "DECLARE_BLOCKERS")
      for (const c of this.view?.zones.battlefield ?? [])
        for (const a of combat(c).blocking) add({ from: c.objectId, to: a, style: "block" });
    for (const [key, { handle }] of this.arrows) if (!wanted.has(key)) {
      handle.release();
      this.arrows.delete(key);
    }
    for (const [key, link] of wanted) if (!this.arrows.has(key)) {
      const from = this.point(link.from), to = this.point(link.to);
      if (!from || !to) continue;
      const handle = this.deps.vfx.arrow(link.style);
      handle.set(from, to);
      this.arrows.set(key, { handle, link });
    }
  }

  /* --------------------------------------------------------------- pointer */

  /** Object under the pointer. Hand cards win. Coordinates are normalized device ones. */
  hit(x: number, y: number): { id: string; zone: "hand" | "table" } | null {
    const camera = this.deps.stage.rig.camera;
    if (this.dragged) return this.under(x, y, this.dragged.id);
    const i = handHit(camera, this.handIds.length, this.focus, x, y, this.fan);
    if (i >= 0) return { id: this.handIds[i], zone: "hand" };
    return this.under(x, y);
  }
  private under(x: number, y: number, except?: string): { id: string; zone: "table" } | null {
    this.ray.setFromCamera(new Vector2(x, y), this.deps.stage.rig.camera);
    let best: string | null = null, near = Infinity;
    for (const id of this.keys.keys()) {
      if (id === except || this.handIds.includes(id)) continue;
      const actor = this.actorOf(id);
      if (!actor) continue;
      const [first] = this.ray.intersectObject(actor.card.hit, true);
      if (first && first.distance < near) {
        near = first.distance;
        best = id;
      }
    }
    return best ? { id: best, zone: "table" } : null;
  }
  /** Library or grave under the pointer, to browse it. */
  pileAt(x: number, y: number): string | null {
    this.ray.setFromCamera(new Vector2(x, y), this.deps.stage.rig.camera);
    for (const [seat, list] of this.libraries) for (const a of list) if (this.ray.intersectObject(a.card.hit, true).length) return seat;
    return null;
  }
  zoneOf(id: string): { zone: "graveyard" | "exile" | "command"; seat: string } | null {
    const z = this.view?.zones;
    if (!z) return null;
    for (const [seat, list] of Object.entries(z.graveyards)) if (list.some((c) => c.objectId === id)) return { zone: "graveyard", seat };
    const exile = z.exile.find((c) => c.objectId === id);
    if (exile) return { zone: "exile", seat: exile.ownerId };
    return null;
  }
  /** All cards of the graveyard or exile pile that a card lies in. */
  private pileOf(id: string): CardView[] {
    const at = this.zoneOf(id), z = this.view?.zones;
    if (!at || !z) return [];
    return at.zone === "graveyard" ? z.graveyards[at.seat] : z.exile.filter((c) => c.ownerId === at.seat);
  }
  get hoveredId() {
    return this.hovered;
  }
  /** Lights a stack entry and everything it points at. */
  glow(id: string | null) {
    this.lit = new Set(id ? [id, ...this.stackLinks.filter((l) => l.from === id).map((l) => l.to)] : []);
    this.status();
  }
  isInHand(id: string) {
    return this.handIds.includes(id);
  }
  private get fan() {
    return { compact: this.compact, tucked: false };
  }
  hover(id: string | null, x = 0, y = 0) {
    if (id !== this.hovered) {
      this.actorOf(this.hovered ?? "")?.card.setPointer(null);
      this.hovered = id;
      const focus = id ? this.handIds.indexOf(id) : -1;
      if (focus >= 0 && focus !== this.focus) this.sfx("card.hover", undefined, 0.7);
      this.focus = focus;
    }
    const actor = id && this.actorOf(id);
    if (!actor) return;
    const camera = this.deps.stage.rig.camera;
    const c = actor.position.clone().project(camera);
    const s = actor.card.group.scale.x;
    const right = new Vector3(0.5 * s, 0, 0).applyQuaternion(actor.card.group.quaternion).add(actor.position).project(camera);
    const top = new Vector3(0, 0.7 * s, 0).applyQuaternion(actor.card.group.quaternion).add(actor.position).project(camera);
    const clamp = (v: number) => Math.max(-1, Math.min(1, v));
    actor.card.setPointer(clamp((x - c.x) / Math.max(0.01, right.x - c.x)), clamp((y - c.y) / Math.max(0.01, top.y - c.y)));
  }
  /** Carries a hand card, or drops it when null. */
  drag(id: string | null, x = 0, y = 0) {
    if (!id) {
      this.dragged = null;
      return;
    }
    const camera = this.deps.stage.rig.camera;
    const point = new Vector3(x, y, 0.5).unproject(camera).sub(camera.position).normalize().multiplyScalar(8.2).add(camera.position);
    if (!this.dragged) this.sfx("card.lift");
    this.dragged = { id, point };
  }
  screen(id: string): { x: number; y: number } | null {
    const p = this.point(id);
    if (!p) return null;
    p.project(this.deps.stage.rig.camera);
    return { x: ((p.x + 1) / 2) * innerWidth, y: ((1 - p.y) / 2) * innerHeight };
  }

  /* ---------------------------------------------------------------- update */

  update(dt: number) {
    const camera: PerspectiveCamera = this.deps.stage.rig.camera;
    const poses = hand(camera, this.handIds.length, this.dragged ? -1 : this.focus, this.fan);
    this.handIds.forEach((id, i) => {
      const actor = this.actorOf(id);
      if (!actor) return;
      if (this.dragged?.id === id) {
        const last = actor.position;
        const lag = this.dragged.point.clone().sub(last);
        const lean = new Quaternion().setFromAxisAngle(new Vector3(0, 0, 1), Math.max(-0.4, Math.min(0.4, -lag.x * 0.5)));
        actor.setHome({ position: this.dragged.point, rotation: camera.quaternion.clone().multiply(lean), scale: 1.25 });
        actor.stiffness = 24;
      } else {
        actor.setHome(poses[i]);
        actor.stiffness = i === this.focus ? 20 : 15;
      }
    });
    for (const actor of this.actors.values()) actor.update(dt);
    for (const list of this.backs.values()) for (const a of list) a.update(dt);
    for (const list of this.libraries.values()) for (const a of list) a.update(dt);
    for (const { handle, link } of this.arrows.values()) {
      const from = this.point(link.from), to = this.point(link.to);
      if (from && to) handle.set(from, to);
    }
  }

  /** Changes whose hand is shown, for a shared device. */
  look(viewer: string | null) {
    if (viewer === this.viewer) return;
    this.viewer = viewer;
    this.hover(null);
    // Nothing of the last player may stay visible, so the whole table is laid out again.
    for (const id of [...this.keys.keys()]) this.drop(id);
    this.handIds = [];
    this.view = null;
  }

  dispose() {
    this.closed = true;
    this.setDecision(null);
    for (const { handle } of this.arrows.values()) handle.release();
    this.arrows.clear();
    this.timeline.dispose();
    for (const list of [...this.backs.values(), ...this.libraries.values(), [...this.actors.values()]]) for (const a of list) this.retire(a);
    this.actors.clear();
    for (const card of this.spare) card.dispose();
    this.spare.length = 0;
    this.deps.stage.remove(this);
    this.deps.stage.remove(this.timeline);
  }
}
