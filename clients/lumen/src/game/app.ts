// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Plane, Raycaster, Vector2, Vector3 } from "three";
import type { Answer, CardView, View } from "@fineprint/wasm";
import { createSound } from "../audio/index";
import { BATTLEFIELDS } from "../battlefields/index";
import { createCards, manaGlyph, setHaloPatterns, SLEEVES } from "../cards/index";
import { COMPANIONS } from "../companions/index";
import type { BattlefieldId, CardFace, CardObject, Cards, CompanionId, QualityTier, SleeveId, Sound, StageEvent, Vfx } from "../contracts";
import { connect, type Host } from "../host/client";
import type { Frame } from "../host/protocol";
import { Stage } from "../stage/stage";
import { guessTier } from "../stage/quality";
import { createDecision, createHud, createMenus } from "../ui/index";
import type {
  Decision, DecisionContext, FormatInfo, Hud, HudState, Loadout, MatchSetup, MenuScreen, Menus, MenuState, SeatState, Settings, UiDeps, ZoneName,
} from "../ui/contract";
import { createVfx } from "../vfx/index";
import { deckLibrary } from "./deckLibrary";
import { decksFor, describe, seatDecks } from "./formats";
import { identify, narrate, Sources } from "./narrate";
import { faceOf, homeOf, printed, readPack, words, type Collection } from "./pack";
import { restore, save } from "./store";
import { Table } from "./table";
import { isTall } from "./layout";
import { menuPose, tablePose, World } from "./world";

const RIVALS = ["Marrowquill", "Sable Finch", "Old Tamsin", "Brackwater", "Ysolt", "Corvane", "Hesper", "Dunmark"];
const RIVAL_SLEEVE: Record<string, SleeveId> = { ziggurat: "gilded", vesper: "umbral", neon: "static", meridian: "prism" };
const RIVAL_PET: Record<string, CompanionId> = { ziggurat: "tock", vesper: "umbra", neon: "pip", meridian: "ember" };
const MAX_DATABASE = 256 * 1024 * 1024;
const MAX_DECKS = 32 * 1024 * 1024;

/** One running match. Leaving it settles every open wait. */
interface Match {
  setup: MatchSetup;
  host: Host;
  table: Table;
  viewer: string | null;
  sources: Sources;
  frame: Frame | null;
  names: Map<string, string>;
  avatars: Map<string, string>;
  humans: Set<string>;
  /** Life totals on display. They follow the hits, not the engine. */
  lives: Map<string, number>;
  log: HudState["log"];
  paused: boolean;
  over: boolean;
  gone: boolean;
  /** Wakes the loop when it waits for a person. */
  wake: ((next: () => Promise<Frame>) => void) | null;
  unpause: (() => void) | null;
}

export class App {
  private readonly stage: Stage;
  private readonly sound: Sound = createSound();
  private readonly cards: Cards;
  private readonly vfx: Vfx;
  private readonly world: World;
  private readonly menus: Menus;
  private readonly hud: Hud;
  private readonly deps: UiDeps;
  private loadout: Loadout;
  private settings: Settings;
  private collection!: Collection;
  private showcase!: Collection;
  private formats: FormatInfo[] = [];
  private editor?: MenuState["editor"];
  private host: Host | null = null;
  private match: Match | null = null;
  private decision: Decision | null = null;
  private exhibit: CardObject | null = null;
  private readonly query = new URLSearchParams(location.search);
  private pointer = { x: 0, y: 0, px: 0, py: 0, inside: false };
  private press: { id: string | null; zone: string; x: number; y: number; at: number; drag: boolean; touch: boolean; held: boolean } | null = null;
  private hoverSince = 0;
  private hoverId: string | null = null;
  private inspecting = false;

  constructor(canvas: HTMLCanvasElement, ui: HTMLElement) {
    ({ loadout: this.loadout, settings: this.settings } = restore());
    const forced = this.query.get("quality") as QualityTier | null;
    if (forced) this.settings = { ...this.settings, quality: forced };
    this.stage = new Stage(canvas, this.settings.quality === "auto" ? undefined : this.settings.quality);
    this.stage.maxRatio = Number(this.query.get("ratio")) || Infinity;
    this.cards = createCards(this.stage);
    this.vfx = this.stage.add(createVfx(this.stage, this.sound));
    this.world = new World(this.stage, this.sound);
    this.deps = {
      sound: this.sound, battlefields: BATTLEFIELDS, companions: COMPANIONS, sleeves: SLEEVES, manaGlyph,
      portrait: (face, width) => this.cards.portrait(face, width),
      artUrl: (slug) => new URL(`art/${slug.replace(/[^a-z0-9_]/g, "")}.webp`, document.baseURI).href,
    };
    this.menus = createMenus(ui, this.deps, {
      start: (setup) => void this.start(this.query.has("seed") ? { ...setup, seed: BigInt(this.query.get("seed")!) } : setup),
      resume: () => this.resume(),
      loadout: (next) => {
        this.loadout = next;
        this.persist();
        this.menus.update(this.state());
      },
      settings: (next) => {
        this.apply(next);
        this.menus.update(this.state());
      },
      preview: (what) => this.preview(what),
      importCollection: (db, decks) => this.import(db, decks),
      restoreCollection: () => this.open(this.showcase).then(() => this.menus.update(this.state())),
    });
    this.hud = createHud(ui, this.deps, {
      menu: () => this.pauseToMenu(),
      concede: () => void this.concede(),
      pause: (on) => this.setPaused(on),
      autoPass: (on) => {
        this.apply({ ...this.settings, autoPass: on });
        this.refresh();
      },
      player: (id) => {
        if (!this.decision?.pick({ player: id })) this.browse(id, "graveyard");
      },
      zone: (id, zone) => this.browse(id, zone),
      stackHover: (key) => this.match?.table.glow(key),
      emote: (kind) => {
        this.world.companion("mine")?.emote(kind);
        this.stage.add(delay(1.1, (self) => {
          this.stage.remove(self);
          this.world.companion("theirs")?.emote(kind === "taunt" ? "gasp" : kind === "gasp" ? "taunt" : "cheer");
        }));
      },
      reveal: () => this.match?.wake?.(() => this.match!.host.reveal()),
      rematch: () => {
        const last = this.match?.setup;
        if (last) void this.start({ ...last, seed: last.seed + 1n });
      },
      leave: () => this.leave(),
    });
    this.apply(this.settings, false);
    this.listen(canvas);
  }

