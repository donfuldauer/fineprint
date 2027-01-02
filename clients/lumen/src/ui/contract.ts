// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/**
 * The DOM layer over the 3D scene. The game owns the scene and the engine; the UI owns
 * menus, the heads-up display and every decision panel. src/ui/index.ts exports
 *   createMenus(root: HTMLElement, deps: UiDeps, on: MenuHandlers): Menus
 *   createHud(root: HTMLElement, deps: UiDeps, on: HudHandlers): Hud
 *   createDecision(q: PendingChoice, context: DecisionContext): Decision
 * and imports its own CSS and fonts.
 */
import type { Answer, CardCatalog, Deck, PendingChoice } from "@fineprint/wasm";
import type { CardGaps, DeckCheck, PaymentPreview, Verdict } from "../host/protocol";
import type {
  BattlefieldId, BattlefieldInfo, CardFace, CardStyle, CompanionId, CompanionInfo, Halo, ManaColor,
  QualityTier, SleeveId, Sound, Volumes,
} from "../contracts";

export interface DeckListing {
  /** Device-local identifier for saved decks. */
  localId?: string;
  /** Set for the packaged showcase decks. */
  id?: string;
  name: string;
  description: string;
  colors?: ManaColor[];
  /** Card id without its "lumen." prefix, used as cover art. */
  hero?: string;
  /** Card id of the picture on the front, for decks from the deck builder. */
  cover?: string;
  /** Saved before the engine accepts it, so it can't be played yet. */
  unfinished?: boolean;
  deck: Deck;
}
/** Work in the deck builder that is not saved yet. There is one at most. */
export interface DeckDraft {
  format: string;
  /** The saved deck that it changes. */
  localId?: string;
  name: string;
  cover?: string;
  deck: Deck;
}
/** `size` is the smallest main deck. */
export interface FormatInfo { id: string; name: string; blurb: string; min: number; max: number; size: number }

/** Games in a match. Whoever wins more than half of them wins the match. */
export type BestOf = 1 | 3;
export type Difficulty = "apprentice" | "adept" | "archmage";
export interface SeatSetup { human: boolean; deck: number; difficulty: Difficulty }

/** Cosmetics and the last chosen setup. Persisted by the game. */
export interface Loadout {
  name: string;
  battlefield: BattlefieldId | "auto";
  companion: CompanionId | null;
  /** Id of a portrait, see portraits.ts. */
  avatar: string;
  sleeve: SleeveId;
  /** Per card id: chosen treatment. Missing means "standard". */
  styles: Record<string, CardStyle>;
  foils: Record<string, boolean>;
  deck: number;
  bestOf: BestOf;
}
export interface Settings {
  volumes: Volumes;
  quality: QualityTier | "auto";
  reducedMotion: boolean;
  /** 0.9 to 1.4 */
  textScale: number;
  /** Passes when nothing but passing or mana is possible. */
  autoPass: boolean;
  /** Pays for spells automatically when the engine has a safe plan. */
  autoTap: boolean;
  /** Asks for the order of cards that go to a graveyard together. */
  orderGraveyard: boolean;
  /** Stops while the player's own spell or ability is on top of the stack. */
  stopOwnSpell: boolean;
  /** Stops in every end step. */
  stopEndStep: boolean;
  /** 0.6 slow .. 1.6 fast */
  speed: number;
  /** Colour-blind friendly halos with shapes as well as hues. */
  patternHalos: boolean;
}
export interface MatchSetup { format: string; seed: bigint; seats: SeatSetup[]; battlefield: BattlefieldId | "auto"; bestOf: BestOf }

export interface UiDeps {
  sound: Sound;
  battlefields: BattlefieldInfo[];
  companions: CompanionInfo[];
  sleeves: { id: SleeveId; name: string; tagline: string }[];
  manaGlyph(symbol: string, size: number): SVGSVGElement;
  /** Flat picture of a card. */
  portrait(face: CardFace, width: number): Promise<HTMLCanvasElement>;
  /** URL of an illustration by slug. */
  artUrl(slug: string): string;
}

/* ------------------------------------------------------------------- menus */

