// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Plane, Raycaster, Vector2, Vector3 } from "three";
import type { Answer, CardView, Deck, Integer, PendingChoice, PlayerView, UpdateSummary, View } from "@fineprint/wasm";
import { createSound } from "../audio/index";
import { BATTLEFIELDS } from "../battlefields/index";
import { createCards, manaGlyph, setHaloPatterns, SLEEVES } from "../cards/index";
import { COMPANIONS } from "../companions/index";
import type { BattlefieldId, CardFace, CardObject, Cards, CompanionId, QualityTier, SleeveId, Sound, StageEvent, Vfx } from "../contracts";
import { connect, type Host } from "../host/client";
import type { Frame, Preferences } from "../host/protocol";
import { faceArt, freePortrait } from "../portraits";
import { Stage } from "../stage/stage";
import { guessTier } from "../stage/quality";
import { createDecision, createHud, createMenus } from "../ui/index";
import type {
  Decision, DecisionContext, FormatInfo, Hud, HudState, ImportProgress, Loadout, MatchSetup, MenuScreen, Menus, MenuState, SeatState, Settings, TriggerInfo, UiDeps, ZoneName,
} from "../ui/contract";
import { asideText, count, engineProgress, HELD, READING } from "../ui/progress";
import { gapLines, verdictText } from "../ui/reasons";
import { createVfx } from "../vfx/index";
import { deckLibrary } from "./deckLibrary";
import { decksFor, describe, seatDecks } from "./formats";
import { identify, narrate, SILENT, Sources } from "./narrate";
import { forget, intact, recall, remember, type Kept } from "./kept";
import { faceOf, homeOf, kindSamples, printed, readPack, unreadOf, words, type Collection } from "./pack";
import {
  abilityText, brief, chosenModes, costLines, enterLines, madeMana, modeWords, onlyTrigger, parseTrigger, shownSide, UNKNOWN, type Ability,
} from "./reading";
import { restore, save } from "./store";
import { goesOn, newSeries, record, score, type Series } from "./series";
import { Table } from "./table";
import { isTall } from "./layout";
import { menuPose, tablePose, World } from "./world";

const RIVALS = ["Marrowquill", "Sable Finch", "Old Tamsin", "Brackwater", "Ysolt", "Corvane", "Hesper", "Dunmark"];
/** The usual face of each of them. */
const RIVAL_FACES = ["doctor_quill", "midnight_cat", "toadstool_sage", "tide_singer", "frost_regent", "archivist_owl", "star_reader", "ash_smith"];
const RIVAL_SLEEVE: Record<string, SleeveId> = { ziggurat: "gilded", vesper: "umbral", neon: "static", meridian: "prism" };
const RIVAL_PET: Record<string, CompanionId> = { ziggurat: "tock", vesper: "umbra", neon: "pip", meridian: "ember" };
const MAX_DATABASE = 256 * 1024 * 1024;
const MAX_DECKS = 32 * 1024 * 1024;
/** An engine call that takes longer than this gets a word on screen. */
const MOMENT = 600;
/** The engine works on an import for this long between two reports. */
const SLICE = 100;
/** An opening of the remembered cards that takes longer than this can be skipped. */
const LONG_START = 3000;
/** The hand limit of a player without one. */
const NO_LIMIT = 9223372036854775807n;

/** A collection in an engine of its own, ready to replace the one in use. */
interface Ready { host: Host; collection: Collection; formats: FormatInfo[]; editor: MenuState["editor"] }