  /* ------------------------------------------------------------------ boot */

  async boot(progress: (text: string) => void) {
    // Asked for early, so the first bars are ready when the first click unlocks sound.
    this.sound.scene("menu");
    progress("Shuffling the showcase decks");
    const [database, pack] = await Promise.all([this.download("data/lumen.fpdb"), this.download("data/lumen.json")]);
    this.showcase = {
      label: "Showcase set", showcase: true, database,
      pack: readPack(JSON.parse(new TextDecoder().decode(pack))),
    };
    progress("Waking the rules engine");
    await this.open(this.showcase);
    progress("Raising the battlefield");
    this.stage.rig.move(menuPose(innerWidth / innerHeight), 0);
    await this.world.enter(this.home());
    void this.world.invite("mine", this.loadout.companion);
    if (this.query.has("watch")) {
      await this.start({
        format: this.query.get("format") ?? this.showcase.pack.formatId ?? "core-duel", seed: BigInt(this.query.get("seed") ?? 7),
        battlefield: BATTLEFIELDS.find((b) => b.id === this.query.get("place"))?.id ?? "auto",
        seats: (this.query.get("decks") ?? "0,1").split(",").map(Number).map((deck) => ({ human: false, deck, difficulty: "adept" as const })),
      });
    } else this.menus.show("home", this.state());
    this.loop();
  }
  private async download(path: string) {
    const response = await fetch(new URL(path, document.baseURI));
    if (!response.ok) throw new Error("Could not load " + path + ". Reload the page to try again.");
    return new Uint8Array(await response.arrayBuffer());
  }

  /** Loads a collection into a fresh engine. The current one stays if this fails. */
  private async open(next: Collection) {
    const host = connect();
    try {
      const formats = await host.load(next.database);
      const playable: FormatInfo[] = [];
      for (const f of formats.formats) {
        const { decks, defaults } = decksFor(next.pack, f.id);
        const seats = Array.from({ length: f.min }, (_, i) => defaults[i] ?? i % decks.length);
        // A bot match in this mode runs for thousands of decisions with the showcase decks.
        if (next.showcase && f.id === "subgame") continue;
        if (await host.valid(f.id, seatDecks(next.pack, f.id, seats))) playable.push(describe(f));
      }
      if (!playable.length) throw new Error("No format accepts these decks.");
      const order = (id: string) => (id === next.pack.formatId ? 0 : 1);
      this.editor = await deckLibrary(next, playable, host);
      this.formats = playable.sort((a, b) => order(a.id) - order(b.id));
    } catch (error) {
      host.close();
      throw error;
    }
    if (this.match) this.leave();
    this.host?.close();
    this.host = host;
    this.collection = next;
  }
  private async import(db: File, decks: File) {
    if (db.size > MAX_DATABASE || decks.size > MAX_DECKS) throw new Error("These files are too large.");
    const pack = readPack(JSON.parse(await decks.text()));
    await this.open({ label: words(db.name.replace(/\.[^.]*$/, "")).slice(0, 60), showcase: false, database: new Uint8Array(await db.arrayBuffer()), pack });
    this.menus.update(this.state());
  }

  /* -------------------------------------------------------------- settings */

