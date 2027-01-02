// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import boot, { WasmEngine } from "../dist/fineprint.js";

/** Integer arguments reject unsafe numbers. Use bigint for any 64-bit seed or identifier. */
export type Integer = number | bigint;
export type PlayerId = Integer | `PLAYER_${number}`;
export type SessionId = Integer;
export type Viewer = PlayerId | "SPECTATOR";
export type Data = Record<string, unknown>;
export type Target = { player: Integer } | { object: Integer };
export type Answer =
  | "passPriority"
  | "takeMulligan"
  | "yes"
  | "no"
  | "accept"
  | "cancelAndRollback"
  | "declineOptionalPayment"
  | { playLand: { object: Integer; face_index: number } }
  | { initiateCast: { object: Integer; face_index: number; cast_mode: string } }
  | { activate: { object: Integer; ability_id: string } }
  | { specialAction: { kind: string; object: Integer } }
  | { selectModes: { modes: number[] } }
  | {
      configureCosts: {
        alternative: number | null;
        additional: number[];
        x: Integer | null;
        symbol_options: number[];
        harmonize: Integer | null;
      };
    }
  | { selectTargets: { targets: Target[][] } }
  | { submitDivision: { assignments: [Target, Integer][] } }
  | {
      payCosts: {
        auto_pay: boolean;
        methods: [number, Integer[]][];
        mana_abilities: [Integer, string][];
      };
    }
  | { submitAttackers: { attacks: [Integer, Target][] } }
  | { submitBlockers: { blocks: [Integer, Integer[]][] } }
  | { orderTriggers: { order: number[] } }
  | { selectReplacement: { index: number } }
  | { submitObjectSelection: { objects: Integer[] } }
  | {
      submitOrdering: {
        top: Integer[];
        bottom: Integer[];
        graveyard: Integer[];
      };
    }
  | { submitPlayer: { player: Integer } }
  | { submitChoiceValue: { value: { number: Integer } | { text: string } } }
  | { submitCardName: { name: string } }
  | { submitSet: { objects: Integer[] } }
  | { shorten: { at_index: Integer } }
  | { keepHand: { bottom: Integer[] } }
  | { submitPregame: { objects: Integer[] } };