export interface DeckEditor {
  check(format: string, deck: Deck): Promise<DeckCheck>;
  parse(text: string): Promise<{ name: string; deck: Deck; warnings: string[] }>;
  save(format: string, listing: DeckListing, previous?: string): number;
  remove(format: string, id: string): void;
  /** Legality and status of every card. */
  catalog(): Promise<CardCatalog>;
  draft(): DeckDraft | null;
  /** Null forgets the draft. Never fails: a draft that can't be kept is lost with the page. */
  keep(draft: DeckDraft | null): void;
}
/** Where the import of a card collection stands. */
export interface ImportProgress {
  /** All steps in order, in words. */
  steps: string[];
  /** Place of the running step in `steps`. */
  current: number;
  done: number;
  /** 0 while unknown. */
  total: number;
  unit: "bytes" | "cards" | "formats";
  /** Everything is done. The new cards wait until the match on screen or the deck builder is left. */
  held?: "match" | "builder";
}
export interface MenuState {
  editor?: DeckEditor;
  /** What the engine cannot do yet for the loaded cards, by card id. Cards that it can play in full are left out. */
  gaps?: {
    /** For the decks that the seats would play with. */
    decks(format: string, choices: number[]): Promise<Record<string, CardGaps>>;
    cards(ids: string[]): Promise<Record<string, CardGaps>>;
  };
  decks: DeckListing[];
  /** Deck choices for a format, already de-duplicated; `defaults` has one entry per seat. */
  decksFor(format: string): { decks: DeckListing[]; defaults: number[] };
  formats: FormatInfo[];
  /** Every card in the loaded collection in display order, printed values, current styles. */
  cards: CardFace[];
  /** Where the collection came from, for example "Showcase set". */
  collection: string;
  /** How many imported cards wait for a card update. Null for the showcase set, which takes none. */
  aside?: number | null;
  loadout: Loadout;
  settings: Settings;
  /** True when a paused match can be resumed. */
  resumable: boolean;
}
export type MenuScreen = "home" | "play" | "decks" | "gallery" | "cosmetics" | "settings" | "help";
export interface MenuHandlers {
  start(setup: MatchSetup): void;
  resume(): void;
  loadout(next: Loadout): void;
  settings(next: Settings): void;
  /** The scene behind the menu follows what is highlighted. */
  preview(what: { battlefield?: BattlefieldId; companion?: CompanionId | null; card?: CardFace | null; sleeve?: SleeveId; screen: MenuScreen }): void;
  /** User-supplied unsigned database and deck list. Menus.importing() tells how it goes. */
  importCollection(db: File, decks: File): void;
  /** A card update for the imported cards. Goes the same way. */
  updateCollection(update: File): void;
  cancelImport(): void;
  /** The deck builder was closed, with or without saving. */
  leaveBuilder?(): void;
  /** Goes back to the showcase set and forgets the imported cards. */
  restoreCollection(): void;
}
export interface Menus {
  show(screen: MenuScreen, state: MenuState): void;
  /** Re-render the current screen with new state. */
  update(state: MenuState): void;
  hide(): void;
  readonly visible: boolean;
  /** The screen on display. */
  readonly screen: MenuScreen | null;
  /** The deck builder is open and may hold unsaved work. */
  readonly building: boolean;
  /** Progress of an import, or null when none runs, and what the player should know about the last one. Never rebuilds the page. */
  importing(progress: ImportProgress | null, notice: string, good?: boolean): void;
  error(message: string): void;
  /** Says that the engine is still at work on a new match. */
  busy(on: boolean): void;
}

/* --------------------------------------------------------------------- hud */