  private persist() {
    save({ loadout: this.loadout, settings: this.query.has("quality") ? { ...this.settings, quality: "auto" } : this.settings });
  }
  private apply(next: Settings, store = true) {
    const before = this.settings;
    this.settings = next;
    this.sound.volumes(next.volumes);
    this.stage.reducedMotion = next.reducedMotion;
    this.stage.onTier = (tier) => (document.documentElement.dataset.quality = tier);
    this.stage.adaptive = next.quality === "auto";
    if (store && next.quality !== before.quality)
      this.stage.setTier(next.quality === "auto" ? guessTier(this.stage.renderer.getContext() as WebGL2RenderingContext) : next.quality);
    const root = document.documentElement;
    root.dataset.quality = this.stage.quality.tier;
    setHaloPatterns(next.patternHalos);
    if (this.match) {
      this.match.table.timeline.speed = next.speed;
      void this.match.host.preferences({ autoPass: next.autoPass, autoTap: next.autoTap });
    }
    if (store) this.persist();
  }
  private state(): MenuState {
    const { pack, label } = this.collection;
    const seen = new Set<string>();
    for (const list of [pack.decks, ...Object.values(pack.byFormat ?? {})])
      for (const d of list) for (const c of [...d.deck.main, ...d.deck.sideboard]) seen.add(c.cardDefId);
    const ids = [...new Set([...Object.keys(pack.cards ?? {}).filter((id) => pack.cards![id].art || !this.collection.showcase), ...seen])];
    // The cards with their own pictures lead, grandest first.
    const lead = new Set(pack.decks.flatMap((d) => d.deck.main.map((c) => c.cardDefId)));
    const rank = (id: string) => {
      const m = pack.cards?.[id];
      return (lead.has(id) ? 0 : 10) + (m?.land ? 5 : m?.token ? 4 : 3 - ["common", "uncommon", "rare", "mythic"].indexOf(m?.rarity ?? "common"));
    };
    ids.sort((a, b) => rank(a) - rank(b));
    return {
      editor: this.editor, decks: pack.decks, decksFor: (format) => decksFor(pack, format), formats: this.formats,
      cards: ids.map((id) => printed(id, pack, this.loadout)), collection: label,
      loadout: this.loadout, settings: this.settings, resumable: !!this.match && !this.match.over,
    };
  }
  private home(): BattlefieldId {
    const { battlefield, deck } = this.loadout;
    return battlefield === "auto" ? homeOf(this.collection.pack.decks[deck]) ?? "ziggurat" : battlefield;
  }
  private preview(what: { battlefield?: BattlefieldId; companion?: CompanionId | null; card?: CardFace | null; sleeve?: SleeveId; screen: MenuScreen }) {
    if (this.match && !this.match.over) return;
    if (what.battlefield) void this.world.enter(what.battlefield);
    if (what.companion !== undefined) void this.world.invite("mine", what.companion);
    if (what.screen !== this.screen) {
      this.screen = what.screen;
      this.show(what.screen === "home" ? this.cover() : null);
    }
    if (what.card || what.sleeve) this.show(what.card ?? null, what.sleeve);
  }
  private screen: MenuScreen | null = null;
  /** Lead card of the chosen deck. */
  private cover(): CardFace | null {
    const { pack } = this.collection;
    const { hero } = pack.decks[this.loadout.deck] ?? pack.decks[0];
    const id = hero && Object.keys(pack.cards ?? {}).find((k) => k.replace(/^.*?\./, "") === hero);
    return id ? printed(id, pack, this.loadout) : null;
  }
  /** A single large card that floats beside the menu. */
  private show(face: CardFace | null, sleeve?: SleeveId) {
    if (!face && !sleeve) {
      if (this.exhibit) {
        this.exhibit.group.removeFromParent();
        this.exhibit.dispose();
        this.exhibit = null;
      }
      return;
    }
    if (!this.exhibit) {
      this.exhibit = this.cards.create();
      this.stage.scene.add(this.exhibit.group);
    }
    if (sleeve) this.exhibit.setSleeve(sleeve);
    this.exhibit.setFace(face);
    this.exhibit.setMode("card", true);
  }

  /* ----------------------------------------------------------------- match */