/** One running match. Leaving it settles every open wait. */
interface Match {
  setup: MatchSetup;
  series: Series;
  host: Host;
  table: Table;
  viewer: string | null;
  sources: Sources;
  /** Name of the one card that the last answer chose. A question about a card on its way in may come next. */
  picked: string | null;
  /** The ability that the viewer is activating. Its own object is in no view until all its choices are made. */
  announced: { name: string; text: string } | null;
  frame: Frame | null;
  names: Map<string, string>;
  avatars: Map<string, string>;
  humans: Set<string>;
  /** Life totals on display. They follow the hits, not the engine. */
  lives: Map<string, number>;
  log: HudState["log"];
  /** What the engine cannot do yet for the cards of the decks, by card id. */
  unread: Map<string, string[]>;
  paused: boolean;
  over: boolean;
  gone: boolean;
  /** The engine has been busy for more than a moment. */
  slow: boolean;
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
  private showcase?: Promise<Collection>;
  private formats: FormatInfo[] = [];
  private editor?: MenuState["editor"];
  private host: Host | null = null;
  /** A fresh engine is on its way after the last one failed. */
  private mending: Promise<void> | null = null;
  /** The running import. Its cards wait in `held` while a match is on screen or the deck builder is open. */
  private job: AbortController | null = null;
  private held: (Ready & { kept: Kept | null }) | null = null;
  private progress: ImportProgress | null = null;
  private notice = "";
  /** The notice is good news. */
  private good = false;
  /** Matches that are being set up. */
  private starting = 0;
  private storing: Promise<void> = Promise.resolve();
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
      importCollection: (db, decks) => void this.bring((signal) => this.pick(db, decks, signal)),
      updateCollection: (update) => void this.bring((signal) => this.renew(update, signal)),
      cancelImport: () => this.cancelImport(),
      leaveBuilder: () => {
        if (this.progress?.held === "builder") this.release();
      },
      restoreCollection: () => void this.bring(async () => ({ collection: await this.showcaseSet(), kept: null })),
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
        const { match } = this;
        if (!match) return;
        if (goesOn(match.series)) void this.nextGame(match);
        else void this.start({ ...match.setup, seed: match.setup.seed + 1n });
      },
      leave: () => this.leave(),
      saveReplay: () => void this.saveReplay(),
    });
    this.apply(this.settings, false);
    this.listen(canvas);
  }

  /* ------------------------------------------------------------------ boot */

  /** `skip` is there while the player may go on without the remembered cards. */
  async boot(report: (step: string, progress?: ImportProgress, skip?: () => void) => void) {
    // Asked for early, so the first bars are ready when the first click unlocks sound.
    this.sound.scene("menu");
    let problem = "", spoiled = false;
    if (this.query.has("watch") || !(await this.reopen(report).catch(async (error) => {
      console.warn(error);
      // Only damaged cards are worth nothing. Any others may open with another version.
      const kept = await recall().catch(() => null);
      spoiled = !kept || !(await intact(kept.database));
      problem = spoiled ? "Your imported cards could not be opened. Import the files again in the settings."
        : "Your imported cards could not be opened this time. They are still on this device, and the next start tries again.";
    }))) {
      report("Shuffling the showcase decks");
      const showcase = await this.showcaseSet();
      report("Waking the rules engine");
      this.swap(await this.prepare(showcase, new AbortController().signal, () => {}));
      if (spoiled) this.keep(null);
    }
    report("Raising the battlefield");
    this.stage.rig.move(menuPose(innerWidth / innerHeight), 0);
    await this.world.enter(this.home());
    void this.world.invite("mine", this.loadout.companion);
    if (this.query.has("watch")) {
      await this.start({
        format: this.query.get("format") ?? this.collection.pack.formatId ?? "core-duel", seed: BigInt(this.query.get("seed") ?? 7),
        battlefield: BATTLEFIELDS.find((b) => b.id === this.query.get("place"))?.id ?? "auto", bestOf: this.query.get("best") === "3" ? 3 : 1,
        seats: (this.query.get("decks") ?? "0,1").split(",").map(Number).map((deck) => ({ human: false, deck, difficulty: "adept" as const })),
      });
    } else this.menus.show("home", this.state());
    if (problem || this.notice) this.tell(problem || this.notice);
    this.loop();
  }
  /** Opens the cards of an earlier visit. False when there are none or the player does not want to wait. */
  private async reopen(report: (step: string, progress: ImportProgress, skip?: () => void) => void): Promise<boolean> {
    const stop = new AbortController(), { signal } = stop;
    let last = READING, skip: (() => void) | undefined;
    const show = (p: ImportProgress) => report(p.steps[p.current], (last = p), skip);
    const timer = setTimeout(() => {
      skip = () => stop.abort();
      show(last);
    }, LONG_START);
    try {
      const skipped = new Promise<null>((done) => signal.addEventListener("abort", () => done(null)));
      const kept = await Promise.race([recall(), skipped]);
      if (!kept) return false;
      show(READING);
      const collection = collect(kept);
      this.swap(await this.prepare(collection, signal, show));
      const receipt = collection.receipt ?? null;
      if (receipt !== kept.receipt) {
        this.storing = this.storing.then(() => remember({ ...kept, receipt })).catch(() => {});
        // The first start with another version of the engine.
        if (collection.aside) this.notice = asideText(collection.aside);
      }
      return true;
    } catch (error) {
      if (signal.aborted) return false;
      throw error;
    } finally {
      clearTimeout(timer);
    }
  }
  private showcaseSet(): Promise<Collection> {
    return this.showcase ??= Promise.all([this.download("data/lumen.fpdb"), this.download("data/lumen.json")]).then(([database, pack]) => ({
      label: "Showcase set", showcase: true, database, pack: readPack(JSON.parse(new TextDecoder().decode(pack))),
    })).catch((error) => {
      this.showcase = undefined;
      throw error;
    });
  }
  private async download(path: string) {
    const response = await fetch(new URL(path, document.baseURI));
    if (!response.ok) throw new Error("Could not load " + path + ". Reload the page to try again.");
    return new Uint8Array(await response.arrayBuffer());
  }

  /** Loads a collection into a fresh engine. The current one stays in use. */
  private async prepare(next: Collection, signal: AbortSignal, report: (progress: ImportProgress) => void): Promise<Ready> {
    signal.throwIfAborted();
    const host = connect(), stop = () => host.close();
    signal.addEventListener("abort", stop);
    try {
      let at = await host.begin(next.database, next.receipt ?? null, next.update);
      if (next.update) {
        if (!at.database) throw new Error(at.update?.kept ? "This update is for other versions of your cards, so nothing was changed." : "Your cards already have this update.");
        Object.assign(next, { database: at.database, changes: at.update, update: undefined });
      }
      for (; at.step !== "DONE"; at = await host.work(SLICE)) report(engineProgress(at));
      next.receipt = at.receipt ?? null;
      next.aside = at.aside;
      const formats = at.formats ?? [], checking = engineProgress(at);
      const playable: FormatInfo[] = [], ready = new Set<string>();
      const fit = next.pack.fit ??= new Map();
      for (const [i, f] of formats.entries()) {
        report({ ...checking, done: i, total: formats.length });
        // A bot match in this mode runs for thousands of decisions with the showcase decks.
        if (next.showcase && f.id === "subgame") continue;
        fit.delete(f.id);
        const listings = next.pack.byFormat?.[f.id] ?? next.pack.decks;
        const { decks, defaults } = decksFor(next.pack, f.id);
        const seats = Array.from({ length: Math.max(f.min, listings.length) }, (_, i) => defaults[i] ?? i % decks.length);
        // A format that takes only some of the supplied decks offers those. One that takes none starts in the deck builder.
        if (!(await host.valid(f.id, seatDecks(next.pack, f.id, seats)))) {
          const good: typeof listings = [];
          for (const d of listings) if (await host.valid(f.id, [d.deck])) good.push(d);
          fit.set(f.id, good);
        }
        if (fit.get(f.id)?.length !== 0) ready.add(f.id);
        playable.push(describe(f));
      }
      if (!ready.size) throw new Error("No format accepts these decks.");
      const order = (id: string) => (id === next.pack.formatId ? 0 : ready.has(id) ? 1 : 2);
      const editor = await deckLibrary(next, playable, host);
      signal.throwIfAborted();
      return { host, collection: next, editor, formats: playable.sort((a, b) => order(a.id) - order(b.id)) };
    } catch (error) {
      host.close();
      throw error;
    } finally {
      signal.removeEventListener("abort", stop);
    }
  }
  private swap({ host, collection, formats, editor }: Ready) {
    this.host?.close();
    Object.assign(this, { host, collection, formats, editor });
  }

  /** One import at a time. It goes on when the settings are closed, and a match on screen keeps its cards. */
  private async bring(find: (signal: AbortSignal) => Promise<{ collection: Collection; kept: Kept | null }>) {
    if (this.job) return;
    const { signal } = this.job = new AbortController();
    this.notice = "";
    this.follow(READING);
    try {
      const { collection, kept } = await find(signal);
      const ready = await this.prepare(collection, signal, (progress) => this.follow(progress));
      const { database, receipt = null, home } = collection;
      this.held = { ...ready, kept: kept && { ...kept, database, receipt, home } };
      this.release();
    } catch (error) {
      if (signal.aborted) return;
      this.job = null;
      this.follow(null);
      this.tell(message(error));
    }
  }
  private async pick(db: File, decks: File, signal: AbortSignal) {
    if (db.size > MAX_DATABASE || decks.size > MAX_DECKS) throw new Error(TOO_LARGE);
    const [text, bytes] = await Promise.all([decks.text(), db.arrayBuffer()]);
    signal.throwIfAborted();
    const kept: Kept = { label: words(db.name.replace(/\.[^.]*$/, "")).slice(0, 60), database: new Uint8Array(bytes), decks: text, receipt: null };
    return { collection: collect(kept), kept };
  }
  /** The remembered cards with a card update. Their saved decks stay. */
  private async renew(file: File, signal: AbortSignal) {
    if (file.size > MAX_DATABASE) throw new Error(TOO_LARGE);
    const now = this.collection;
    const [bytes, kept] = await Promise.all([file.arrayBuffer(), this.storing.then(recall)]);
    signal.throwIfAborted();
    if (now.showcase || !kept) throw new Error("This device did not keep your cards, so they cannot be updated. Import the whole database instead.");
    const collection: Collection = {
      ...now, pack: { ...now.pack, fit: undefined, kinds: undefined }, database: kept.database, receipt: kept.receipt, update: new Uint8Array(bytes), changes: undefined,
    };
    return { collection, kept };
  }
  private cancelImport() {
    this.job?.abort();
    this.held?.host.close();
    this.job = this.held = null;
    this.follow(null);
  }
  /** Puts the new cards into use, or says what they wait for. */
  private release() {
    if (!this.held) return;
    const held = this.live || this.starting ? "match" : this.menus.building ? "builder" : null;
    if (!held) return this.adopt();
    this.follow({ ...this.progress!, held });
    if (this.live) this.hud.toast(HELD.match);
  }
  /** Puts the new cards into use. A paused match ends. */
  private adopt() {
    const { held } = this;
    if (!held) return;
    this.job = this.held = null;
    this.swap(held);
    this.follow(null);
    if (this.match) this.leave();
    else if (this.menus.visible) this.menus.update(this.state());
    const { changes } = held.collection;
    if (changes) this.tell(changedText(changes), true);
    this.keep(held.kept);
  }
  /** Remembers a collection for the next start, or forgets the last one. */
  private keep(kept: Kept | null) {
    // A full disk may have room once the earlier collection is gone.
    const run = () => kept ? remember(kept).catch(() => forget().then(() => remember(kept))) : forget();
    this.storing = this.storing.then(run).catch(() => {
      if (!kept) this.tell("The imported cards could not be removed from this device.");
      else if (this.collection.database === kept.database) this.tell("These cards could not be kept on this device. They are in use now, but you must import them again next time.");
    });
  }
  private follow(progress: ImportProgress | null) {
    this.progress = progress;
    this.menus.importing(progress, this.notice, this.good);
  }
  /** Tells how an import ended. The settings show it, and any other screen gets a message when something is wrong. */
  private tell(notice: string, good = false) {
    this.notice = notice;
    this.good = good;
    this.follow(this.progress);
    if (good) return;
    if (!this.menus.visible) this.hud.toast(notice, "error");
    else if (this.menus.screen !== "settings") this.menus.error(notice);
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
    root.dataset.lxStill = String(next.reducedMotion);
    root.dataset.quality = this.stage.quality.tier;
    setHaloPatterns(next.patternHalos);
    if (this.match) {
      this.match.table.timeline.speed = next.speed;
      this.match.host.preferences(this.preferences()).catch(() => {});
    }
    if (store) this.persist();
  }
  private preferences(): Preferences {
    const { autoPass, autoTap, orderGraveyard, stopOwnSpell, stopEndStep } = this.settings;
    return { autoPass, autoTap, orderGraveyard, stopOwnSpell, stopEndStep };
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
      gaps: {
        decks: async (format, choices) => this.host!.gaps(deckCards(seatDecks(pack, format, choices))),
        cards: async (list) => this.host!.gaps(list),
      },
      editor: this.editor, decks: pack.decks, decksFor: (format) => decksFor(pack, format), formats: this.formats,
      cards: ids.map((id) => printed(id, pack, this.loadout)), collection: label, aside: this.collection.showcase ? null : this.collection.aside ?? 0,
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

  /** `series` continues a match with its next game. */
  private async start(setup: MatchSetup, series?: Series) {
    this.starting++;
    try {
      await this.deal(setup, series);
    } finally {
      this.starting--;
      // Without a match nothing holds the new cards back.
      if (!this.match && !this.starting) this.release();
    }
    if (!this.match && this.host?.dead) this.mend(this.host);
  }
  private async deal(setup: MatchSetup, going?: Series) {
    this.endMatch();
    this.show(null);
    this.screen = null;
    await this.mending;
    const host = this.host!;
    const { pack } = this.collection;
    const { decks } = decksFor(pack, setup.format);
    // The decks of a match stay as they were when it began, whatever happens in the deck builder.
    const series = going ?? newSeries(setup.bestOf, setup.seed, setup.seats.map((s) => decks[s.deck] ?? decks[0]),
      seatDecks(pack, setup.format, setup.seats.map((s) => s.deck)));
    const { listings: decksUsed, decks: seated } = series;
    let first: Frame;
    const slow = setTimeout(() => this.menus.busy(true), MOMENT);
    pack.kinds ??= await host.kinds(kindSamples(pack)).catch(() => undefined);
    try {
      if (!decks.length) throw new Error("Build a deck for this format first.");
      first = await host.create({
        format: setup.format, seed: setup.seed, decks: seated, first: series.first,
        seats: setup.seats.map(({ human, difficulty }) => ({ human, difficulty })),
        preferences: this.preferences(),
      });
    } catch (error) {
      if (!this.menus.visible) this.menus.show("play", this.state());
      this.menus.error(message(error));
      return;
    } finally {
      clearTimeout(slow);
      this.menus.busy(false);
    }
    const unread: Match["unread"] = new Map();
    void host.gaps(deckCards(seated)).then((gaps) => {
      for (const [id, gap] of Object.entries(gaps)) unread.set(id, gapLines(gap));
    }, () => {});
    const ids = first.view.players.map((p) => p.playerId);
    const humans = new Set(ids.filter((_, i) => setup.seats[i].human));
    const solo = humans.size === 1 ? [...humans][0] : null;
    const lives = new Map<string, number>();
    const names = new Map<string, string>(), avatars = new Map<string, string>(), sleeves = new Map<string, SleeveId>();
    let rival = Number(BigInt.asUintN(16, series.seed)) % RIVALS.length;
    const worn = new Set(solo ? [this.loadout.avatar] : []);
    ids.forEach((id, i) => {
      const deck = decksUsed[i];
      const mine = id === solo;
      // Imported decks have no face of their own.
      const face = mine ? this.loadout.avatar : freePortrait([deck.hero, humans.has(id) ? undefined : RIVAL_FACES[rival % RIVAL_FACES.length]], worn);
      worn.add(face);
      names.set(id, mine ? this.loadout.name : humans.has(id) ? `Player ${i + 1}` : RIVALS[rival++ % RIVALS.length]);
      avatars.set(id, face);
      sleeves.set(id, mine ? this.loadout.sleeve : RIVAL_SLEEVE[deck.id ?? ""] ?? SLEEVES[i % SLEEVES.length].id);
    });
    const lead = decksUsed[Math.max(0, ids.indexOf(solo ?? ""))];
    const wanted = setup.battlefield !== "auto" ? setup.battlefield : this.loadout.battlefield !== "auto" ? this.loadout.battlefield : homeOf(lead) ?? "ziggurat";
    const foe = decksUsed.find((_, i) => ids[i] !== solo && !humans.has(ids[i])) ?? decksUsed[1];
    const pet = RIVAL_PET[foe?.id ?? ""] ?? "tock";
    const slugs = new Set<string>();
    for (const d of seated) for (const c of d.main) {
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
      setup, series, host, table, viewer: solo, sources: new Sources(), picked: null, announced: null, frame: null, names, avatars, humans, lives,
      log: [], unread, paused: false, over: false, gone: false, slow: false, wake: null, unpause: null,
    };
    this.match = match;
    if (series.bestOf > 1) this.note(match, `Game ${series.game}, best of ${series.bestOf}`, null);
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
    while (frame.mode === "auto" && frame.decisions < skip) frame = { ...(await this.advance(match)), events: [] };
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
      const lines = before ? narrate(frame.events, before, view, (id) => this.label(id, before)) : [];
      for (const line of lines) this.note(match, line.text, line.seat);
      // Nothing on the table shows these, so the player hears them at once.
      const results = lines.filter((line) => line.loud).map((line) => line.text);
      if (results.length) this.hud.toast(results.join(" "));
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
        const [next] = await Promise.all([this.advance(match), match.table.timeline.wait(quiet ? 0.02 : 0.24)]);
        frame = next;
      } else if (mode === "handoff") {
        this.hud.handoff(match.names.get(frame.chooser ?? "") ?? "Next player");
        frame = await this.wait(match);
        this.hud.handoff(null);
      } else frame = await this.ask(match, frame);
    }
  }

  /** Runs one engine call and says so when it takes longer than a moment. */
  private async timed(match: Match, call: () => Promise<Frame>): Promise<Frame> {
    const timer = setTimeout(() => {
      match.slow = true;
      if (this.match === match) this.refresh();
    }, MOMENT);
    try {
      return await call();
    } finally {
      clearTimeout(timer);
      if (match.slow) {
        match.slow = false;
        if (this.match === match) this.refresh();
      }
    }
  }
  private async advance(match: Match): Promise<Frame> {
    for (;;) {
      try {
        return await this.timed(match, () => match.host.next());
      } catch (error) {
        await this.trouble(match, error);
      }
    }
  }
  /** Lets the player try a failed call again. Going back to the menu ends the match. */
  private async trouble(match: Match, error: unknown) {
    if (match.gone) throw error;
    console.error(error);
    await new Promise<void>((done) => this.hud.trouble({
      reason: message(error) + (match.host.dead ? " This match can’t go on." : ""),
      retry: match.host.dead ? undefined : done,
      leave: () => {
        this.leave();
        this.mend(match.host);
        done();
      },
    }));
    if (match.gone) throw error;
  }
  /** Loads the same cards into a fresh engine, unless other cards have replaced the failed one. */
  private mend(failed: Host) {
    if (this.host !== failed) return;
    this.mending ??= this.prepare(this.collection, new AbortController().signal, () => {}).then((ready) => {
      if (this.host !== failed) return ready.host.close();
      this.swap(ready);
      if (this.menus.visible) this.menus.update(this.state());
    }, (error) => this.menus.error(message(error))).finally(() => (this.mending = null));
  }

  /** Waits for a click that names the next engine call. A refused call asks again. */
  private async wait(match: Match): Promise<Frame> {
    for (;;) {
      const next = await new Promise<() => Promise<Frame>>((resolve) => (match.wake = resolve));
      match.wake = null;
      try {
        return await this.timed(match, next);
      } catch (error) {
        if (match.gone) throw error;
        if (match.host.dead) await this.trouble(match, error);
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
    const send = (answer: Answer) => match.wake?.(async () => {
      this.settle();
      const next = await match.host.answer(answer);
      this.told(match, q, answer);
      return next;
    });
    const { view } = frame;
    const context: DecisionContext = {
      label: (id) => this.label(id), face: (id) => this.face(id), portrait: this.deps.portrait, manaGlyph, sound: this.sound,
      avatar: (id) => { const art = faceArt(match.avatars.get(id) ?? ""); return art ? this.deps.artUrl(art) : null; },
      onTable: (id) => match.frame!.view.zones.battlefield.some((c) => c.objectId === id),
      ability: (object, id) => this.ability(object, id), legal: (answer) => match.host.legal(answer),
      canMulligan: q.choiceType === "MULLIGAN_DECISION", casting: frame.casting ? this.label(frame.casting) : null,
      cancel: frame.canCancel ? () => this.takeBack(match) : undefined,
      passTurn: frame.canPassTurn ? () => this.passTurn(match) : undefined,
      about: this.asking(match, frame, q), modes: this.modeTexts(frame, q),
      cost: (label, object) => {
        const c = this.known(object ?? frame.casting ?? "");
        return c ? costLines(this.says(c), abilitiesOf(c), label) : [label];
      },
      side: (id, index) => {
        const c = this.known(id), names = c?.cardDefId ? printed(c.cardDefId, this.collection.pack).name.split(" // ") : [];
        return names.length > 1 && !c?.status?.faceDown ? names[index] ?? null : null;
      },
      beside: frame.beside, kinds: this.collection.pack.kinds,
      card: (id) => (this.collection.pack.cards?.[id] ? printed(id, this.collection.pack) : null),
      trigger: (label) => this.trigger(label), effect: (label) => this.effect(label), cardNames: () => this.cardNames(), preview: frame.paymentPreview,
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
  private passTurn(match: Match) {
    match.wake?.(async () => {
      this.settle();
      return match.host.passTurn();
    });
  }
  /** Takes back the spell being cast. When that failed the player hears so, and sees what happened. */
  private takeBack(match: Match) {
    match.wake?.(async () => {
      this.settle();
      const next = await match.host.cancel();
      if (next.notCancelled) this.hud.toast("This spell can't be taken back any more. The match goes on from here.");
      return next;
    });
  }
  /** Remembers what an answer means for the stack, and logs the choices no event tells about. */
  private told(match: Match, q: PendingChoice, answer: Answer) {
    if (match.gone) return;
    const a = typeof answer === "object" ? answer : null;
    const one = a && "submitObjectSelection" in a && a.submitObjectSelection.objects.length === 1 ? this.label("OBJ_" + a.submitObjectSelection.objects[0]) : UNKNOWN;
    match.picked = one === UNKNOWN ? null : one;
    if (q.choiceType === "PRIORITY_ACTION") {
      const using = a && "activate" in a ? { source: "OBJ_" + a.activate.object, ability: a.activate.ability_id } : null;
      match.sources.start(using);
      const c = using ? this.known(using.source) : undefined;
      match.announced = using && c?.cardDefId ? { name: capital(this.label(using.source)), text: this.line(c, using.ability) || this.says(c) } : null;
    }
    if (!a || q.hidden) return;
    const who = match.names.get("PLAYER_" + q.chooser) ?? "A player";
    if (q.choiceType === "CHOOSE_MODES" && "selectModes" in a) {
      const texts = this.modeTexts(match.frame, q) ?? q.payload.labels;
      // The log has no pictures of mana, so a color is only named.
      const said = a.selectModes.modes.map((i) => (/^[WUBRGC]+$/.test(q.payload.labels[i]) ? texts[i].replace(/^\S+ /, "") : texts[i])).filter(Boolean);
      if (said.length) this.note(match, `${who} chooses: ${said.join(" / ")}`, "PLAYER_" + q.chooser);
    } else if (q.choiceType === "CHOOSE_REPLACEMENT_EFFECT" && "selectReplacement" in a) {
      const effect = q.payload.effects[a.selectReplacement.index];
      if (effect !== undefined) this.note(match, `${who} applies this first: ${this.effect(effect).name}.`, "PLAYER_" + q.chooser);
    }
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
    this.hud.banner(mine ? "Your turn" : `${name}’s turn`, (match.series.bestOf > 1 ? `Game ${match.series.game} · ` : "") + `Turn ${turnNumber}`, mine ? "mine" : match.viewer ? "theirs" : "neutral");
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
    const { series } = match, seats = frame.view.players.map((p) => p.playerId);
    record(series, problem ? [] : winners.map((w) => seats.indexOf(w)));
    this.refresh();
    this.react({ type: "gameover", won });
    this.vfx.victory(won);
    this.sound.sfx(won ? "victory" : won === false ? "defeat" : "draw.game");
    this.world.companion("mine")?.emote(won === false ? "lose" : "win");
    const who = winners.map((w) => match.names.get(w)).join(" & ");
    this.hud.gameOver({
      won, title: problem ?? (won ? "Victory" : won === false ? "Defeat" : winners.length ? `${who} wins` : "Draw"),
      reason: problem ? `This ${series.bestOf > 1 ? "game" : "match"} cannot go on.` : words(frame.over?.reason ?? ""),
      turns: Number(frame.view.turnInfo.turnNumber), hash: frame.view.stateHash,
      stats: [
        ["Damage to players", String(table.stats.damage)], ["Biggest hit", String(table.stats.biggest)],
        [spectator ? "Spells cast" : "Spells you cast", String(table.stats.cast)], ["Creatures fallen", String(table.stats.fallen)],
        ["Decisions", String(frame.decisions)],
      ],
      match: series.bestOf > 1 ? { score: this.score(match), goesOn: goesOn(series) } : undefined,
    });
    document.body.dataset.state = "over";
  }
  private score(match: Match) {
    const seats = match.frame!.view.players.map((p) => p.playerId), me = match.humans.size === 1 ? seats.indexOf([...match.humans][0]) : null;
    return score(match.series, seats.map((id) => match.names.get(id) ?? "A player"), me);
  }
  /** Every person at the table may change cards, one after the other. Then the next game begins. */
  private async nextGame(match: Match) {
    const { series, setup } = match, { pack } = this.collection, game = series.game + 1;
    const names = match.frame!.view.players.map((p) => match.names.get(p.playerId) ?? "A player");
    const people = setup.seats.flatMap((s, i) => (s.human ? [i] : []));
    // A computer player always wants to start.
    const decks = [...series.decks];
    let first = series.chooser;
    for (const i of people) {
      const other = 1 - i, chooses = series.chooser === i;
      const answer = await new Promise<{ deck: Deck; first: boolean } | null>((done) => this.hud.sideboard({
        player: names[i], cover: people.length > 1, title: people.length > 1 ? `${names[i]}: before game ${game}` : `Before game ${game}`,
        score: this.score(match), action: people.at(-1) === i ? `Start game ${game}` : "Done",
        deck: decks[i], original: series.original[i], face: (id) => printed(id, pack, people.length === 1 ? this.loadout : undefined),
        check: (deck) => match.host.checkDeck(setup.format, deck), opponent: chooses ? names[other] : null,
        starts: series.chooser === null ? "Chance decides who starts."
          : people.includes(other) ? `${names[other]} lost last and chooses who starts.` : `${names[other]} lost last and goes first.`,
        done: (deck, starts) => done({ deck, first: starts }), leave: () => done(null),
      }));
      if (this.match !== match) return;
      if (!answer) return this.leave();
      decks[i] = answer.deck;
      if (chooses) first = answer.first ? i : other;
    }
    await this.start({ ...setup, seed: setup.seed + 1n }, { ...series, decks, game, first });
  }
  private endMatch() {
    const { match } = this;
    if (!match) return;
    match.gone = true;
    match.unpause?.();
    this.settle();
    match.table.dispose();
    this.hud.gameOver(null);
    this.hud.sideboard(null);
    this.hud.trouble(null);
    this.hud.handoff(null);
    this.hud.inspect(null);
    this.hud.hide();
    this.match = null;
  }
  private leave() {
    this.endMatch();
    this.adopt();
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

  /** The whole match as a file that the engine can play again. */
  private async saveReplay() {
    const { match } = this;
    // The file holds hidden cards too.
    if (!match?.over) return;
    try {
      const bytes = await match.host.replay();
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: "application/octet-stream" }));
      link.download = "lumen-match.fpreplay";
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
    } catch (error) {
      this.hud.toast(message(error), "error");
    }
  }

  /* ------------------------------------------------------------------- hud */

  private note(match: Match, text: string, seat: string | null) {
    const id = (match.log.at(-1)?.id ?? 0) + 1;
    match.log.push({ id, text, tone: seat === null ? "system" : seat === match.viewer ? "mine" : "theirs" });
    if (match.log.length > 300) match.log.splice(0, 100);
  }
  private label(id: string, also?: View): string {
    const { match } = this;
    if (!match) return UNKNOWN;
    const seat = match.names.get(id);
    if (seat) return seat;
    if (id.startsWith("PLAYER_")) return "a player";
    const z = also?.zones;
    const old = z && [...z.battlefield, ...z.stack, ...z.command, ...z.exile, ...Object.values(z.graveyards).flat()].find((c) => c.objectId === id);
    // The log outlives a handoff, so it never names what only one person may look at.
    const c = this.find(id) ?? old ?? (also ? undefined : match.frame?.revealed?.[id]) ?? match.sources.card(id);
    if (c?.status?.faceDown) return "A face-down card";
    if (!c?.cardDefId) return UNKNOWN;
    const name = faceOf(c, this.collection.pack)?.name ?? words(c.cardDefId);
    return shownSide(name, "", c.evaluatedCharacteristics?.name ?? undefined).name;
  }
  /** A card that the viewer sees now, that the open question shows, or that was seen before it left. */
  private known(id: string): CardView | undefined {
    return this.find(id) ?? this.match?.frame?.revealed?.[id] ?? this.match?.sources.card(id);
  }
  /** What the side of a card that shows now says. Empty while its identity is hidden. */
  private says(c: CardView): string {
    const card = c.status?.faceDown ? undefined : this.collection.pack.cards?.[c.cardDefId ?? ""];
    return card ? shownSide(card.name ?? "", card.description ?? "", c.evaluatedCharacteristics?.name ?? undefined).text : "";
  }
  /** Which card or ability asks, and what it says. */
  private asking(match: Match, frame: Frame, q: PendingChoice): { name: string; text: string } | null {
    if (["PRIORITY_ACTION", "DECLARE_ATTACKERS", "DECLARE_BLOCKERS", "MULLIGAN_DECISION", "PREGAME_ACTION", "SHORTCUT_RESPONSE", "ORDER_SIMULTANEOUS_TRIGGERS"].includes(q.choiceType)) return null;
    const rule = q.reason.cr ?? "", id = q.reason.source === null ? "" : "OBJ_" + q.reason.source;
    // While mana is made for a spell, the source of the mana can ask as well.
    const cast = frame.casting && (!id || id === frame.casting || !this.known(id)?.cardDefId) ? frame.casting : "";
    if (cast) {
      const c = this.known(cast);
      return c?.cardDefId ? { name: this.label(cast), text: this.says(c) } : null;
    }
    if (/\b(514|704)\./.test(rule)) return null;
    const c = id ? this.known(id) : undefined;
    if (/\b616\.1/.test(rule)) return c?.cardDefId ? { name: this.label(id), text: enterLines(this.says(c)) } : match.picked ? { name: match.picked, text: "" } : null;
    if (!c && match.announced && /\b60[12]\./.test(rule)) return match.announced;
    const top = frame.stack[0], shown = frame.view.zones.stack[0];
    if (top && shown?.cardDefId && !/\b603\.3/.test(rule) && (!c || [top.source, top.object, shown.objectId].includes(id) || c.cardDefId === shown.cardDefId)) {
      const line = top.kind === "spell" ? "" : this.abilityLine(shown, top.kind, shown.announcement?.abilityId ?? match.sources.ability(shown.objectId));
      return { name: capital(this.label(shown.objectId)), text: line || this.says(shown) };
    }
    if (!c?.cardDefId) return null;
    const text = this.says(c);
    return { name: capital(this.label(id)), text: (/\b603\.3/.test(rule) && onlyTrigger(text)) || text };
  }
  /** Words of the modes that a question offers. */
  private modeTexts(frame: Frame | null, q: PendingChoice): string[] | undefined {
    if (q.choiceType !== "CHOOSE_MODES") return undefined;
    const c = [frame?.casting, q.reason.source === null ? null : "OBJ_" + q.reason.source].map((id) => (id ? this.known(id) : undefined)).find((x) => x?.cardDefId);
    return modeWords(c ? this.says(c) : "", q.payload.labels, frame?.modePlaces);
  }
  private find(id: string): CardView | undefined {
    return this.match?.table.object(id) ?? this.search(this.match?.frame?.view, id);
  }
  /** Face of a visible card, or of a library card that the open decision shows. */
  private face(id: string): CardFace | null {
    const shown = this.match?.table.face(id);
    if (shown) return shown;
    const c = this.find(id) ?? this.match?.frame?.revealed?.[id];
    return c ? faceOf(c, this.collection.pack, c.ownerId === this.match?.viewer ? this.loadout : undefined) : null;
  }
  private search(view: View | undefined, id: string): CardView | undefined {
    if (!view) return undefined;
    const z = view.zones;
    for (const list of [z.battlefield, z.stack, z.command, z.exile, ...Object.values(z.graveyards), ...Object.values(z.hands)])
      for (const c of list) if ("objectId" in c && c.objectId === id) return c as CardView;
    return undefined;
  }
  /** Printed line of an ability, or its keyword. Empty when neither is known. */
  private line(c: CardView | undefined, abilityId: string): string {
    if (!c?.cardDefId || c.status?.faceDown) return "";
    const abilities = abilitiesOf(c), text = this.says(c);
    // "kw4.k1" is a part of "kw4", which may be the one that is printed.
    for (let id = abilityId; id; id = id.includes(".") ? id.slice(0, id.lastIndexOf(".")) : "") {
      const keyword = abilities.find((a) => a.abilityId === id)?.keyword;
      const found = abilityText(text, abilities, id) || (keyword ? costLines(text, abilities, keyword)[0] : "");
      if (found) return found;
    }
    return "";
  }
  private ability(object: string, abilityId: string): string {
    const line = this.line(this.known(object), abilityId), made = madeMana(abilityId);
    // Paying life or something else for the mana still has to be said.
    return !made || (line && !/^\{T\}: Add [^.]*\.?$/i.test(brief(line)) && line !== made) ? [made, line].filter(Boolean).join(" · ") : made;
  }
  /** What a stack entry does. Without an id only the one ability of its kind can be meant. */
  private entryText(c: CardView, kind: string, abilityId: string | undefined, modes: [number, number][]): string {
    const said = c.cardDefId && !c.status?.faceDown ? chosenModes(this.says(c), modes) : [];
    const chosen = said.length ? "Chosen: " + said.join(" / ") : "";
    return [kind === "spell" ? "" : this.abilityLine(c, kind, abilityId), chosen].filter(Boolean).join("\n");
  }
  private abilityLine(c: CardView, kind: string, abilityId: string | undefined): string {
    if (abilityId) return this.line(c, abilityId);
    const same = abilitiesOf(c).filter((a) => a.kind === kind.toUpperCase());
    return same.length === 1 && same[0].abilityId ? this.line(c, same[0].abilityId) : "";
  }
  private trigger(label: string): TriggerInfo | null {
    const t = parseTrigger(label);
    if (!t) return null;
    const c = t.source ? this.known(t.source) : undefined;
    return {
      name: capital(t.source ? this.label(t.source) : UNKNOWN), text: this.line(c, t.ability),
      face: c && !c.status?.faceDown ? faceOf(c, this.collection.pack) : null, about: t.about.map((id) => this.label(id)),
    };
  }
  /** A replacement effect comes as "object:ability" or as a bare ability id. Then its card is named only when no other card fits. */
  private effect(label: string): { name: string; text: string } {
    const own = /^(\d+):(\S+)$/.exec(label);
    if (own) {
      const c = this.known("OBJ_" + own[1]);
      return c?.cardDefId && !c.status?.faceDown ? { name: this.label("OBJ_" + own[1]), text: this.line(c, own[2]) || enterLines(this.says(c)) } : { name: "An effect", text: "" };
    }
    const z = this.match?.frame?.view.zones;
    const fits = z ? [...z.battlefield, ...z.stack, ...z.command, ...z.exile, ...Object.values(z.graveyards).flat()].filter((c) =>
      c.cardDefId && !c.status?.faceDown && abilitiesOf(c).some((a) => a.abilityId === label)) : [];
    if (new Set(fits.map((c) => c.cardDefId)).size === 1) return { name: this.label(fits[0].objectId), text: this.line(fits[0], label) };
    return { name: /\s/.test(label) && !/^(etb )?effect \S+$/i.test(label) ? label : "An effect", text: "" };
  }
  private cardNames(): string[] {
    return Object.entries(this.collection.pack.cards ?? {}).filter(([, m]) => !m.token).map(([id, m]) => m.name || words(id));
  }
  /** What a seat's plate shows besides life, zones, mana and counters. */
  private marks(p: PlayerView, view: View): string[] {
    const { match } = this;
    const more = p as PlayerView & {
      maxHandSize?: Integer; designations?: { companion?: string; speed?: Integer | null; citysBlessing?: boolean; ringTemptCount?: Integer };
    };
    const turn = view.turnInfo as View["turnInfo"] & { monarch?: string | null; initiative?: string | null };
    const marks: string[] = [], limit = more.maxHandSize, d = more.designations;
    if (p.playerId === turn.activePlayerId && p.landsPlayedThisTurn !== null) marks.push(`Lands ${p.landsPlayedThisTurn}/${p.landPlaysAllowed}`);
    if (limit !== undefined && Number(limit) !== 7) marks.push(BigInt(limit) === NO_LIMIT ? "No hand limit" : `Hand limit ${limit}`);
    for (const [card, n] of Object.entries(p.leaderDamageTaken ?? {})) {
      if (!Number(n)) continue;
      const z = view.zones;
      const c = [...z.battlefield, ...z.command, ...z.stack, ...z.exile, ...Object.values(z.graveyards).flat()].find((x) => x.cardId === card) ?? match?.sources.byCard(card);
      marks.push(`Leader damage ${n} from ${c ? this.label(c.objectId) : UNKNOWN}`);
    }
    const series = match?.series;
    if (series && series.bestOf > 1) marks.push(`Games won ${series.wins[view.players.indexOf(p)]}`);
    if (turn.monarch === p.playerId) marks.push("Monarch");
    if (turn.initiative === p.playerId) marks.push("Initiative");
    if (d?.citysBlessing) marks.push("City’s blessing");
    if (d?.speed !== undefined && d.speed !== null) marks.push(`Speed ${d.speed}`);
    if (Number(d?.ringTemptCount ?? 0)) marks.push(`Ring ${d!.ringTemptCount}`);
    if (d?.companion) marks.push(`Companion ${printed(d.companion, this.collection.pack).name}`);
    return marks;
  }
  private refresh() {
    const { match } = this;
    if (!match?.frame) return;
    const { frame } = match;
    const { view } = frame;
    const { turnInfo: turn, zones } = view;
    const halos = this.decision?.halos();
    const seats = view.players.map((p): SeatState => ({
      id: p.playerId, name: match.names.get(p.playerId) ?? "A player", avatar: match.avatars.get(p.playerId) ?? "",
      mine: p.playerId === match.viewer, human: match.humans.has(p.playerId), life: match.lives.get(p.playerId) ?? p.life, hand: p.handCount, library: p.libraryCount,
      graveyard: zones.graveyards[p.playerId]?.length ?? 0, exile: zones.exile.filter((c) => c.ownerId === p.playerId).length,
      command: zones.command.filter((c) => c.ownerId === p.playerId).length,
      mana: p.manaPool.map((m) => ({ color: (/^[WUBRG]$/.test(m.color) ? m.color : COLOR[m.color.toUpperCase()] ?? "C") as "C", amount: m.amount, restricted: m.restrictions?.length > 0 })),
      marks: this.marks(p, view),
      counters: (p.counters as Record<string, number> | undefined) ?? {}, active: p.playerId === turn.activePlayerId,
      priority: p.playerId === (frame.chooser ?? turn.priorityPlayerId), lost: !p.inGame, halo: halos?.get(p.playerId) ?? "none",
    }));
    const thinking = match.slow ? "Thinking…" : frame.chooser && frame.mode === "auto" && !match.humans.has(frame.chooser) ? `${match.names.get(frame.chooser)} is thinking` : "";
    this.hud.update({
      seats, turn: Number(turn.turnNumber), mine: turn.activePlayerId === match.viewer && match.viewer !== null, step: turn.step ?? turn.phase ?? "",
      dayNight: turn.dayNight === "DAY" || turn.dayNight === "NIGHT" ? turn.dayNight : null,
      stack: frame.stack.map((s, i) => {
        const shown = zones.stack[i];
        const source = s.object ?? s.source ?? shown?.objectId ?? "";
        const c = shown ?? this.search(view, source);
        const named = s.kind === "spell" || c?.cardDefId;
        return {
          key: shown?.objectId ?? source, title: named ? capital(this.label(shown?.objectId ?? source)) : `A${s.kind === "activated" ? "n" : ""} ${s.kind} ability`, kind: s.kind, controller: match.names.get(s.controller) ?? "A player",
          mine: s.controller === match.viewer, face: c ? faceOf(c, this.collection.pack) : null,
          text: c ? this.entryText(c, s.kind, shown?.announcement?.abilityId ?? match.sources.ability(shown?.objectId ?? ""), (shown && frame.modes?.[shown.objectId]) ?? []) : "",
          unread: unreadOf(c, match.unread),
          targets: s.targets.filter((t) => t !== null).map((t) => this.label(/^STACK_/.test(t) ? zones.stack[Number(t.slice(6))]?.objectId ?? t : t)),
        };
      }),
      status: thinking, spectating: match.humans.size === 0 || (match.viewer === null && frame.mode === "auto"), paused: match.paused,
      hands: match.humans.size > 0, canConcede: match.viewer !== null && !match.over, series: match.series.bestOf > 1, autoPass: this.settings.autoPass, log: match.log,
    });
    document.body.dataset.state = match.over ? "over" : frame.mode;
    document.body.dataset.decisions = String(frame.decisions);
    document.body.dataset.turn = String(turn.turnNumber);
  }
  private browse(player: string, zone: ZoneName) {
    const { match } = this;
    if (!match?.frame) return;
    const z = match.frame.view.zones;
    if (zone === "library") return this.browseLibrary(player);
    const list: CardView[] = zone === "graveyard" ? z.graveyards[player] ?? [] : z[zone].filter((c) => c.ownerId === player);
    const shown = list.map((c) => ({ id: c.objectId, face: faceOf(c, this.collection.pack), unread: unreadOf(c, match.unread) })).filter((c) => c.face !== null);
    this.hud.zone(`${match.names.get(player)}: ${zone}`, shown.map((c) => c.face!), [], shown.map((c) => c.unread), shown.map((c) => this.playFrom(c.id)));
  }
  /** Plays a card of an open pile, or null when it can't be played now. */
  private playFrom(id: string): (() => void) | null {
    const { decision } = this;
    if (decision?.kind !== "PRIORITY_ACTION" || !decision.halos().has(id)) return null;
    return () => {
      // The moment may have passed while the pile was open.
      if (this.decision !== decision) return this.hud.toast("That card cannot be played now.");
      // Its ways to be played are on the panel already.
      if (decision.halos().get(id) !== "selected") this.choose(id);
    };
  }
  /** Library cards that the viewer knows. Those with a known place come first, from the top down. */
  private browseLibrary(player: string) {
    const { match } = this;
    const library = match!.frame!.view.zones.libraries[player] as { knownContents?: string[]; knownPositions?: Record<string, string> } | undefined;
    const placed = Object.entries(library?.knownPositions ?? {}).map(([at, id]) => ({ at: Number(at), id })).sort((a, b) => a.at - b.at);
    const rest = [...library?.knownContents ?? []];
    for (const { id } of placed) if (rest.includes(id)) rest.splice(rest.indexOf(id), 1);
    if (!placed.length && !rest.length) return this.hud.toast("You don’t know any card in this library.");
    const { pack } = this.collection;
    const ids = [...placed.map((c) => c.id), ...rest];
    this.hud.zone(`${match!.names.get(player)}: known library cards`, ids.map((id) => printed(id, pack)),
      [...placed.map(({ at }) => (at ? `${at + 1} from the top` : "On top")), ...rest.map(() => "Place unknown")], ids.map((id) => match!.unread.get(id) ?? []));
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
        if (cancel) this.takeBack(this.match!);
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
    if (!this.match?.table.isInHand(id)) return;
    if (this.decision) void this.explain(id);
    else this.hud.toast("Wait for your turn to act.");
  }
  /** Asks the engine why a card in hand can't be played. */
  private async explain(id: string) {
    const { match, decision } = this, c = this.find(id);
    let why = "";
    if (match && c && match.frame?.pending?.choiceType === "PRIORITY_ACTION") {
      const object = Number(id.slice(4));
      const draft: Answer = c.evaluatedCharacteristics?.cardTypes.includes("LAND")
        ? { playLand: { object, face_index: 0 } } : { initiateCast: { object, face_index: 0, cast_mode: "NORMAL" } };
      why = await match.host.legal(draft).then(verdictText, () => "");
    }
    if (this.decision === decision) this.hud.toast(why || "That card cannot be played now.");
  }
  private click(id: string | null) {
    const table = this.live?.table;
    if (id && table) {
      const pile = table.zoneOf(id);
      // A pile opens even when its top card can be played, so the cards below stay in reach.
      if (pile && this.decision?.kind === "PRIORITY_ACTION") return this.browse(pile.seat, pile.zone);
      if (this.decision?.halos().get(id) || table.isInHand(id)) return this.choose(id);
      if (pile) return this.browse(pile.seat, pile.zone);
      if (this.decision) this.decision.pick({ object: id });
      return;
    }
    const library = table?.pileAt(this.pointer.x, this.pointer.y);
    if (library) return this.browse(library, "library");
    this.world.at(this.pointer.x, this.pointer.y)?.poke();
  }
  private detail(id: string) {
    const { table, unread } = this.match!;
    const face = table.face(id);
    if (face) this.hud.detail(face, this.notes(id), unreadOf(table.object(id), unread));
  }
  private notes(id: string): string[] {
    const c = this.match?.table.object(id);
    if (!c) return [];
    const notes: string[] = [];
    if (c.markedDamage) notes.push(`${c.markedDamage} damage marked`);
    for (const [k, n] of Object.entries(c.counters)) if (n) notes.push(`${n} × ${words(k)} counter`);
    if (c.status.tapped) notes.push("Tapped");
    if (c.status.flipped) notes.push("Flipped");
    if (c.status.phasedOut) notes.push("Phased out");
    for (const [k, v] of Object.entries((c.designations ?? {}) as Record<string, unknown>))
      if (v !== false && !SILENT.includes(k)) notes.push(words(k) + (v === true ? "" : ": " + String(v)));
    for (const { kind, value } of Object.values(c.memory ?? {}))
      notes.push(`Chosen ${words(kind).toLowerCase()}: ${value.startsWith("PLAYER_") ? this.label(value) : /^[A-Z_]+$/.test(value) ? words(value) : this.collection.pack.kinds?.[value] ?? value}`);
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
      if (face && at) this.hud.inspect(face, at, this.notes(hit.id), unreadOf(table!.object(hit.id), this.live!.unread));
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

const abilitiesOf = (c: CardView) => (c.evaluatedCharacteristics?.abilities ?? []) as Ability[];
const COLOR: Record<string, string> = { WHITE: "W", BLUE: "U", BLACK: "B", RED: "R", GREEN: "G", COLORLESS: "C" };
const capital = (text: string) => text.slice(0, 1).toUpperCase() + text.slice(1);
const TOO_LARGE = "These files are too large.";
/** Picked files and stored ones go through the same checks. */
function collect({ label, database, decks, receipt, home }: Kept): Collection {
  if (database.byteLength > MAX_DATABASE || decks.length > MAX_DECKS) throw new Error(TOO_LARGE);
  return { label: label.slice(0, 60), showcase: false, database, pack: readPack(JSON.parse(decks)), receipt, home };
}
const changedText = ({ replaced, added }: UpdateSummary) =>
  [replaced && count(replaced, "card") + " updated", added && count(added, "new card") + " added"].filter(Boolean).join(", ") + ".";
const deckCards = (decks: Deck[]) => [...new Set(decks.flatMap((d) => [...d.main, ...d.sideboard].map((c) => c.cardDefId).concat(d.commandZone ?? [])))];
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