/** Where a proposed shortcut ends at the latest. The proposal then has only passes. */
export type ShortcutUntil = "END_OF_TURN";
/** The object form of the proposal that `proposeShortcut` takes. */
export type ShortcutProposal = {
  sequence: { player: PlayerId; response: Answer }[];
  until?: ShortcutUntil;
};
export type PlayerAction = { requestId: Integer; response: Answer };
export interface Payloads {
  PRIORITY_ACTION: {
    canPass: boolean;
    canProposeShortcut: boolean;
    actions: Answer[];
  };
  CHOOSE_MODES: {
    labels: string[];
    repeatsAllowed: boolean;
    modeCosts: string[];
  };
  CHOOSE_COSTS_AND_X: {
    alternativeCosts: string[];
    additionalCosts: string[];
    xRange: [Integer, Integer] | null;
    symbolSlots: string[][];
    harmonizeCandidates: Integer[];
  };
  CHOOSE_TARGETS: {
    slots: { min: Integer; max: Integer; legal: Target[]; current: Target[]; groups?: Target[][]; distinctGroups?: boolean;
      previous?: "DIFFERENT" | "OWNED_BY" | "CONTROLLED_BY" | "SAME_CONTROLLER" |
        { power?: string; toughness?: string; manaValue?: string; shares?: string; attachedTo?: true;
          sameController?: true; different?: true };
      group?: "SHARED_CARD_TYPE" | "SHARED_PERMANENT_TYPE" | "SHARED_CREATURE_TYPE" | "SHARED_NAME" |
        "SHARED_COLOR" | "EQUAL_POWER" | "EQUAL_TOUGHNESS" | "EQUAL_MANA_VALUE" | "DIFFERENT_MANA_VALUES";
      total?: { metric: "MANA_VALUE" | "POWER" | "TOUGHNESS"; max: Integer; values: {target: Target; value: Integer}[] };
    }[];
    mayKeepIllegal: boolean;
  };
  DIVIDE_VALUE: { total: Integer; recipients: [Target, Integer][] };
  PAY_MANA_AND_COSTS: {
    lockedTotal: string;
    methods: [string, Integer[]][];
    manaAbilities: [Integer, string][];
    autoPay: boolean;
    optional: boolean;
    cancellable: boolean;
  };
  DECLARE_ATTACKERS: {
    maxRequirements: Integer;
    attackers: [Integer, Target[]][];
  };
  DECLARE_BLOCKERS: { blockers: [Integer, Integer[], Integer][] };
  ORDER_SIMULTANEOUS_TRIGGERS: { triggers: string[] };
  CHOOSE_OPTIONAL_TRIGGER: { description: string };
  CHOOSE_REPLACEMENT_EFFECT: { event: string; effects: string[] };
  SELECT_OBJECTS_FROM_ZONE: { candidates: Integer[] };
  ORDER_CARDS: {
    cards: Integer[];
    destinations: ("Top" | "Bottom" | "Graveyard")[];
  };
  CHOOSE_PLAYER: { players: Integer[] };
  CHOOSE_OPTION_OR_VALUE: { optionType: string; allowed: string[] | null };
  CHOOSE_CARD_NAME: Record<string, never>;
  CHOOSE_UNTAP_SET: { permanents: Integer[] };
  SHORTCUT_RESPONSE: { sequence: string[]; until?: ShortcutUntil };
  MULLIGAN_DECISION: {
    hand: Integer[];
    mulligansTaken: Integer;
    toBottom: Integer;
  };
  PREGAME_ACTION: { eligible: Integer[] };
}
export type PendingChoice = {
  [K in keyof Payloads]: {
    choiceType: K;
    payload: Payloads[K];
    requestId: Integer;
    chooser: Integer;
    reason: { cr: string; source: Integer | null };
    min: Integer;
    max: Integer;
    hidden: boolean;
    revealTo: Integer[];
    defaultOnTimeout: Answer;
    options: Data;
  };
}[keyof Payloads];
export interface GameOver {
  winners: Integer[];
  losers: Integer[];
  reason: string;
}
export interface StepResult {
  pending: PendingChoice | null;
  gameOver: GameOver | null;
  events: (Data & { type: string })[];
  /** Projected for the acting seat only. */
  domainEvents: (Data & { type: string })[];
}
export interface CardView extends Data {
  objectId: string;
  cardId?: string;
  cardDefId?: string;
  ownerId: string;
  controllerId: string;
  evaluatedCharacteristics?: {
    name: string | null;
    manaCost: string | null;
    cardTypes: string[];
    colors: string[];
    power: number | null;
    toughness: number | null;
    abilities: Data[];
  };
  status: {
    tapped: boolean;
    flipped: boolean;
    faceDown: boolean;
    phasedOut: boolean;
  };
  markedDamage: number;
  counters: Record<string, number>;
  memory?: Record<string, { kind: string; value: string }>;
  summoningSick: boolean;
  /** Only on the stack, and only if the viewer may know the source. */
  announcement?: Announcement;
}
/** What was announced for a spell or ability on the stack. Events have it, or `null`, too. */
export interface Announcement extends Data {
  /** `null` for a spell. */
  abilityId: string | null;
  /** The ids of the chosen modes. */
  modes: string[];
  /** `id` is `null` if the viewer can't see the object. */
  targets: { slot: Integer; target: { kind: "OBJECT" | "PLAYER"; id: string | null } }[];
}
export interface PlayerView extends Data {
  playerId: string;
  life: number;
  inGame: boolean;
  manaPool: { color: string; amount: number; restrictions: string[] }[];
  handCount: number;
  libraryCount: number;
  leaderDamageTaken?: Record<string, number>;
  landsPlayedThisTurn: number | null;
  landPlaysAllowed: Integer;
}
export interface View {
  matchId: string;
  stateVersion: Integer;
  stateHash: string;
  rulesBaseline: string;
  sandboxed: boolean;
  viewerId: string | null;
  players: PlayerView[];
  turnInfo: {
    turnNumber: Integer;
    activePlayerId: string | null;
    priorityPlayerId: string | null;
    phase: string | null;
    step: string | null;
    dayNight: string | null;
  };
  zones: {
    battlefield: CardView[];
    stack: CardView[];
    hands: Record<
      string,
      (CardView | { slotId: string; hidden: boolean; cardDefId?: string })[]
    >;
    libraries: Record<string, Data>;
    graveyards: Record<string, CardView[]>;
    exile: CardView[];
    command: CardView[];
    agendaReveals?: Record<string, string[]>;
    ante?: {
      objectId: string;
      cardId: string;
      cardDefId: string;
      ownerId: string;
    }[];
  };
}
export interface Deck {
  commandZone?: string[];
  main: { cardDefId: string; count: number }[];
  sideboard: { cardDefId: string; count: number }[];
}
export interface Format extends Data {
  formatId: string;
  rulesBaseline: string;
  deck: Data & { minMain: number; maxMain: number | null; maxCopies: number };
  players: Data & { min: number; max: number };
  startingLife: number;
  startingHandSize: number;
  banlistRef: string | null;
}
export interface MatchConfig {
  format: Format;
  decks: Deck[];
  startingPlayer?: PlayerId | null;
}
export interface Coverage {
  databaseLoaded: boolean;
  cardsTotal: Integer;
  verified: Integer;
  autoParsed: Integer;
  partial: Integer;
  unsupported: Integer;
  details: Data;
}
export interface EngineInfo {
  engineVersion: string;
  rulesBaseline: string;
  dslSchemaVersion: string;
  prngAlgorithmId: string;
  extensions: string[];
  rulesParity: { baseline: string; level: string; notImplemented: string[] };
  cardCoverage: Coverage;
}
export interface RegistrationReport {
  accepted: string[];
  rejected: { cardDefId: string; reason: string }[];
  coverage: Coverage;
}
export interface ImportOptions {
  /** From an earlier import of the same file on this device. Never one that came with the file. */
  receipt?: string | null;
  /** Threads of a native engine; without it one core stays free. The browser always uses one. */
  threads?: number;
  /** Leaves `accepted` empty and gives `acceptedCount` in its place. */
  omitAccepted?: boolean;
}
export type ImportStepName =
  "VERIFY" | "READ" | "CHECK" | "TRY" | "FINISH" | "DONE";