  private async start(setup: MatchSetup) {
    this.endMatch();
    this.show(null);
    this.screen = null;
    const host = this.host!;
    const { pack } = this.collection;
    const { decks } = decksFor(pack, setup.format);
    const decksUsed = setup.seats.map((s) => decks[s.deck] ?? decks[0]);
    let first: Frame;
    try {
      first = await host.create({
        format: setup.format, seed: setup.seed, decks: seatDecks(pack, setup.format, setup.seats.map((s) => s.deck)),
        seats: setup.seats.map(({ human, difficulty }) => ({ human, difficulty })),
        preferences: { autoPass: this.settings.autoPass, autoTap: this.settings.autoTap },
      });
    } catch (error) {
      if (!this.menus.visible) this.menus.show("play", this.state());
      this.menus.error(message(error));
      return;
    }
    const ids = first.view.players.map((p) => p.playerId);
    const humans = new Set(ids.filter((_, i) => setup.seats[i].human));
    const solo = humans.size === 1 ? [...humans][0] : null;
    const lives = new Map<string, number>();
    const names = new Map<string, string>(), avatars = new Map<string, string>(), sleeves = new Map<string, SleeveId>();
    let rival = Number(BigInt.asUintN(16, setup.seed)) % RIVALS.length;
    ids.forEach((id, i) => {
      const deck = decksUsed[i];
      const mine = id === solo;
      names.set(id, mine ? this.loadout.name : humans.has(id) ? `Player ${i + 1}` : RIVALS[rival++ % RIVALS.length]);
      avatars.set(id, mine ? this.loadout.avatar : deck.hero ?? "");
      sleeves.set(id, mine ? this.loadout.sleeve : RIVAL_SLEEVE[deck.id ?? ""] ?? SLEEVES[i % SLEEVES.length].id);
    });
    const lead = decksUsed[Math.max(0, ids.indexOf(solo ?? ""))];
    const wanted = setup.battlefield !== "auto" ? setup.battlefield : this.loadout.battlefield !== "auto" ? this.loadout.battlefield : homeOf(lead) ?? "ziggurat";
    const foe = decksUsed.find((_, i) => ids[i] !== solo && !humans.has(ids[i])) ?? decksUsed[1];
    const pet = RIVAL_PET[foe?.id ?? ""] ?? "tock";
    const slugs = new Set<string>();
    for (const d of decksUsed) for (const c of d.deck.main) {
      const { art } = pack.cards?.[c.cardDefId] ?? {};
      if (art) slugs.add(art);
    }
    this.menus.hide();
    this.world.seat(false);
    this.stage.rig.move(tablePose(innerWidth / innerHeight, humans.size > 0), 2.2);
    await Promise.all([
      this.world.enter(wanted), this.world.invite("mine", this.loadout.companion),
      this.world.invite("theirs", pet !== this.loadout.companion ? pet : pet === "umbra" ? "pip" : "umbra"), this.cards.preload([...slugs]),
    ]);
    const table = new Table({
      stage: this.stage, cards: this.cards, vfx: this.vfx, sound: this.sound, pack, loadout: this.loadout,
      seatPoint: (id) => this.seatPoint(id), react: (e) => this.react(e), sleeveOf: (id) => sleeves.get(id) ?? "ember",
      settled: (view) => {
        for (const p of view.players) lives.set(p.playerId, p.life);
        this.refresh();
      },
    }, solo);
    table.timeline.speed = this.settings.speed;
    table.tall = isTall(innerWidth / innerHeight);
    table.compact = matchMedia("(pointer: coarse)").matches;
    const match: Match = {
      setup, host, table, viewer: solo, sources: new Sources(), frame: null, names, avatars, humans, lives,
      log: [], paused: false, over: false, gone: false, wake: null, unpause: null,
    };
    this.match = match;
    this.sound.scene(wanted);
    this.sound.sfx("card.shuffle");
    this.hud.gameOver(null);
    this.hud.show();
    void this.play(match, first).catch((error) => {
      if (match.gone) return;
      console.error(error);
      this.hud.toast(message(error), "error");
      match.over = true;
      this.finish(match, "The rules engine stopped");
    });
  }

  private async play(match: Match, first: Frame) {
    let frame = first;
    // ?skip=n opens a watched match at its n-th decision.
    const skip = match.humans.size ? 0 : Number(this.query.get("skip")) || 0;
    while (frame.mode === "auto" && frame.decisions < skip) frame = { ...(await match.host.next()), events: [] };
    while (!match.gone) {
      const { view, mode } = frame;
      const viewer = mode === "human" ? view.viewerId : match.humans.size === 1 ? match.viewer : view.viewerId;
      if (viewer !== match.viewer) {
        match.viewer = viewer;
        // The next person has not seen what this one saw.
        match.sources = new Sources();
        match.table.look(viewer);
      }
      const before = match.frame?.view ?? null;
      if (before) frame.events = identify(frame.events, before, view, match.frame!.stack);
      match.sources.attribute(frame, before, (c) => this.collection.pack.cards?.[c.cardDefId ?? ""]?.description ?? "");
      match.frame = frame;
      if (before) for (const line of narrate(frame.events, before, view, (id) => this.label(id, before)))
        this.note(match, line.text, line.seat);
      this.refresh();
      if (before && before.turnInfo.turnNumber !== view.turnInfo.turnNumber) this.turn(match, view);
      else if (!before && view.turnInfo.activePlayerId) this.turn(match, view);
      await match.table.present(frame);
      if (match.gone) return;
      this.tension(view);
      if (mode === "over") return this.finish(match);
      if (mode === "auto") {
        if (match.paused) await new Promise<void>((done) => (match.unpause = done));
        if (match.gone) return;
        const quiet = !frame.events.length;
        const [next] = await Promise.all([match.host.next(), match.table.timeline.wait(quiet ? 0.02 : 0.24)]);
        frame = next;
      } else if (mode === "handoff") {
        this.hud.handoff(match.names.get(frame.chooser ?? "") ?? "Next player");
        frame = await this.wait(match);
        this.hud.handoff(null);
      } else frame = await this.ask(match, frame);
    }
  }