export interface SeatState {
  /** Engine id such as "PLAYER_1". */
  id: string;
  name: string;
  avatar: string;
  mine: boolean;
  human: boolean;
  life: number;
  hand: number;
  library: number;
  graveyard: number;
  exile: number;
  command: number;
  /** `restricted` mana can pay for certain things only. */
  mana: { color: ManaColor | "C"; amount: number; restricted?: boolean }[];
  counters: Record<string, number>;
  /** What else the table should show, for example "Lands 1/1" or "No hand limit". */
  marks?: string[];
  active: boolean;
  priority: boolean;
  lost: boolean;
  /** Set while a choice may target this player. */
  halo: Halo;
}
export interface StackItem {
  key: string;
  title: string;
  kind: "spell" | "activated" | "triggered";
  controller: string;
  mine: boolean;
  face: CardFace | null;
  /** The ability's own words. Empty for a spell, or when they are not known. */
  text?: string;
  /** What the engine cannot do yet for this card. */
  unread?: string[];
  /** Readable names. */
  targets: string[];
}
export interface HudState {
  seats: SeatState[];
  turn: number;
  mine: boolean;
  /** Engine step or phase id, for example "UPKEEP", "PRECOMBAT_MAIN", "DECLARE_BLOCKERS". */
  step: string;
  dayNight?: "DAY" | "NIGHT" | null;
  stack: StackItem[];
  /** Short status such as "Player 2 is thinking". */
  status: string;
  spectating: boolean;
  /** A person at this device holds cards, so the bottom edge belongs to the hand. */
  hands: boolean;
  /** Bot match or auto-run is paused. */
  paused: boolean;
  canConcede: boolean;
  /** More games can follow this one. */
  series: boolean;
  autoPass: boolean;
  log: { id: number; text: string; tone: "mine" | "theirs" | "system" }[];
}
export type ZoneName = "graveyard" | "exile" | "command" | "library";
export interface HudHandlers {
  menu(): void;
  concede(): void;
  pause(paused: boolean): void;
  autoPass(on: boolean): void;
  /** Player portrait clicked: a target, or their zones. */
  player(id: string): void;
  zone(player: string, zone: ZoneName): void;
  /** Hover on a stack entry highlights its arrows. */
  stackHover(key: string | null): void;
  emote(kind: "hello" | "cheer" | "gasp" | "taunt"): void;
  /** Seat asked for its hand on a shared device. */
  reveal(): void;
  /** The next game of the match, or a new match after the last one. */
  rematch(): void;
  leave(): void;
  /** Saves the match so far as a file. */
  saveReplay(): void;
}
export interface SideboardRequest {
  player: string;
  /** Several people share the device, so the deck stays covered until its owner confirms. */
  cover: boolean;
  title: string;
  score: string;
  /** Label of the button that goes on. */
  action: string;
  deck: Deck;
  /** The deck at the start of the match. */
  original: Deck;
  face(id: string): CardFace;
  check(deck: Deck): Promise<DeckCheck>;
  /** Name of the other player when this one decides who starts. */
  opponent: string | null;
  /** Who starts, when somebody else decides. */
  starts: string;
  /** `first` tells whether this player wants to start. It only counts with `opponent`. */
  done(deck: Deck, first: boolean): void;
  leave(): void;
}
export interface Hud {
  show(): void;
  hide(): void;
  update(state: HudState): void;
  /** Dock a decision panel, or remove it. */
  decision(d: Decision | null): void;
  /** Big banner such as "Your turn". */
  banner(title: string, subtitle: string, tone: "mine" | "theirs" | "neutral"): void;
  /** Transient message. */
  toast(text: string, tone?: "info" | "error"): void;
  /**
   * Large readable card beside the pointer, or null to hide it. `anchor` is in CSS pixels.
   * `unread` says what the engine cannot do yet for the card, here and below. It is empty for a
   * face-down card (REQ-CORE-004).
   */
  inspect(face: CardFace | null, anchor?: { x: number; y: number }, notes?: string[], unread?: string[]): void;
  /** Full-screen card with rules help for its keywords. */
  detail(face: CardFace, notes: string[], unread?: string[]): void;
  /**
   * `captions` say where each card lies, `unread` is as above, and `plays` holds what a click does
   * for a card that can be played now. All have one entry per face.
   */
  zone(title: string, faces: CardFace[], captions?: string[], unread?: string[][], plays?: ((() => void) | null)[]): void;
  /** Covers everything private until the player confirms. */
  handoff(name: string | null): void;
  /** A call to the engine failed. The player tries again, if that can help, or goes back to the menu. Null closes it. */
  trouble(what: { reason: string; retry?(): void; leave(): void } | null): void;
  gameOver(result: { won: boolean | null; title: string; reason: string; turns: number; hash: string; stats: [string, string][];
    /** Only in a match of several games: the score, and whether another game follows. */
    match?: { score: string; goesOn: boolean } } | null): void;
  /** Lets a player change cards between two games. Null closes it. */
  sideboard(ask: SideboardRequest | null): void;
  /** Screen position of a player's portrait centre in CSS pixels, for arrows and numbers. */
  anchor(player: string): { x: number; y: number };
  /** Height in CSS pixels that the docked decision occupies at each edge. */
  insets(): { top: number; right: number; bottom: number; left: number };
}