export interface UpdateSummary {
  /** Definitions that took the place of an older one. */
  replaced: number;
  /** Cards that the database didn't have. */
  added: number;
  /** Definitions that the database had already. */
  current: number;
  /** Cards that keep a definition unknown to the update, such as a newer one. */
  kept: number;
}
export interface ImportStep {
  step: ImportStepName;
  /** Bytes in VERIFY, cards in the other steps. */
  done: number;
  /** 0 while unknown. */
  total: number;
  /** The steps of this import, in order. */
  steps: ImportStepName[];
  /** What `updateCardDatabase` changed, or null. */
  update: UpdateSummary | null;
  /** Only with DONE: cards that this engine can't use as they are in the file. They are
   * registered by name, `UNSUPPORTED` and without abilities. */
  setAside: { cardDefId: string; reason: string }[] | null;
  /** Only with DONE. */
  report: (RegistrationReport & { acceptedCount?: number }) | null;
  /** Only with DONE; keep it with the file. Null when the next import must check everything. */
  receipt: string | null;
}
export interface CardOverride {
  sourceId: string;
  rulesTextHash: string;
  overrideSource?: string | null;
  change:
    | "testsOnly"
    | { definition: Data }
    | {
        ability: [{ id: string } | { span: [number, [number, number]] }, Data];
      };
  tests: number[][];
}
export interface SupportEntry {
  cardDefId: string;
  status: string;
  knownGaps: string[];
  residue: Data[];
  lints: string[];
  faults: string[];
  stale: boolean;
}
/**
 * `cards` has one letter per format of `formats`, `L` legal, `B` banned, `R` restricted, `N` not
 * legal or not named, and then the status: `F` works, `P` partial, `U` unsupported.
 */