  /** Waits for a click that names the next engine call. A refused call asks again. */
  private async wait(match: Match): Promise<Frame> {
    for (;;) {
      const next = await new Promise<() => Promise<Frame>>((resolve) => (match.wake = resolve));
      match.wake = null;
      try {
        return await next();
      } catch (error) {
        if (match.gone) throw error;
        this.sound.sfx("ui.error");
        this.hud.toast(message(error), "error");
        if (match.frame?.mode === "human") this.pose(match, match.frame);
      }
    }
  }
  private async ask(match: Match, frame: Frame) {
    this.pose(match, frame);
    const next = await this.wait(match);
    this.settle();
    return next;
  }
  private pose(match: Match, frame: Frame) {
    this.settle();
    const q = frame.pending!;
    const send = (answer: Answer) => match.wake?.(() => {
      this.settle();
      return match.host.answer(answer);
    });
    const { view } = frame;
    const context: DecisionContext = {
      label: (id) => this.label(id), face: (id) => match.table.face(id), portrait: this.deps.portrait, manaGlyph, sound: this.sound,
      onTable: (id) => match.frame!.view.zones.battlefield.some((c) => c.objectId === id),
      ability: (object, id) => this.ability(object, id), legal: (answer) => match.host.legal(answer),
      canMulligan: q.choiceType === "MULLIGAN_DECISION", casting: frame.casting ? this.label(frame.casting) : null,
      cancel: frame.canCancel ? () => match.wake?.(() => match.host.cancel()) : undefined,
      stack: view.zones.stack.length, step: view.turnInfo.step ?? view.turnInfo.phase ?? "",
      mine: view.turnInfo.activePlayerId === match.viewer, send,
    };
    const decision = createDecision(q, context);
    this.decision = decision;
    this.hud.decision(decision);
    match.table.setDecision(decision);
    decision.onChange(() => {
      if (this.decision === decision) this.refresh();
    });
    this.refresh();
    document.body.dataset.choice = q.choiceType;
  }
  private settle() {
    const old = this.decision;
    if (!old) return;
    this.decision = null;
    this.match?.table.setDecision(null);
    this.hud.decision(null);
    old.dispose();
    delete document.body.dataset.choice;
  }

  private turn(match: Match, view: View) {
    const { activePlayerId, turnNumber } = view.turnInfo;
    const mine = activePlayerId === match.viewer && match.viewer !== null;
    const name = match.names.get(activePlayerId ?? "") ?? "";
    this.hud.banner(mine ? "Your turn" : `${name}’s turn`, `Turn ${turnNumber}`, mine ? "mine" : match.viewer ? "theirs" : "neutral");
    this.sound.sfx(mine ? "turn.mine" : "turn.theirs");
    this.note(match, `Turn ${turnNumber}: ${name}`, null);
    this.react({ type: "turn", mine, turn: Number(turnNumber) });
  }
  private react(event: StageEvent) {
    this.world.react(event);
    if ("at" in event) this.world.look(event.at);
  }
  /** Music follows how close the end is and how full the table has become. */
  private tension(view: View) {
    const lives = view.players.filter((p) => p.inGame).map((p) => p.life);
    const low = Math.min(...lives, 20);
    const board = view.zones.battlefield.length;
    this.sound.intensity(Math.min(1, Math.max(0, (20 - low) / 20) * 0.7 + Math.min(board, 24) / 60 + (view.zones.stack.length ? 0.1 : 0)));
  }

  private finish(match: Match, problem?: string) {
    match.over = true;
    this.settle();
    const { frame, table } = match;
    if (!frame) return this.leave();
    const winners = (frame.over?.winners ?? []).map((w) => "PLAYER_" + w);
    const won = match.viewer && !problem ? (winners.length ? winners.includes(match.viewer) : null) : null;
    const spectator = match.viewer === null;
    this.react({ type: "gameover", won });
    this.vfx.victory(won);
    this.sound.sfx(won ? "victory" : won === false ? "defeat" : "draw.game");
    this.world.companion("mine")?.emote(won === false ? "lose" : "win");
    const who = winners.map((w) => match.names.get(w)).join(" & ");
    this.hud.gameOver({
      won, title: problem ?? (won ? "Victory" : won === false ? "Defeat" : winners.length ? `${who} wins` : "Draw"),
      reason: problem ? "This match cannot go on." : words(frame.over?.reason ?? ""),
      turns: Number(frame.view.turnInfo.turnNumber), hash: frame.view.stateHash,
      stats: [
        ["Damage to players", String(table.stats.damage)], ["Biggest hit", String(table.stats.biggest)],
        [spectator ? "Spells cast" : "Spells you cast", String(table.stats.cast)], ["Creatures fallen", String(table.stats.fallen)],
        ["Decisions", String(frame.decisions)],
      ],
    });
    document.body.dataset.state = "over";
  }
  private endMatch() {
    const { match } = this;
    if (!match) return;
    match.gone = true;
    match.unpause?.();
    this.settle();
    match.table.dispose();
    this.hud.gameOver(null);
    this.hud.handoff(null);
    this.hud.inspect(null);
    this.hud.hide();
    this.match = null;
  }
  private leave() {
    this.endMatch();
    void this.world.invite("theirs", null);
    this.world.seat(true);
    this.stage.rig.move(menuPose(innerWidth / innerHeight), 1.8);
    this.sound.scene("menu");
    this.sound.intensity(0);
    this.menus.show("home", this.state());
  }
  private pauseToMenu() {
    if (!this.match) return;
    if (this.match.over) return this.leave();
    this.setPaused(true);
    this.hud.inspect(null);
    this.hud.hide();
    this.stage.rig.move(menuPose(innerWidth / innerHeight), 1.4);
    this.menus.show("home", this.state());
  }
  private resume() {
    if (!this.match) return;
    this.menus.hide();
    this.hud.show();
    this.stage.rig.move(tablePose(innerWidth / innerHeight, this.match.humans.size > 0), 1.2);
    this.setPaused(false);
  }
  private setPaused(on: boolean) {
    const { match } = this;
    if (!match) return;
    match.paused = on;
    if (!on) {
      match.unpause?.();
      match.unpause = null;
    }
    this.refresh();
  }
  private async concede() {
    const { match } = this;
    if (!match || match.over) return;
    if (match.wake) match.wake(() => match.host.concede());
    else this.hud.toast("Wait for the current action to finish.");
  }

