// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

/**
 * Shared contracts between the Lumen modules. See DESIGN.md for the art direction.
 * Everything visual consumes these types. Nothing here imports the rules engine, so
 * every module can be developed and photographed in the lab without a match.
 */
import type { Camera, Color, Group, Object3D, Scene, Vector3, WebGLRenderer } from "three";

/* ---------------------------------------------------------------- basics -- */

export type ManaColor = "W" | "U" | "B" | "R" | "G";
export type Rarity = "common" | "uncommon" | "rare" | "mythic";
export type QualityTier = "low" | "medium" | "high" | "ultra";

export interface Quality {
  tier: QualityTier;
  /** Upper bound for the device pixel ratio. */
  dpr: number;
  /** Shadow map edge in texels. 0 turns shadows off. */
  shadows: number;
  bloom: boolean;
  ao: boolean;
  msaa: number;
  /** Multiplier for every particle count, 0.25 to 1.5. */
  particles: number;
}

export interface Updatable {
  /** dt is clamped seconds since the last call. t is the stage clock in seconds. */
  update(dt: number, t: number): void;
  dispose(): void;
}

/** Colors, light and grade. A battlefield owns one and the stage applies it. */
export interface Mood {
  background: Color;
  fog: { color: Color; near: number; far: number };
  key: { color: Color; intensity: number; position: Vector3 };
  fill: { sky: Color; ground: Color; intensity: number };
  rim: { color: Color; intensity: number; position: Vector3 };
  exposure: number;
  bloom: { strength: number; radius: number; threshold: number };
  /** Color grade: lift and gain are linear RGB, saturation 1 = neutral. */
  grade: { lift: Color; gain: Color; saturation: number; vignette: number };
  /** Two UI accents as CSS colors. */
  accent: [string, string];
}

/** Semantic moments that the director announces. World, companions and sound react. */
export type StageEvent =
  | { type: "turn"; mine: boolean; turn: number }
  | { type: "cast"; colors: ManaColor[]; mine: boolean }
  | { type: "enter"; colors: ManaColor[]; mine: boolean; at: Vector3; signature?: string }
  | { type: "attack"; count: number; mine: boolean }
  | { type: "impact"; power: number; at: Vector3; mine: boolean }
  | { type: "death"; colors: ManaColor[]; mine: boolean; at: Vector3 }
  | { type: "life"; delta: number; mine: boolean; at: Vector3 }
  | { type: "sweep"; at: Vector3 }
  | { type: "gameover"; won: boolean | null };

/** What the stage hands to every module. */
export interface StageContext {
  renderer: WebGLRenderer;
  scene: Scene;
  camera: Camera;
  quality: Quality;
  /** Honour this everywhere: no shake, no strobing, shorter travel. */
  reducedMotion: boolean;
  /** Camera shake in 0..1 trauma units. Trauma adds up and decays by itself. */
  shake(trauma: number): void;
  /** A brief exposure and chromatic pulse, 0..1. */
  flash(amount: number, color?: Color): void;
  add<T extends Updatable>(item: T): T;
  remove(item: Updatable): void;
}

/* ------------------------------------------------------------ battlefields */

export type BattlefieldId = "ziggurat" | "vesper" | "neon" | "meridian";

export interface Prop {
  /** Raycast target. */
  object: Object3D;
  /** Accessible name, shown as a tooltip. */
  label: string;
  /** The visitor clicked it. Answer with physics, light, particles. */
  poke(point: Vector3): void;
}

export interface Battlefield extends Updatable {
  id: BattlefieldId;
  group: Group;
  mood: Mood;
  props: Prop[];
  react(event: StageEvent): void;
}

export interface BattlefieldInfo {
  id: BattlefieldId;
  name: string;
  tagline: string;
  load(ctx: StageContext, sound: Sound): Promise<Battlefield>;
}

/* -------------------------------------------------------------- companions */

export type CompanionId = "ember" | "tock" | "pip" | "umbra";
export type Emote = "hello" | "cheer" | "gasp" | "taunt" | "sad" | "think" | "win" | "lose";

export interface Companion extends Updatable {
  id: CompanionId;
  /** About 1.6 units tall, standing on y = 0, facing +Z in its own frame. */
  group: Group;
  emote(kind: Emote): void;
  poke(): void;
  /** World position to look at, or null to look around. */
  lookAt(target: Vector3 | null): void;
  react(event: StageEvent): void;
}