export interface CardCatalog {
  formats: string[];
  cards: Record<string, string>;
}
export interface ReplayResult {
  session: SessionId | null;
  stateHash: string | null;
  appliedActions: number;
  drift: string[];
  /**
   * Ids, ascending, of tokens and copies that the log pins but the replayed prefix has not
   * created yet, so nothing confirms their hashes. Empty after a full replay and on drift.
   */
  unconfirmedDefinitions?: string[];
  /**
   * Ids, ascending, of definitions that the replayed match made but no longer has, such as tokens
   * of a finished subgame, and that the log does not pin. Only older logs have them. Empty on drift.
   */
  unpinnedDefinitions?: string[];
}
export interface ObjectBreakdown extends Data {
  object: CardView;
  layers: {
    layer: string;
    operation: string;
    selection: "TIMESTAMP" | "CDA_FIRST" | "DEPENDENCY" | "LOOP";
    applied: boolean;
    effectId: string | null;
    counter: string | null;
    timestamp: string | null;
    sourceId: string | null;
    pt: [Integer | null, Integer | null] | null;
  }[];
  rules: {
    effectId: string;
    sourceId: string;
    timestamp: string;
    kind: string;
    action: string | null;
  }[];
}
export interface LegalityExplanation extends Data {
  legal: boolean;
  required: keyof Payloads;
  permissions: (
    | { rule: string }
    | { effectId: string }
    | { permission: string }
  )[];
  failures: (Data & { kind: string })[];
  redacted: boolean;
  invalidChoice: boolean;
}
export interface AutoTapSolution extends Data {
  activations: {
    index: number;
    source: Integer;
    abilityId: string;
    output: number;
  }[];
  produced: {
    manaType: string;
    source: Integer;
    sourceIsSnow: boolean;
    restrictions: string[][];
    riders: string[];
  }[];
  plan: { spent: number[]; ridersFired: [number, string[]][] };
}
export interface ManaCost {
  generic?: Integer;
  white?: Integer;
  blue?: Integer;
  black?: Integer;
  red?: Integer;
  green?: Integer;
  colorless?: Integer;
  snow?: Integer;
}

/** Load the bundled binary, or supply your own URL or bytes. Call before constructing an engine. */
export default async function init(input?: URL | BufferSource): Promise<void> {
  const source = input ?? new URL("./fineprint.wasm", import.meta.url);
  if (source instanceof URL && source.protocol === "file:") {
    const fsModule = "node:fs/promises";
    const { readFile } = await import(/* @vite-ignore */ fsModule);
    await boot({ module_or_path: await readFile(source) });
  } else {
    await boot({ module_or_path: source });
  }
}

// JSON carries u64 as decimal. Preserve integer tokens before JS's JSON parser rounds
// them. String tokens (including escaped quotes and numbers in ids) remain intact.
function parse<T>(s: string): T {
  const numbers: Integer[] = [];
  const encoded = s.replace(/"(?:[^"\\]|\\.)*"|-?\d+/g, (token) => {
    if (token[0] === '"') return token;
    const n = Number(token);
    numbers.push(Number.isSafeInteger(n) ? n : BigInt(token));
    return String(numbers.length - 1);
  });
  return JSON.parse(encoded, (_, v) =>
    typeof v === "number" ? numbers[v] : v,
  );
}
function encode(v: unknown, depth = 0): string {
  if (depth > 100) throw new RangeError("Binding value nested too deeply");
  if (typeof v === "bigint") return v.toString();
  if (typeof v === "number" && !Number.isSafeInteger(v))
    throw new RangeError("Use a bigint for 64-bit integers");
  if (Array.isArray(v))
    return "[" + v.map((x) => encode(x, depth + 1)).join(",") + "]";
  if (v instanceof Uint8Array) return encode([...v], depth + 1);
  if (v && typeof v === "object") {
    return (
      "{" +
      Object.entries(v)
        .filter(([, x]) => x !== undefined)
        .map(([k, x]) => JSON.stringify(k) + ":" + encode(x, depth + 1))
        .join(",") +
      "}"
    );
  }
  if (v === null || ["number", "string", "boolean"].includes(typeof v))
    return JSON.stringify(v);
  throw new TypeError("Unsupported binding value");
}
function id(v: Integer): bigint {
  if (
    (typeof v === "number" && !Number.isSafeInteger(v)) ||
    v < 0 ||
    v > 0xffffffffffffffffn
  )
    throw new RangeError("Invalid u64");
  return BigInt(v);
}
function run<T>(op: () => T): T {
  try {
    return op();
  } catch (e) {
    throw e instanceof Error ? e : new Error(String(e));
  }
}

/** Relationships in a single viewer's current stack, indexed from the top. */
export interface DemoStackEntry {
  kind: "spell" | "activated" | "triggered";
  controller: string;
  object: string | null;
  source: string | null;
  targets: (string | null)[];
}