  /* ------------------------------------------------------------------- hud */

  private note(match: Match, text: string, seat: string | null) {
    const id = (match.log.at(-1)?.id ?? 0) + 1;
    match.log.push({ id, text, tone: seat === null ? "system" : seat === match.viewer ? "mine" : "theirs" });
    if (match.log.length > 300) match.log.splice(0, 100);
  }
  private label(id: string, also?: View): string {
    const { match } = this;
    if (!match) return id;
    const seat = match.names.get(id);
    if (seat) return seat;
    const old = also && [...also.zones.battlefield, ...also.zones.stack, ...also.zones.command].find((c) => c.objectId === id);
    const c = match.table.object(id) ?? this.search(match.frame?.view, id) ?? old;
    // The log outlives a handoff, so it never names what only one person may look at.
    if (c?.status?.faceDown) return "A face-down card";
    if (!c?.cardDefId) return "A hidden card";
    return faceOf(c, this.collection.pack)?.name ?? words(c.cardDefId);
  }
  private search(view: View | undefined, id: string): CardView | undefined {
    if (!view) return undefined;
    const z = view.zones;
    for (const list of [z.battlefield, z.stack, z.command, z.exile, ...Object.values(z.graveyards), ...Object.values(z.hands)])
      for (const c of list) if ("objectId" in c && c.objectId === id) return c as CardView;
    return undefined;
  }
  /** Printed line of an activated ability, matched by order. */
  private ability(object: string, abilityId: string): string {
    const c = this.match?.table.object(object);
    const text = c?.cardDefId ? this.collection.pack.cards?.[c.cardDefId]?.description ?? "" : "";
    const lines = text.split("\n").filter((l) => /^[^.]*:/.test(l));
    const all = (c?.evaluatedCharacteristics?.abilities ?? []) as { kind?: string; abilityId?: string }[];
    const at = all.filter((a) => /activated|mana/i.test(a.kind ?? "")).findIndex((a) => a.abilityId === abilityId);
    return lines[at] ?? (lines.length === 1 ? lines[0] : "");
  }
  private refresh() {
    const { match } = this;
    if (!match?.frame) return;
    const { frame } = match;
    const { view } = frame;
    const { turnInfo: turn, zones } = view;
    const halos = this.decision?.halos();
    const seats = view.players.map((p): SeatState => ({
      id: p.playerId, name: match.names.get(p.playerId) ?? p.playerId, avatar: match.avatars.get(p.playerId) ?? "",
      mine: p.playerId === match.viewer, human: match.humans.has(p.playerId), life: match.lives.get(p.playerId) ?? p.life, hand: p.handCount, library: p.libraryCount,
      graveyard: zones.graveyards[p.playerId]?.length ?? 0, exile: zones.exile.filter((c) => c.ownerId === p.playerId).length,
      command: zones.command.filter((c) => c.ownerId === p.playerId).length,
      mana: p.manaPool.map((m) => ({ color: (/^[WUBRG]$/.test(m.color) ? m.color : COLOR[m.color.toUpperCase()] ?? "C") as "C", amount: m.amount })),
      counters: (p.counters as Record<string, number> | undefined) ?? {}, active: p.playerId === turn.activePlayerId,
      priority: p.playerId === (frame.chooser ?? turn.priorityPlayerId), lost: !p.inGame, halo: halos?.get(p.playerId) ?? "none",
    }));
    const thinking = frame.chooser && frame.mode === "auto" && !match.humans.has(frame.chooser) ? `${match.names.get(frame.chooser)} is thinking` : "";
    this.hud.update({
      seats, turn: Number(turn.turnNumber), mine: turn.activePlayerId === match.viewer && match.viewer !== null, step: turn.step ?? turn.phase ?? "",
      stack: frame.stack.map((s, i) => {
        const shown = zones.stack[i];
        const source = s.object ?? s.source ?? shown?.objectId ?? "";
        const c = shown ?? this.search(view, source);
        const named = s.kind === "spell" || c?.cardDefId;
        return {
          key: shown?.objectId ?? source, title: named ? this.label(shown?.objectId ?? source) : `A${s.kind === "activated" ? "n" : ""} ${s.kind} ability`, kind: s.kind, controller: match.names.get(s.controller) ?? s.controller,
          mine: s.controller === match.viewer, face: c ? faceOf(c, this.collection.pack) : null,
          targets: s.targets.filter((t) => t !== null).map((t) => this.label(/^STACK_/.test(t) ? zones.stack[Number(t.slice(6))]?.objectId ?? t : t)),
        };
      }),
      status: thinking, spectating: match.humans.size === 0 || (match.viewer === null && frame.mode === "auto"), paused: match.paused,
      hands: match.humans.size > 0, canConcede: match.viewer !== null && !match.over, autoPass: this.settings.autoPass, log: match.log,
    });
    document.body.dataset.state = match.over ? "over" : frame.mode;
    document.body.dataset.decisions = String(frame.decisions);
    document.body.dataset.turn = String(turn.turnNumber);
  }
  private browse(player: string, zone: ZoneName) {
    const { match } = this;
    if (!match?.frame) return;
    const z = match.frame.view.zones;
    const list: CardView[] = zone === "graveyard" ? z.graveyards[player] ?? []
      : zone === "library" ? [] : z[zone].filter((c) => c.ownerId === player);
    const faces = list.map((c) => faceOf(c, this.collection.pack)).filter((f) => f !== null);
    if (zone === "library") return this.hud.toast("Libraries stay secret.");
    this.hud.zone(`${match.names.get(player)}: ${zone}`, faces);
  }