export interface CompanionInfo {
  id: CompanionId;
  name: string;
  tagline: string;
  load(ctx: StageContext, sound: Sound): Promise<Companion>;
}

/* ------------------------------------------------------------------- cards */

export type CardStyle = "standard" | "borderless" | "comic" | "glass" | "retro";

/** Everything needed to paint a card. Built by the game from a view and the pack. */
export interface CardFace {
  /** cardDefId, or a stable key for a face-down card. */
  id: string;
  name: string;
  /** Braced cost such as "{2}{G}". Empty for lands and tokens. */
  cost: string;
  colors: ManaColor[];
  /** Upper-case engine types: CREATURE, LAND, INSTANT, SORCERY, ARTIFACT, ENCHANTMENT, LUMINARY… */
  types: string[];
  /** Printed under the art, for example "Creature — Beast". */
  typeLine: string;
  text: string;
  flavor?: string;
  power: number | null;
  toughness: number | null;
  /** Printed values, so a changed number can be tinted. */
  basePower?: number | null;
  baseToughness?: number | null;
  loyalty?: number | null;
  rarity: Rarity;
  /** Slug of an illustration in public/art. */
  art: string;
  style: CardStyle;
  foil: boolean;
  /** Every kind of mana a land makes, in a fixed order. Empty when it makes none. */
  landColors?: (ManaColor | "C")[];
  token?: boolean;
  /** Code of the set that the picture comes from. */
  set?: string;
}

export type Halo = "none" | "playable" | "target" | "selected" | "attacking" | "blocking" | "source" | "danger";

/** Live state of a card on the table. */
export interface CardStatus {
  tapped: boolean;
  summoningSick: boolean;
  damage: number;
  counters: Record<string, number>;
  /** Upper-case keyword ids: FLYING, DEATHTOUCH, LIFELINK, INDESTRUCTIBLE, … */
  keywords: string[];
  halo: Halo;
  /** Order badge for selections and block pairing, 0 hides it. */
  badge: number;
  faceDown: boolean;
  /** Printed on the tile. */
  flipped?: boolean;
  phasedOut?: boolean;
}

export type SleeveId = "ember" | "umbral" | "prism" | "gilded" | "tidal" | "static";

/**
 * One card in the scene. The group's origin is the card centre. In its own frame the card
 * lies in the XY plane, 1.0 wide and 1.4 high, front facing +Z, top toward +Y. The game
 * moves, rotates and scales `group`; the card animates only what is inside it.
 */
export interface CardObject extends Updatable {
  group: Group;
  /** Raycast target covering the current shape. */
  hit: Object3D;
  face: CardFace | null;
  setFace(face: CardFace | null): void;
  /** "card" is the full printed card, "tile" the compact battlefield token (1.0 x 1.0). */
  setMode(mode: "card" | "tile", instant?: boolean): void;
  setSleeve(sleeve: SleeveId): void;
  setStatus(status: Partial<CardStatus>): void;
  /** Pointer position on the card, -1..1 each, or null when not hovered. */
  setPointer(x: number | null, y?: number): void;
  /** 0 solid .. 1 burned away, tinted. */
  setDissolve(amount: number, color?: Color): void;
  /** 0..1 white-hot flash. */
  setFlash(amount: number, color?: Color): void;
}

/** Factory for everything card shaped. `src/cards/index.ts` exports `createCards`. */
export interface Cards {
  create(): CardObject;
  /** Loads art and glyphs ahead of time. Missing art falls back to a painted placeholder. */
  preload(slugs: string[]): Promise<void>;
  /** The whole printed card as a flat picture for menus and dialogs. Cached. */
  portrait(face: CardFace, width: number): Promise<HTMLCanvasElement>;
  dispose(): void;
}

/* --------------------------------------------------------------------- vfx */

export interface ArrowHandle extends Updatable {
  set(from: Vector3, to: Vector3): void;
  /** Fades out and disposes. */
  release(): void;
}
export type ArrowStyle = "target" | "attack" | "block" | "stack";
export type BurstKind =
  | "spark" | "ember" | "petal" | "shard" | "smoke" | "dust" | "holy" | "toxic"
  | "frost" | "arcane" | "blood" | "leaf" | "coin" | "confetti";