export interface ChoiceAdvice {
  passWindow: "empty" | "mana" | "abilities" | null;
  payment: Answer | null;
  canMulligan: boolean;
  /**
   * Cards that the unfinished resolution has shown this seat and that its view, from before the
   * resolution, lacks. A card of another hand has an object id only when the question names it.
   */
  shown: { zone: "hands" | "graveyards" | "battlefield" | "exile" | "command"; card: CardView }[];
}

const adviceForChoice = Symbol();

/** Read-only suggestions for the answering seat's current request. */
export function choiceAdvice(
  engine: RulesEngine,
  session: Integer,
  chooser: Integer,
  requestId: Integer,
): ChoiceAdvice {
  return engine[adviceForChoice](session, chooser, requestId);
}

const stackForDemo = Symbol();

/** Local demo adapter. STACK_n references are valid only within this result. */
export function demoStack(engine: RulesEngine, session: Integer, viewer: Viewer): DemoStackEntry[] {
  return engine[stackForDemo](session, viewer);
}

/** Trusted in-process host. Only expose views to the named viewer and requests to their chooser. */
export class RulesEngine {
  #raw = new WasmEngine();
  [adviceForChoice](session: Integer, chooser: Integer, requestId: Integer): ChoiceAdvice {
    return this.#call("choiceAdvice", session, chooser, requestId);
  }
  [stackForDemo](session: Integer, viewer: Viewer): DemoStackEntry[] {
    return this.#call("demoStack", session, viewer);
  }
  #call<T>(method: string, ...args: unknown[]): T {
    return run(() => parse<T>(this.#raw.call(method, encode(args))));
  }
  free(): void {
    this.#raw.free();
  }
  getEngineInfo(): EngineInfo {
    return this.#call("getEngineInfo");
  }
  getFormats(): Format[] {
    return this.#call("getFormats");
  }
  registerBanList(list: Data): void {
    this.#call("registerBanList", list);
  }
  registerCardDatabase(bytes: Uint8Array): RegistrationReport {
    return run(() => parse(this.#raw.bytes("registerCardDatabase", bytes)));
  }
  /**
   * Starts an import that `continueCardDatabase` carries out in parts. The engine keeps its
   * earlier cards until the step DONE; an error or `cancelCardDatabase` ends the import and
   * changes nothing.
   */
  beginCardDatabase(
    bytes: Uint8Array,
    options: ImportOptions = {},
  ): ImportStep {
    run(() => parse(this.#raw.bytes("beginCardDatabase", bytes)));
    return this.#call("configureCardDatabase", options);
  }
  /**
   * Puts a card update (`.fpup`) into the database of an import that hasn't begun. With a receipt
   * the import then checks little more than the changed cards. `pendingCardDatabase` gives the
   * updated file to keep.
   */
  updateCardDatabase(update: Uint8Array): ImportStep {
    return run(() => parse(this.#raw.bytes("updateCardDatabase", update)));
  }
  /** The database of an import that hasn't begun, with its update. */
  pendingCardDatabase(): Uint8Array {
    return run(() => this.#raw.export("cardDatabase", 0n));
  }
  /** Works on up to `budget` cards, at least one, and never past the end of a step. */
  continueCardDatabase(budget: number): ImportStep {
    return this.#call("continueCardDatabase", budget);
  }
  cancelCardDatabase(): void {
    this.#call("cancelCardDatabase");
  }
  registerCardDefinitions(cards: Data[]): RegistrationReport {
    return this.#call("registerCardDefinitions", cards);
  }
  getCardDefinition(cardDefId: string): Data | null {
    return this.#call("getCardDefinition", cardDefId);
  }
  /** Status and legality of every registered card, small enough to keep in a client. */
  getCardCatalog(): CardCatalog {
    return this.#call("getCardCatalog");
  }
  registerCardOverrides(changes: CardOverride[]): RegistrationReport {
    return this.#call("registerCardOverrides", changes);
  }
  getCardSupportReport(
    filter: { status?: string; cardDefId?: string } = {},
  ): SupportEntry[] {
    return this.#call("getCardSupportReport", filter);
  }
  validateDeck(
    deck: Deck,
    format: Format,
  ): { valid: boolean; errors: Data[]; warnings: Data[] } {
    return this.#call("validateDeck", deck, format);
  }
  createMatch(config: MatchConfig, seed: Integer): SessionId {
    return this.#call("createMatch", config, id(seed));
  }
  forkMatch(
    s: SessionId,
    opts?: {
      determinizeFor?: PlayerId;
      forkSalt?: Integer;
      unknownCardPrior?: { lists: Record<string, Record<string, number>> };
    },
  ): SessionId {
    return this.#call("forkMatch", s, opts ?? null);
  }
  serializeState(s: SessionId): Uint8Array {
    return run(() => this.#raw.export("serializeState", id(s)));
  }
  deserializeState(bytes: Uint8Array): SessionId {
    return run(() => parse(this.#raw.bytes("deserializeState", bytes)));
  }
  exportReplayLog(s: SessionId): Uint8Array {
    return run(() => this.#raw.export("exportReplayLog", id(s)));
  }
  loadReplayLog(bytes: Uint8Array, index?: number): ReplayResult {
    if (
      index !== undefined &&
      (!Number.isSafeInteger(index) || index < 0 || index > 0xffffffff)
    )
      throw new RangeError("Invalid replay index");
    return run(() => parse(this.#raw.replay(bytes, index)));
  }
  getPlayers(s: SessionId): Integer[] {
    return this.#call("getPlayers", s);
  }
  getGameOver(s: SessionId): GameOver | null {
    return this.#call("getGameOver", s);
  }
  getOmniscientState(s: SessionId): Omit<View, "viewerId" | "zones"> & {
    zones: Omit<View["zones"], "hands" | "libraries"> & {
      hands: Record<string, CardView[]>;
      libraries: Record<string, CardView[]>;
    };
  } {
    return this.#call("getOmniscientState", s);
  }
  getDomainEvents(s: SessionId, viewer: Viewer): StepResult["domainEvents"] {
    return this.#call("getDomainEvents", s, viewer);
  }
  getPlayerView(s: SessionId, viewer: Viewer): View {
    return this.#call("getPlayerView", s, viewer);
  }
  getPendingChoice(s: SessionId): PendingChoice | null {
    return this.#call("getPendingChoice", s);
  }
  inspectObject(
    s: SessionId,
    object: Integer | `OBJ_${number}`,
    viewer: Viewer = "SPECTATOR",
  ): ObjectBreakdown | null {
    return this.#call("inspectObject", s, object, viewer);
  }
  explainLegality(
    s: SessionId,
    p: PlayerId,
    action: PlayerAction,
  ): LegalityExplanation {
    return this.#call("explainLegality", s, p, action);
  }
  previewAutoTap(s: SessionId, p: PlayerId, cost: ManaCost): AutoTapSolution[] {
    return this.#call("previewAutoTap", s, p, cost);
  }
  submitAction(s: SessionId, p: PlayerId, action: PlayerAction): StepResult {
    return this.#call("submitAction", s, p, action);
  }
  concede(s: SessionId, p: PlayerId): StepResult {
    return this.#call("concede", s, p);
  }
  submitTimeout(s: SessionId, p: PlayerId): StepResult {
    return this.#call("submitTimeout", s, p);
  }
  setPlayerYields(s: SessionId, p: PlayerId, yields: Data): void {
    this.#call("setPlayerYields", s, p, yields);
  }
  proposeShortcut(s: SessionId, p: PlayerId, proposal: ShortcutProposal | Data): StepResult {
    return this.#call("proposeShortcut", s, p, proposal);
  }
  executeSandboxCommand(s: SessionId, command: Data): StepResult {
    return this.#call("executeSandboxCommand", s, command);
  }
  /** Advance the shared synthetic-deck policy using the original match seed. */
  demoBotStep(s: SessionId, matchSeed: Integer): StepResult {
    return this.#call("demoBotStep", s, id(matchSeed));
  }
  botStep(s: SessionId, seed: Integer): StepResult {
    return this.#call("botStep", s, id(seed));
  }
}

/** Public engine contract for clients that accept an existing engine instance. */
export type IRulesEngine = Omit<RulesEngine, "free">;

/** Import a local deck file using card identifiers from this collection only. */
export { parse_deck_list as parseDeckListJson } from "../dist/fineprint.js";