  private readonly ground = new Plane(new Vector3(0, 1, 0), -0.6);
  private readonly ray = new Raycaster();
  /** World point behind a portrait, so arrows and numbers can reach it. */
  private seatPoint(id: string): Vector3 {
    const { x, y } = this.hud.anchor(id);
    this.ray.setFromCamera(new Vector2((x / innerWidth) * 2 - 1, 1 - (y / innerHeight) * 2), this.stage.rig.camera);
    const hit = this.ray.ray.intersectPlane(this.ground, new Vector3());
    if (!hit) return this.ray.ray.at(17, new Vector3());
    // Stay on the table, so that blows and sparks are in the picture.
    return hit.set(Math.min(7.7, Math.max(-7.7, hit.x)), hit.y, Math.min(5.4, Math.max(-5.3, hit.z)));
  }

  /* ----------------------------------------------------------------- input */

  private track(e: PointerEvent) {
    this.pointer = {
      x: (e.clientX / innerWidth) * 2 - 1, y: 1 - (e.clientY / innerHeight) * 2, px: e.clientX, py: e.clientY, inside: e.target === this.stage.canvas,
    };
    if (e.pointerType !== "touch") this.stage.rig.pointer(this.pointer.x, this.pointer.y);
  }
  private get live() {
    return this.match && !this.menus.visible ? this.match : null;
  }
  private listen(canvas: HTMLCanvasElement) {
    window.addEventListener("resize", () => {
      this.stage.resize(innerWidth, innerHeight);
      const aspect = innerWidth / innerHeight;
      this.match?.table.reshape(isTall(aspect));
      this.stage.rig.move(this.live ? tablePose(aspect, this.live.humans.size > 0) : menuPose(aspect), 0);
    });
    this.stage.resize(innerWidth, innerHeight);
    const unlock = () => void this.sound.unlock();
    window.addEventListener("pointerdown", unlock, { capture: true });
    window.addEventListener("keydown", unlock, { capture: true });
    document.addEventListener("visibilitychange", () => this.sound.pause(document.hidden));
    window.addEventListener("pointermove", (e) => this.track(e), { passive: true });
    canvas.addEventListener("pointerleave", () => {
      this.pointer.inside = false;
    });
    canvas.addEventListener("pointerdown", (e) => {
      this.track(e);
      if (e.button !== 0) return;
      const hit = this.live?.table.hit(this.pointer.x, this.pointer.y) ?? null;
      canvas.setPointerCapture(e.pointerId);
      this.press = {
        id: hit?.id ?? null, zone: hit?.zone ?? "", x: e.clientX, y: e.clientY, at: performance.now(), drag: false,
        touch: e.pointerType === "touch", held: hit?.zone === "hand" && this.live!.table.hoveredId === hit.id,
      };
    });
    canvas.addEventListener("pointermove", (e) => {
      const p = this.press, table = this.live?.table;
      if (!p?.id || !table) return;
      if (p.zone === "hand" && !p.drag && e.clientY < p.y - 14 && Math.hypot(e.clientX - p.x, e.clientY - p.y) > 14) p.drag = true;
      if (p.drag) table.drag(p.id, this.pointer.x, this.pointer.y);
    });
    const release = (e: PointerEvent, commit: boolean) => {
      const p = this.press;
      this.press = null;
      this.live?.table.drag(null);
      if (!p || !commit) return;
      this.track(e);
      if (p.drag) {
        if (this.pointer.y > -0.42) this.choose(p.id!);
      } else if (Math.hypot(e.clientX - p.x, e.clientY - p.y) < 14) {
        if (p.touch && performance.now() - p.at > 420 && p.id) this.detail(p.id);
        // The first tap on a phone raises a card, the second plays it.
        else if (p.touch && p.zone === "hand" && !p.held) this.live?.table.hover(p.id, this.pointer.x, this.pointer.y);
        else this.click(p.id);
      }
    };
    canvas.addEventListener("pointerup", (e) => release(e, true));
    canvas.addEventListener("pointercancel", (e) => release(e, false));
    canvas.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      const hit = this.live?.table.hit(this.pointer.x, this.pointer.y);
      if (hit) this.detail(hit.id);
    });
    window.addEventListener("keydown", (e) => {
      const typing = (e.target as HTMLElement).closest?.("input, select, textarea, button, a, [role=slider], dialog");
      if (e.key === "Escape" && this.live && !e.defaultPrevented && !document.querySelector("dialog[open]")) {
        const cancel = this.match?.frame?.canCancel && this.decision;
        if (cancel) this.match!.wake?.(() => this.match!.host.cancel());
        else document.querySelector<HTMLElement>('#ui [aria-label="Match menu"]')?.click();
      } else if ((e.key === " " || e.key === "Enter") && !typing && this.live && !e.repeat) {
        e.preventDefault();
        if (this.decision && !this.decision.confirm()) this.sound.sfx("ui.error");
      }
    });
    canvas.addEventListener("webglcontextlost", (e) => {
      e.preventDefault();
      this.hud.toast("The graphics driver restarted. Reload the page if the picture does not return.", "error");
    });
  }
  private choose(id: string) {
    if (this.decision?.pick({ object: id })) return;
    this.sound.sfx("ui.error", { gain: 0.6 });
    if (this.match?.table.isInHand(id)) this.hud.toast(this.decision ? "That card cannot be played now." : "Wait for your turn to act.");
  }
  private click(id: string | null) {
    const table = this.live?.table;
    if (id && table) {
      const pile = table.zoneOf(id);
      if (this.decision?.halos().get(id) || table.isInHand(id)) return this.choose(id);
      if (pile) return this.browse(pile.seat, pile.zone);
      if (this.decision) this.decision.pick({ object: id });
      return;
    }
    this.world.at(this.pointer.x, this.pointer.y)?.poke();
  }
  private detail(id: string) {
    const { table } = this.match!;
    const face = table.face(id);
    if (face) this.hud.detail(face, this.notes(id));
  }
  private notes(id: string): string[] {
    const c = this.match?.table.object(id);
    if (!c) return [];
    const notes: string[] = [];
    if (c.markedDamage) notes.push(`${c.markedDamage} damage marked`);
    for (const [k, n] of Object.entries(c.counters)) if (n) notes.push(`${n} × ${words(k)} counter`);
    if (c.status.tapped) notes.push("Tapped");
    if (c.summoningSick && c.evaluatedCharacteristics?.cardTypes.includes("CREATURE") && this.match!.frame!.view.zones.battlefield.includes(c))
      notes.push("Just arrived: cannot attack or tap yet");
    if (c.controllerId !== c.ownerId) notes.push(`Owned by ${this.label(c.ownerId)}`);
    return notes;
  }

  /** Hover state, once per frame because cards move under a resting pointer. */
  private point(now: number) {
    const table = this.live?.table;
    const canvas = this.stage.canvas;
    if (this.press?.drag) return;
    if (!this.pointer.inside) {
      if (!this.hoverId) return;
      this.hoverId = null;
      table?.hover(null);
      this.hud.inspect(null);
      this.inspecting = false;
      return;
    }
    const hit = table?.hit(this.pointer.x, this.pointer.y) ?? null;
    table?.hover(hit?.id ?? null, this.pointer.x, this.pointer.y);
    if ((hit?.id ?? null) !== this.hoverId) {
      this.hoverId = hit?.id ?? null;
      this.hoverSince = now;
      if (this.inspecting) this.hud.inspect(null);
      this.inspecting = false;
    }
    if (hit?.zone === "table" && !this.inspecting && now - this.hoverSince > 320) {
      const face = table!.face(hit.id);
      const at = table!.screen(hit.id);
      if (face && at) this.hud.inspect(face, at, this.notes(hit.id));
      this.inspecting = !!face;
    }
    const scenery = hit ? null : this.world.at(this.pointer.x, this.pointer.y);
    canvas.style.cursor = hit || scenery ? "pointer" : "default";
    canvas.title = scenery?.label ?? "";
  }

  /* ------------------------------------------------------------------ loop */

  private loop() {
    let last = performance.now(), tick = 0;
    const steps = Math.min(20, Number(this.query.get("steps")) || 1);
    const frame = (now: number) => {
      requestAnimationFrame(frame);
      const dt = (now - last) / 1000;
      last = now;
      if (++tick % 2 === 0) this.point(now);
      if (this.exhibit) this.float(this.exhibit);
      // Tests on slow software renderers may play several steps per picture.
      for (let i = 1; i < steps; i++) this.stage.advance(0.05);
      this.stage.frame(steps > 1 ? 0.05 : dt);
    };
    requestAnimationFrame(frame);
  }
  private float(card: CardObject) {
    const { camera } = this.stage.rig;
    const wide = camera.aspect > 1.2;
    const t = this.stage.time;
    const at = new Vector3(wide ? 2.05 * (camera.aspect / 1.78) : 0, (wide ? 0.05 : 0.9) + Math.sin(t * 0.9) * 0.05, -8).applyMatrix4(camera.matrixWorld);
    card.group.position.copy(at);
    card.group.quaternion.copy(camera.quaternion);
    card.group.rotateY(this.pointer.x * 0.28 + Math.sin(t * 0.6) * 0.1 - 0.16);
    card.group.rotateX(-this.pointer.y * 0.18);
    card.group.scale.setScalar(wide ? 2.5 : 1.7);
    card.setPointer(this.pointer.x, this.pointer.y);
  }
}

const COLOR: Record<string, string> = { WHITE: "W", BLUE: "U", BLACK: "B", RED: "R", GREEN: "G", COLORLESS: "C" };
const message = (error: unknown) => (error instanceof Error ? error.message : String(error));
function delay(seconds: number, done: (self: { update(dt: number): void; dispose(): void }) => void) {
  const item = {
    update(dt: number) {
      if ((seconds -= dt) <= 0) done(item);
    },
    dispose() {},
  };
  return item;
}