export interface Vfx extends Updatable {
  burst(kind: BurstKind, at: Vector3, options?: { count?: number; power?: number; color?: Color; direction?: Vector3 }): void;
  /** Expanding ground ring. */
  shockwave(at: Vector3, options?: { radius?: number; color?: Color; duration?: number }): void;
  /** Projectile or beam that resolves when it hits. */
  bolt(from: Vector3, to: Vector3, options?: { colors?: ManaColor[]; power?: number }): Promise<void>;
  /** Directional sparks, dust and light for a combat hit. Does not move the cards. */
  impact(at: Vector3, direction: Vector3, power: number): void;
  /** Floating number, for example "-3". */
  number(at: Vector3, text: string, tone: "damage" | "heal" | "buff" | "neutral"): void;
  arrow(style: ArrowStyle): ArrowHandle;
  /** Ordinary arrival flourish in the card's colors. */
  arrive(card: CardObject, at: Vector3, colors: ManaColor[], big: boolean): Promise<void>;
  /**
   * Full signature sequence. The card starts wherever it is and must end at rest at `at`
   * with the orientation and scale it had when called. Resolves when play can go on.
   */
  signature(id: string, card: CardObject, at: Vector3, mine: boolean): Promise<void>;
  /** Board-wide destruction, before the cards leave. */
  sweep(id: string | undefined, at: Vector3): Promise<void>;
  /** Death of one permanent: drives setDissolve and particles. */
  destroy(card: CardObject, colors: ManaColor[]): Promise<void>;
  /** Card is exiled. */
  banish(card: CardObject): Promise<void>;
  /** Mana streams from a source to a card. */
  mana(from: Vector3, to: Vector3, color: ManaColor | "C"): void;
  victory(won: boolean | null): void;
}

/* ------------------------------------------------------------------- sound */

export type SfxName =
  | "ui.hover" | "ui.click" | "ui.back" | "ui.open" | "ui.error" | "ui.toggle"
  | "card.hover" | "card.lift" | "card.draw" | "card.play" | "card.shuffle" | "card.flip" | "card.tap" | "card.untap"
  | "land.W" | "land.U" | "land.B" | "land.R" | "land.G" | "land.C"
  | "cast.W" | "cast.U" | "cast.B" | "cast.R" | "cast.G" | "cast.C"
  | "resolve" | "counter" | "token" | "buff" | "target"
  | "enter.small" | "enter.big" | "signature.rise" | "signature.hit"
  | "attack.declare" | "attack.whoosh" | "hit.light" | "hit.heavy" | "block" | "death" | "exile" | "sweep"
  | "life.gain" | "life.loss" | "turn.mine" | "turn.theirs" | "timer"
  | "victory" | "defeat" | "draw.game"
  | "prop.stone" | "prop.crystal" | "prop.bell" | "prop.lantern" | "prop.petal" | "prop.neon" | "prop.water" | "prop.robot"
  | "companion.chirp" | "companion.happy" | "companion.sad" | "companion.surprise";

export type MusicId = "menu" | BattlefieldId;
export type Volumes = { master: number; music: number; effects: number; ambience: number };

export interface Sound {
  /** Call from a user gesture. Safe to call again. */
  unlock(): Promise<void>;
  /** Crossfades music and ambience. */
  scene(id: MusicId | null): void;
  /** 0 calm .. 1 climax. Moves music layers, smoothed. */
  intensity(value: number): void;
  sfx(name: SfxName, options?: { pan?: number; gain?: number; pitch?: number; delay?: number }): void;
  volumes(v: Volumes): void;
  /** Suspends when the page is hidden. */
  pause(paused: boolean): void;
}

/* ------------------------------------------------------------ entry points

   src/cards/index.ts         export function createCards(ctx: StageContext): Cards
                              export const SLEEVES: { id: SleeveId; name: string; tagline: string }[]
                              export function manaGlyph(symbol: string, size: number): SVGSVGElement
   src/battlefields/index.ts  export const BATTLEFIELDS: BattlefieldInfo[]       (integration)
   src/battlefields/<id>.ts   export const info: BattlefieldInfo
   src/companions/index.ts    export const COMPANIONS: CompanionInfo[]
   src/vfx/index.ts           export function createVfx(ctx: StageContext, sound: Sound): Vfx
   src/audio/index.ts         export function createSound(): Sound
   src/ui/index.ts            see src/ui/contract.ts
*/