/* --------------------------------------------------------------- decisions */

/** A waiting trigger in words. */
export interface TriggerInfo {
  /** Card or player it comes from. */
  name: string;
  /** Its printed line, or nothing when that is not known. */
  text: string;
  face: CardFace | null;
  /** What tells it apart from an equal one, by name. */
  about: string[];
}
export type Pick = { object: string } | { player: string };
export interface DecisionContext {
  /** Visible name of "OBJ_n" or "PLAYER_n". Never invents names of hidden cards. */
  label(id: string): string;
  /** Is it a permanent, so that the table itself can be used to choose? */
  onTable?(id: string): boolean;
  /** Printed face of a visible object, for picture lists. */
  face(id: string): CardFace | null;
  portrait(face: CardFace, width: number): Promise<HTMLCanvasElement>;
  /** Address of the portrait of "PLAYER_n". */
  avatar?(player: string): string | null;
  manaGlyph(symbol: string, size: number): SVGSVGElement;
  sound: Sound;
  /** Ability text for an activated ability when known. */
  ability(object: string, abilityId: string): string;
  /** Reads the engine's label of a trigger. Null when the text is something else. */
  trigger(label: string): TriggerInfo | null;
  /** Reads the engine's label of a replacement effect. */
  effect(label: string): { name: string; text: string };
  /** Names of the loaded cards, to choose from. */
  cardNames(): string[];
  /** Dry run in the engine, with its reasons. */
  legal(answer: Answer): Promise<Verdict>;
  /** Taps that would pay the cost. */
  preview?: PaymentPreview;
  canMulligan: boolean;
  /** Name of the spell being cast, if any. */
  casting: string | null;
  /** Present while an announced spell can still be taken back. */
  cancel?: () => void;
  /** Present while the player may propose to pass until their turn ends. */
  passTurn?: () => void;
  /** The card or ability that asks, and what it says. */
  about?: { name: string; text: string } | null;
  /** Words of the offered modes, one for each label. */
  modes?: string[];
  /** Words of an extra or another cost, for the spell being cast or for the given card. Two for "this or else that". */
  cost?(label: string, object?: string): string[];
  /** Name of one side of a card with two. Null for a card with one. */
  side?(object: string, index: number): string | null;
  /** Cards that lie beside the candidates but can't be chosen. */
  beside?: string[];
  /** Printed face of a loaded card, by its card id. Null when it is not loaded. */
  card?(id: string): CardFace | null;
  /** Printed words of subtypes that the engine knows by other names. */
  kinds?: Record<string, string>;
  /** Number of items on the stack, so "Pass" can read "Resolve" or "Next". */
  stack: number;
  step: string;
  mine: boolean;
  send(answer: Answer): void;
}
/**
 * One pending choice as a panel that is complete on its own (keyboard and screen reader),
 * and that the 3D table can drive too. All twenty choice types are covered.
 */
export interface Decision {
  element: HTMLElement;
  kind: PendingChoice["choiceType"];
  /** Compact kinds dock at the lower right; "wide" ones open as a centred sheet with cards. */
  layout: "dock" | "wide";
  /** The table reports a click. Returns false when this choice has no use for it. */
  pick(what: Pick): boolean;
  /** What to light up, by "OBJ_n" or "PLAYER_n". */
  halos(): Map<string, Halo>;
  /** Selection order badges. */
  badges(): Map<string, number>;
  /** Arrows to draw while choosing: attacks, blocks and targets. */
  links(): { from: string; to: string; style: "target" | "attack" | "block" }[];
  /** The obvious confirmation, bound to Space and Enter. Returns false when incomplete. */
  confirm(): boolean;
  /** Subscribe to any change of halos, badges or links. */
  onChange(fn: () => void): void;
  dispose(): void;
}
