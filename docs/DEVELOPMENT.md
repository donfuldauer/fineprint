# Development guide

This file replaces a plan file: it holds the layout, commands, gates and contracts. The plan
itself is the set of GitHub issues labelled `work-unit` (milestones M1-M3). Process rules are in
`docs/PROCESS.md` (P1-P8, R1-R12); requirements are in `docs/SRS.md`.

## Toolchain

- Rust is pinned to exactly `1.97.0` in `rust-toolchain.toml` (profile `minimal`, components
  rustfmt and clippy). CI and every developer build use it. Changing it is a recorded decision
  in `docs/DECISIONS.md`.
- No extra targets are installed yet. The wasm target and `llvm-tools` arrive with later issues
  (CI #3, coverage #4, WASM binding #104).
- Platforms (REQ-NFR-003): Linux x86_64 `x86_64-unknown-linux-gnu`; Windows x86_64
  `x86_64-pc-windows-msvc`; macOS arm64 `aarch64-apple-darwin`; browsers
  `wasm32-unknown-unknown`.
- Edition 2024, resolver 3, license MPL-2.0 in every crate, `publish = false`.
- Satisfied by this layout: REQ-NFR-001 (one workspace, exact pin, unsafe confined to the FFI
  crate), REQ-ARCH-003 (crate and artifact naming), REQ-NFR-012 (MPL-2.0 in every package and
  header in every source file).

### Cloud agent environment

- Fresh Antigravity cloud VMs automatically run `.agents/environment.json` →
  `.agents/setup-env.sh` from the repository root (idempotent and safe to re-run with
  `bash .agents/setup-env.sh`).
- `.agents/setup-env.sh` ensures the pinned Rust toolchain from `rust-toolchain.toml` is installed
  with `rustfmt`, `clippy`, `llvm-tools`, and the `wasm32-unknown-unknown` target; installs
  `cargo-llvm-cov` at the exact version pinned in `.github/workflows/ci.yml` (prebuilt Linux binary
  with `cargo install --locked` fallback); installs any missing Linux prerequisites
  (`build-essential`, `pkg-config`, `curl`, `ca-certificates`, `python3`, `jq`, `git`); persists
  Cargo's bin directory in `~/.bashrc` for non-interactive shells; and warms the locked Cargo cache
  for the root workspace and `spikes/bindings`.
- Commit attribution: `scripts/install-git-hooks.sh` sets `core.hooksPath=.githooks` only when
  no other hook setup exists: it does not replace a `core.hooksPath` that points elsewhere or
  non-sample hooks (regular files or symbolic links) already in `.git/hooks`, but prints the manual
  command instead; `fineprint.coauthor` is always recorded; `FINEPRINT_FORCE_HOOKS=1` forces the
  replacement. When it prints "NOT enabling .githooks", an agent must make `.githooks/commit-msg`
  effective before any commit (call `.githooks/commit-msg "$1"` from the existing `commit-msg`
  hook, preserving every existing hook, or, only when none has to be kept, re-run with
  `FINEPRINT_FORCE_HOOKS=1`); no agent commit may be made while the trailer hook is not effective.
  `.githooks/commit-msg` then adds `Co-authored-by:` for the human contributor
  to agent-authored commits (`AGENTS.md` "Commit attribution"). Claude Code runs the script at
  `SessionStart`; `.agents/setup-env.sh` runs it on Antigravity VMs.
- Each issue works in its own git worktree `../fineprint-issue-<N>` (`work-issue` skill §2), or
  directly on a branch inside the checkout when a cloud sandbox restricts sibling directories and
  only one issue runs in the VM.
- Agent instructions and definitions are shared across Claude Code and Gemini / Antigravity:
  `AGENTS.md` is canonical (imported by `CLAUDE.md` and `GEMINI.md`), `.claude/agents/` and
  `.claude/skills/` hold the canonical prompts and skill procedures, and `.agents/agents/` and
  `.agents/skills/` provide Antigravity / Gemini adapters plus `pr-watch`.

## Workspace and crate map

| Crate | Path | Role | Depends on |
|---|---|---|---|
| `fineprint-base` | `crates/fineprint-base` | rules crate: shared base types | sha2 (SHA-256, FP-004) |
| `fineprint-dsl` | `crates/fineprint-dsl` | rules crate: DSL types and runtime | base, serde, serde_json, serde_json_canonicalizer (FP-010) |
| `fineprint-core` | `crates/fineprint-core` | rules crate: the rules engine | base, dsl, serde, rmp-serde (FP-017) |
| `fineprint-ingest` | `crates/fineprint-ingest` | offline card toolchain | base, dsl, core (execute smoke and behavioral tests with the engine, REQ-ING-008) |
| `fineprint-ffi` | `crates/fineprint-ffi` | C ABI; the only crate allowed unsafe code | bindings |
| `fineprint-bindings` | `crates/fineprint-bindings` | Shared language binding protocol | base, dsl, core, bot |
| `fineprint-wasm` | `crates/fineprint-wasm` | WebAssembly binding | bindings |
| `fineprint-bot` | `crates/fineprint-bot` | reference bots | base (PCG), core, dsl (tests only) |
| `fineprint-cli` | `clients/cli` | terminal client (library stub now) | core, ingest, bot |
| `lumen-decklist` | `clients/decklist` | Offline deck list import for both Lumen clients | csv, roxmltree, serde_json |
| `xtask` | `xtask` | repository automation (binary) | core (only for `cargo xtask pzl`, which runs scenarios on the engine: docs/DECISIONS.md "#51 FP-049 — The runner command lives in xtask", and `cargo xtask golden`, which records and replays games on the engine: #83 FP-081) |

Dependency direction is downward only: base, dsl, core, then bindings and tools. The rules
crates are base, dsl and core: no floats, no `HashMap`/`HashSet` (REQ-CORE-006, enforced by
`clippy.toml` `disallowed-types`). The other crates carry
`#![allow(clippy::disallowed_types)]`. Every crate except `fineprint-ffi` has
`#![forbid(unsafe_code)]`.

Code of `fineprint-core` expands keywords through `keywords::ALL_KEYWORDS`, which writes the short
forms of their parameters out first (REQ-DSL-014). `clippy.toml` `disallowed-methods` refuses
`KeywordRegistry::expand`, `KeywordRegistry::expand_all` and `KeywordArgs::new` in this crate. The
listed paths go through `keywords::as_written`, a module of the unit test build, so only
`cargo clippy --all-targets` (or `--tests`) checks them, and other crates may use the public
registry. docs/DECISIONS.md "#450" has the reasons.

### Naming (REQ-ARCH-003)

| Item | Name |
|---|---|
| Product / machine id | Fine Print / `fineprint` |
| Rust crate / .NET assembly / C header / WASM module | `fineprint-core` / `FinePrint.Core` / `fineprint.h` / `fineprint.wasm` |
| API namespace | `FinePrint` (for example `FinePrint.IRulesEngine`) |
| Offline card toolchain | `fineprint-ingest` |
| Card database artifact | `*.fpdb` (`CardDatabaseArtifact`) |
| Card update | `*.fpup` (`CardUpdate`) |
| Scenario / test files | `*.pzl` |
| Replay logs | `*.fpreplay` |

## `fineprint-core` module map

Modules live under `crates/fineprint-core/src/`. None exist yet; each directory is created by
the first issue that needs it.

| Module | Owns |
|---|---|
| `state/` | the game state model and canonical hash inputs; created by the first issue that needs it |
| `zones/` | zone containers and ordering; created by the first issue that needs it |
| `permanent/` | battlefield permanent state; created by the first issue that needs it |
| `objects/` | game objects and identity; created by the first issue that needs it |
| `layouts/` | card layouts and faces; created by the first issue that needs it |
| `memory/` | remembered information about objects; created by the first issue that needs it |
| `knowledge/` | hidden-information and knowledge tracking; created by the first issue that needs it |
| `txn/` | transactions and rollback; created by the first issue that needs it |
| `events/` | the event model and event log; created by the first issue that needs it |
| `choice/` | the pending-choice protocol; created by the first issue that needs it |
| `replacement/` | replacement and prevention effects; created by the first issue that needs it |
| `triggers/` | triggered abilities and the stack of triggers; created by the first issue that needs it |
| `layers/` | continuous-effect layering and dependencies; created by the first issue that needs it |
| `sba/` | state-based actions; created by the first issue that needs it |
| `turn/` | turn, phase and step structure; created by the first issue that needs it |
| `actions/` | player and special actions; created by the first issue that needs it |
| `casting/` | casting and activation procedure; created by the first issue that needs it |
| `mana/` | mana pool and payment; created by the first issue that needs it |
| `resolve/` | stack resolution; created by the first issue that needs it |
| `interp/` | the DSL interpreter; created by the first issue that needs it |
| `effects/` | effect primitives; created by the first issue that needs it |
| `designations/` | designations and markers; created by the first issue that needs it |
| `combat/` | combat procedure; created by the first issue that needs it |
| `keywords/` | keyword macros; created by the first issue that needs it |
| `native/` | native-effect registry; created by the first issue that needs it |
| `loops/` | loop detection and shortcuts; created by the first issue that needs it |
| `scenario/` | the `.pzl` scenario format: the defensive loader (`parse_scenario`), the runner (`run_scenario`, `evaluate_assertions`), the `ScenarioHost` seam and the reference host `StateHost` (#51 FP-049; see "`.pzl` scenarios" below) |
| `api/` | the public engine facade; created by the first issue that needs it |
| `view/` | redacted player and spectator views, the omniscient state and their SRS 15.2 wire schema (JSON, MessagePack): `Viewer`, `ViewSource`, `project_view`, `omniscient_state` (#80 FP-078; see "Wire protocol and redacted views" below) |
| `replay/` | replay logs: the `.fpreplay` format (`ReplayLog`, `ReplayHeader`, `ReplayAction`, `encode` / `decode`, `format_hash`), the recording wrapper `ReplayRecorder` (`export_replay_log`), drift detection and strict replay (`load_replay_log`, `DriftReport`) and the golden harness (`replay::golden`: `record_scripted_game`, `check_golden`) (#83 FP-081; see "Replay logs" below) |
| `sandbox/` | sandbox commands (REQ-API-003, SRS 13.3): the `SandboxCommand` set (eight groups), `SandboxRequest` with `run_sba_and_triggers_after`, the `SandboxHost` seam, the executor `SandboxMode` (sticky `sandboxed` flag, all-or-nothing commands, `RewindToSnapshot` through `txn::SnapshotStore`) and the reference host `StateSandboxHost` (#84 FP-082; see "Sandbox commands" below) |
| `fork/` | determinized forking (REQ-API-004, SRS 13.4): `ForkComponents`, `ForkRequest`, `ForkContext` with `UnknownCardPrior`, `ForkError`, `fork_components` (plain deep copy, or a copy resampled for one player with the PRNG reseeded from the fork salt; LKI records of resampled cards dropped) (#85 FP-083; see "Determinized forking" below) |
| `support/` | support-report data; created by the first issue that needs it |
| `format/` | shared formatting helpers; created by the first issue that needs it |

### Keyword macro registry (REQ-DSL-014)

Every CR 702 keyword ability is defined once, as a macro in `crates/fineprint-core/src/keywords/`,
or is deferred. `KeywordRegistry::with_all()` holds every family. The unit tests in
`keywords/completeness_tests.rs` keep the registry and the bundled `RulesVocabulary` in step
(registered + deferred = the vocabulary's keyword abilities, no overlap, no id outside it).

| Family | File | Registry constructor / register function | Ids constant | CR range | Macros |
|---|---|---|---|---|---|
| evergreen | `evergreen.rs` | `KeywordRegistry::evergreen`, `register_evergreen` | `EVERGREEN_IDS` | CR 702 | 19 |
| combat | `combat.rs` | `KeywordRegistry::with_combat`, `register_combat` | `COMBAT_IDS` | CR 702 | 15 |
| costs | `costs.rs` | `KeywordRegistry::with_costs`, `register_costs` | `COST_IDS` | CR 702 | 25 |
| payment | `payment.rs` | `KeywordRegistry::with_payment`, `register_payment` | `PAYMENT_IDS` | CR 702 | 4 |
| triggers | `triggers.rs` | `KeywordRegistry::with_triggers`, `register_triggers` | `TRIGGER_IDS` | CR 702 | 15 |
| ext_a | `ext_a.rs` | `register_ext_a` | `EXT_A_IDS` | 702.24-702.63 | 25 |
| ext_b | `ext_b.rs` | `register_ext_b` | `EXT_B_IDS` | 702.64-702.99 | 25 |
| ext_c | `ext_c.rs` | `register_ext_c` | `EXT_C_IDS` | 702.101-702.136 | 23 |
| ext_d | `ext_d.rs` | `register_ext_d` | `EXT_D_IDS` | 702.137-702.171 | 24 |
| ext_e | `ext_e.rs` | `register_ext_e` | `EXT_E_IDS` | 702.177-702.196 | 17 |
| digital | `digital.rs` | `register_digital` | `DIGITAL_IDS` | none (`docs/EXT-DIGITAL.md`) | 1 |
| keyword actions | `actions.rs` | `expand_action` (not registry macros) | `ACTION_IDS` | CR 701 | 71 ids |

The eleven families total 193 macros (`KeywordRegistry::with_all().ids().len()`); with the three
deferred keywords below they account for the vocabulary's 196 keyword abilities: 195 of CR 702 and
PRISMATIC, which `vocab` adds with the rule reference `EXT-DIGITAL`.

Deferred keywords (`DEFERRED_KEYWORDS`, `deferred_keyword(id)`):

| Id | CR ref | Reason | Milestone |
|---|---|---|---|
| `HIDDEN_AGENDA` | 702.106 | intrigue cards only (CR 315.1, 702.106a) | M3 (variants, #137 FP-135) |
| `PARTNER` | 702.124 | modifies Leader deck construction (702.124a) | M2 (Leader, #127 FP-125) |
| `VISIT` | 702.159 | Venue cards only (702.159a, 718.1) | M3 (variants, #139 FP-137) |

A keyword with no macro that is listed as deferred makes a card UNSUPPORTED (SRS REQ-ING-005);
expanding it gives `KeywordError::UnknownKeyword`. `docs/cr-citations.json` must contain every
macro's `cr_ref` and `cr_rules`: run `cargo xtask cr index`, then `cargo xtask cr check`.

### Replay logs (#83 FP-081)

`crates/fineprint-core/src/replay/` implements REQ-API-005 (SRS 13.2 `exportReplayLog` /
`loadReplayLog`, SRS 13.5 drift). It does no I/O; the host reads and writes `.fpreplay` files.

**Byte layout (format version 2).** `body ++ sha256(body)`: one MessagePack value
(`rmp_serde::to_vec_named`, structs as maps, camelCase member names, no floats, no hash-ordered
containers) followed by a 32-byte SHA-256 trailer (the session-envelope framing of FP-077 with its
own magic). Body members, in order: `magic` (`fineprint.replay`), `formatVersion` (2), `header`,
`seed`, `decks`, `startingPlayer` (raw id or nil), `actions`, `stateHashes`. Actions are
externally tagged: `{"respond": {"player", "requestId", "response"}}`, `{"concede": {"player"}}`,
`{"timeout": {"player"}}`; `response` mirrors every `ChoiceResponse` variant (camelCase variant
and member names, unit variants as plain strings, ids as raw `u64`). `stateHashes` has
`actions + 1` entries: the omniscient `stateHash` (`0x` + 64 lowercase hex) right after
`create_match` and after every action.

**Header** (SRS 13.5): `engineVersion`, `rulesBaseline`, `dslSchemaVersion`, `prngAlgorithmId`
(from `engine_info()`), the full `format` and its `formatHash` (`sha256:` + hex SHA-256 of the
RFC 8785 canonical JSON of the `FormatConfig`), `definitionHashes` (`cardDefId ->
definitionHash`, copied verbatim, of every card definition instantiated in the match) and
`sandboxed` (from the omniscient state). The pins only grow: the journal adds the definitions of
the state after each accepted action, those of a game around a subgame and of a subgame that ends,
and those that a specialization or a game restart replaced (#437). The first hash of an id stays, so
the header after `k` actions is part of the header after any later action. The deck lists and, in
Intrigue, the name catalog are pinned as well.

**Decoder** (`ReplayLog::decode`, untrusted input, R12), in this order: more than
`MAX_REPLAY_BYTES` (64 MiB) is `TooLarge`; under 33 bytes or a trailer mismatch is `Malformed`;
a body that is not a map whose `magic` is `fineprint.replay` is `Malformed`; another
`formatVersion` is `UnsupportedVersion(v)` (probed before the full schema); then the strict decode
(unknown, missing or mistyped members, trailing bytes: `Malformed`) and the structural checks (at
most `MAX_ACTIONS` actions, `actions + 1` well-formed state hashes, a well-formed `formatHash`,
non-empty definition ids and hashes). Declared lengths never drive allocation and MessagePack
nesting is capped at 32; it never panics. `encode` applies the same structural checks and is
deterministic; `decode(encode(x)) == x`. Whether `formatHash` matches `format` is drift, not
malformedness.

**Recorder.** `ReplayRecorder<E: IRulesEngine>` implements `IRulesEngine` by delegating every
method and returning the inner result unchanged. It records each session created through it:
`create_match` (configuration, seed, hash 0), and every `submit_action` (`respond`, every pass
included), `concede` and `submit_timeout` that succeeds, with the hash after it; a refused call
records nothing; `set_player_yields` is never recorded. It remembers the `definitionHash` of every
definition registered through it (`with_definitions` declares definitions registered before
wrapping). `export_replay_log(session)` works for finished games too; `NotRecorded` for a session
it did not see created, `MissingDefinition(id)` for a deck card it never saw registered.

**`load_replay_log(engine, log, database, up_to)`.** Checks the structural invariants
(`Malformed`), then `up_to` (`None`: every action; `Some(n)`: exactly the first `n`, `0` = only
the created match; `n > actions` is `IndexOutOfRange`, checked before drift), then drift: entries
`EngineVersion`, `RulesBaseline`, `DslSchemaVersion`, `PrngAlgorithm`, `FormatHash`, then
`DefinitionChanged` / `DefinitionMissing` ascending by `cardDefId` (database definitions the log
does not name are not drift; derived definitions are checked later, see below). Any drift returns the report with `session: None` and leaves the
engine untouched. There is no non-strict mode: strict replay runs only on the exact pinned
database. Otherwise it registers the database (`DatabaseRejected`), creates the match (`Api`),
applies the actions (`ActionRejected { index }`) and compares every checkpoint
(`Diverged { applied }`). Registration and playback are staged: a failed replay leaves the engine
as it was.

**Derived definitions (#424).** The engine derives the definitions of inline tokens, predefined
tokens and copies during the match. The header pins them, but no host can supply them. An id is
derived if it is `inline.` and 64 lowercase hex digits (`replay/derived.rs` owns the format), the
supplied database does not have it, and no deck of the log names it. Such ids are left out of the
drift check above and compared with the pins of the replayed match after playback: another hash is
`DefinitionChanged`, and one the match never made is `DefinitionMissing`, with the ordinary drift
result. After a prefix (`up_to` below the number of actions) an id not made yet can't be judged and
is listed in `ReplayLoadResult::unconfirmed_definitions` (`unconfirmedDefinitions` in the
bindings), which is empty otherwise. A changed token template is drift of the card that holds it.
A perpetual edit keeps the id of its card, so the header pins the definition without the edit.

**Required and dropped definitions (#437).** After playback every definition of the current state,
of a rewound timeline, of the deck lists and of the Intrigue name catalog needs a matching pin;
otherwise the log is `Malformed`. A definition that the replayed match made and dropped (a finished
subgame, a specialization, a restart) is compared if the header pins it. If it doesn't, the load
succeeds and lists the id in `ReplayLoadResult::unpinned_definitions` (`unpinnedDefinitions` in the
bindings). Only logs of an exporter before CR-112 lack such pins. Every prefix of a newer log loads.

Replay headers include the sandbox flag and the hashes of instantiated definitions.
Sessions restored by `deserialize_state` do not retain an export journal.

### Sandbox commands (#84 FP-082)

`crates/fineprint-core/src/sandbox/` implements the SRS 13.3 command layer (REQ-API-003). It is
engine-level tooling, not a CR procedure (SRS 2.5), and cites no rule.

- **Commands.** `SandboxRequest { command, run_sba_and_triggers_after }`; `SandboxCommand` has the
  eight groups (`SpawnCard`, `MoveObject`, `MutatePlayer` with `PlayerMutation`, `MutatePermanent`
  with `PermanentMutation`, `JumpToPhaseStep`, `InjectContinuousEffect` /
  `InjectReplacementEffect` / `InjectTrigger`, `RewindToSnapshot`, `SetLibraryOrder` / `RevealTo`).
- **Executor.** `SandboxMode<S>` holds the sticky `sandboxed` flag and a `SnapshotStore` of
  decision ticks (`record_tick`, default capacity `DEFAULT_SNAPSHOT_CAPACITY` = 64).
  `execute(host, request)` sets the flag first (even for a call that then fails), snapshots the
  host, rewinds (on a clone of the store, committed on success) or calls `host.apply` once, then
  runs `host.run_sba_and_triggers()` once when asked; any error restores the host and leaves the
  store unchanged. Nothing lowers the flag.
- **Reference host.** `StateSandboxHost` over `SandboxComponents` (game state, zones and id
  generator, permanents, Memory, LKI, event state, knowledge, mana pools, lands played). Event-only
  changes (moves, object counters and damage, face-down status, phase/step) go through
  `EventContext`; only non-bypassed `MoveObject` batches are listed in `trigger_visible_batches()`.
  The component host tracks transformation, meld and merge on permanents and validates injected DSL.
- **Facade (#345).** Call `IRulesEngine::execute_sandbox_command` with a session and a request.
  The binding takes `executeSandboxCommand(session, request)`. For example,
  `{"command":{"MutatePlayer":{"player":1,"mutations":[{"SetLife":12}]}},"runSbaAndTriggersAfter":true}`.
  The world processes moves on the event bus. Replacement and trigger bypass are independent.
  The optional settle uses the same SBA and placement loop as priority. A move or settle can
  ask a player to choose a replacement or order triggers, even inside a cast or after a rewind.
  Check the returned pending choice and submit the response as in normal play. The interrupted
  action resumes with its earlier decisions validated against the edited world. A direct edit
  without settlement must preserve the replayed state and decision type.
- **History (#212, #345).** `allowEngineUndo` enables rewind. `freeGraveyardReorder`
  separately enables graveyard reordering. Both format options default to false.
  A permitted call latches `sandboxed` in the views and replay header, including after a rewind.
  Saves store the flag and the ordered commands. See the decision record for checkpoint details.

### Determinized forking (#85 FP-083)

`crates/fineprint-core/src/fork/` implements SRS 13.4 (REQ-API-004) over the engine's public
components. It is engine-level tooling, not a CR procedure, and cites no rule. The module
documentation is the specification.

- **API.** `fork_components(&ForkComponents, &ForkRequest, &ForkContext) -> Result<ForkComponents,
  ForkError>`, pure (the parent is borrowed; an error changes nothing). `ForkComponents` holds the
  game state, zones and id generator, permanents, Memory, LKI, event state, knowledge and `defs`
  (`CardId` to `CardDefinitionDSL`). `ForkRequest { determinize_for, fork_salt }` defaults to a
  plain fork with salt 0.
- **Plain fork.** `determinize_for == None` returns `parent.clone()` exactly; the PRNG is not
  reseeded.
- **Determinized fork for P.** Objects P cannot identify (`Knowledge::can_identify`) and
  face-down components of merged permanents P does not control or know are unknown slots. Per owner, the list source is the exact deck list (P's own, or any owner's when
  `deck_lists_open`) or the host `UnknownCardPrior`; minus P's identified cards it gives the
  constrained multiset. The PRNG is reseeded with `Pcg64Dxsm::fork(fork_salt)`; identities are
  drawn by rejection sampling (sequential draws without replacement, owner then object id
  ascending, budget `FORK_SAMPLE_ATTEMPTS` = 64), then free library objects (positions P does not
  know) are sorted by id and shuffled into the free indices. P's knowledge and view are unchanged;
  other viewers lose their position entries for permuted libraries.
- **No leak.** The output never depends on the true definitions of unknown slots or the parent
  order of free library objects (property tests over 256 random worlds in
  `src/fork/property_tests.rs`). LKI records of resampled cards are dropped from the fork with
  `LkiStore::retain` (records of cards P identifies are kept exactly); a consistent context
  never fails on LKI (see `docs/DECISIONS.md`, "#85 FP-083 — LKI of resampled cards is dropped
  via LkiStore::retain").
- **Facade (#347 FP-201).** `IRulesEngine::fork_match(session, ForkOptions)` takes the viewer,
  optional salt and an `UnknownCardPrior`. In bindings use
  `forkMatch(session, {determinizeFor: 1, forkSalt: 42, unknownCardPrior: {lists: {PLAYER_2: {example: 60}}}})`.
  Supply registered definition ids. Search saves depend on the originating engine's immutable
  root store. Hidden cards of planar, scheme, venue and device decks are resampled too (an
  opponent's from the prior's supplementary entries; without enough of them they stay
  undefined). A face-down card in the command zone is drawn only from list entries with a
  secretly chosen name, and such cards never enter a hand or library; its names are redrawn from
  the registered card names. A sideboard is kept for its owner, or for all with open lists. Before
  the sample is drawn, library and hand cards that the viewer cannot identify get ids that do not
  tell which card they are (`api/host/veil.rs`). A fork inside a cast, a resolution or another open
  action samples the game before the action, with the cards that the viewer has seen since, and
  carries out the action again (`api/fork/action.rs`). Secret picks and orders of other players are
  made by the sample; only their size and what the viewer saw of them come from the match. If the
  sample cannot reproduce the open question, the fork fails without changing the original. While
  the opening deal is unfinished, or if a sandbox edit belongs to the action, the recorded world is
  sampled instead and the ids stay. See `docs/DECISIONS.md` for resumable decisions and portability.

## Interactive API host (#334 FP-193)

Use `get_pending_choice` to obtain the chooser, request id and offered actions. Deliver a
private request only to its entitled seats. Priority menus can identify cards in hand even
when the battlefield is empty. Pass the selected response to `submit_action` with the current
request id. A cast can lead to modes, targets, payment, priority passes, then resolution.
The stack zone lists card-backed spells. The host also orders cardless activated and
triggered abilities on the resolution stack. A session save replays this state from the seed,
definitions and accepted responses. The scripts in `api/play_tests.rs` cover a complete game,
explicit targets, pregame choices, plot, hidden information and restoration.

The two-seat tests in `tests/spec_api_stack.rs` cast an Aura targeting a player,
then answer it with `COPY_SPELL_OR_ABILITY` or `CHANGE_TARGETS`. They save and
restore each pending target choice. The same tests cover `CAST_FROM` with
free and alternative costs and `native.copy.cast_copy_of_card`. A direct
Aura entry chooses an attachment without triggering targeting abilities.

The demo gameplay tests in `api/effects_tests.rs` cover attachment and reattachment,
named and inline token creation, divided damage, token copies, amass, incubation,
proliferation, Saga chapter triggers and modal face selection. Damage shares
belong to the announced target group. An illegal target loses its share on
resolution. Regeneration can replace destruction from lethal damage as well
as a destroy instruction. Counter movement, proliferation and token creation
use the replacement bus. The token vocabulary supplies characteristics and
the live adapter compiles a subset of its activated abilities.
A chapter is a self-referencing `COUNTERS_PUT` trigger with a positive integer in
`filters.chapter`. Each chapter triggers when the lore count first crosses its
number from below, including multiple crossings in one event. Register named
token definitions alongside the deck so the session can retain them for replay.

### Live instruction coverage and limits

The API host checks nested scripts and native calls in
`api/host/instructions.rs::supported`. It excludes unsupported spell and
activation scripts from offers and skips unsupported trigger scripts.
Registration asks the same functions. It refuses a definition with an
instruction that the host doesn't have, in any ability, mode, branch and face,
and an activated mana ability that `World::fixed_production` can't run
(`docs/DECISIONS.md`, "#446 — An ability with an instruction that the host can't
run is a fault at registration"). Under `Warn` such a card can still be played,
and the ability is dropped as described above.
It also tries each activated and triggered ability once
(`support/ability_trials.rs`), and refuses a replacement that no reader of its
event takes (`api/host/replacement/unread.rs`). Neither guarantees that every
ability will run: a trial has no real event, payment or history.
It also refuses token instructions, characteristic modifications and granted
keywords that play can never carry out, in every ability, branch and face
(`api/host/inline_tokens.rs`; `docs/DECISIONS.md`, "#442 — Modifications that
play refuses are faults at registration"). Extend the shared functions in
`layers/statics.rs` when you add an operation, so that both sides know it.
It also refuses a cost on a mode of a triggered ability, which nothing could
charge; modes of spells and activated abilities can have one (`docs/DECISIONS.md`,
"#447 — A cost on a mode of a triggered ability is refused").
It also refuses a printed replacement ability with a limited number of uses
(`shield`), which nothing counts (`docs/DECISIONS.md`, "#451 — A printed
replacement with a limited number of uses is refused").

A cost can have at most 64 items, those inside `COMPOSITE` and `PAY_ONE_OF`
included (`payments/limits.rs`, `MAX_COST_ITEMS`). Registration refuses a
definition with a longer one; one item with a large count isn't limited
(`docs/DECISIONS.md`, "#487 — At most 64 items in one cost").

Registration also refuses a special action that could never be taken
(`api/host/specials.rs`, `special_fault`). For morph, disguise, suspend, plot and
foretell, printed or granted, the keyword cost can't have `PAY_ONE_OF` or
`LOYALTY`; for suspend, plot and foretell it also can't tap, untap or exert the
source (`docs/DECISIONS.md`, "#508 — Costs of special-action keywords"). The
other shapes that play would pass over in silence are listed in
`api/host/silent_shapes.rs`.

Costs that pick objects are paid by the first choice of objects that pays all
their items (`casting/assign.rs`; `docs/DECISIONS.md`, "#448 — A cost is payable
if some choice of objects pays all of it"). A known limit is the order of the
items: with "sacrifice a creature" listed before "tap an untapped creature" on a
printed ability and only one creature, the cost stays unpayable unless that
creature is the source (#385). Another is time: a cost of several
items takes seconds on boards of about 100 permanents if an earlier item can move
a permanent that changes others.

The two-seat sessions in `tests/spec_api_live_matrix.rs` exercise the following
operations through the public API.

| Area | Exercised behavior |
| --- | --- |
| Layouts and control | Transform, convert, turn face up or down, phase out, gain and exchange control, goad, meld, mutate merge, manifest and cloak |
| Designations and keyword actions | Set designations, venture, Ring tempts, increase speed, empower, explore, connive, discover, blight and waterbend |
| Effects and triggers | Create continuous effects, delayed triggers and reflexive triggers |
| Script control and memory | `IF`, `FOR_EACH`, `REPEAT`, `REPEAT_WHILE`, `MAY`, `UNLESS`, `CHOOSE_MODE`, `VOTE` and `REMEMBER` |

The flow tests in `api/host/flow_tests.rs` also cover predicate-dependent
expiry, remembered objects after zone changes and the step budget for loops.
A ballot records one choice per voter. Multiple votes per player still need
the additional DSL form described in CR-045. Instruction-level mode choices
are separate from modes chosen during casting.

A live match never refuses an answer because of a work limit
(`docs/DECISIONS.md`, "#409 — What a match does when a work limit is exceeded").
Each case except the last four rows reports one `EngineFaultEvent` of kind
`WORK_LIMIT_EXCEEDED`. The smoke test of a registration still refuses a
definition that hits a limit.

| Limit | Value | Beyond it |
| --- | --- | --- |
| Count of one token, `DRAW` or `REPEAT` instruction | 4096 | The instruction does nothing. A `DRAW` that nothing could replace draws the library and once more, without a fault |
| `REPEAT_WHILE` | its `maxIter` | The loop ends; completed iterations stay |
| Instructions in one resolution | 1,000,000 | The rest is not carried out; the object finishes resolving |
| New objects in one resolution, and in one event batch | 4096 | The instruction does nothing, or the replacement effect that adds too many is left out |
| Events of one batch, nesting, replacements of one event | max(4096, 4 × submitted), 64, 256 | The batch runs again without the effect that crossed the limit |
| Waiting triggers after a batch | 4096 | The triggers of that batch are removed |
| Any of these while a cost is paid, if it reaches the action | | The action is reversed; the player keeps priority |
| Life total, number of counters, marked damage | signed 64-bit range | The number stays at the end of the range |
| Heartbeat without a repeated position | 1,000,000 steps | `STEP_BUDGET_EXCEEDED`; the match pauses |
| Consecutive checks of state-based actions that each perform something, also while ending the turn or the combat phase | 10,000 | `STEP_BUDGET_EXCEEDED`; the match pauses |
| Those of them that create objects | 500 | `STEP_BUDGET_EXCEEDED`; the match pauses |
| Cleanup steps in one turn | 10,000 | `STEP_BUDGET_EXCEEDED`; the match pauses |

Such a run of checks ends when a check performs nothing or a player is asked
something; then the counts start again (`docs/DECISIONS.md`, "#436 — A budget for
a run of state-based-action checks"). `LoopConfig` holds both limits and `K_max`.
Tests of live matches use smaller ones through `RUN_LIMITS` in
`api/host/work_limits.rs`.

A repeated position is a draw, not a limit. So is a chain of state-based actions
in which only life totals or meaningless counters grow and nothing reads them
(`docs/DECISIONS.md`, "#422 — Endless chains of state-based actions").
`api/host/loop_reads.rs` is the whitelist of what doesn't read such a number. A
new variant of a DSL or engine enum needs a decision there; if unsure, count it as
reading. New state of the match that can decide a check belongs in
`api/host/loop_growth.rs`; its patterns list every field of `World` and `Play`.

The event log (`events/log.rs`) shares sealed blocks of 64 batches between
snapshots. `batches()` returns a view, not a slice. Use `batches_since(index)`
instead of skipping, so that a step doesn't take longer as the log grows.

Nor does it refuse an answer because a definition can't be carried out
(`docs/DECISIONS.md`, "#412 — What a match does when a definition can't be
carried out"). The smallest part is left out: one instruction, replacement
effect, entry rule, static ability or trigger. An action being announced or paid
for is reversed. The fault has the kind `DEFINITION_ERROR` and fails the smoke
test and scripted scenarios too. Raise `ChoiceError::Definition` where code reads
a definition, `Invalid` for a wrong answer, and `Procedure` only for a broken
invariant: that one still stops the match.

The host tests in `api/host/interaction_tests.rs` cover independent damage
divisions with overlapping targets, Role attachment and layer changes, and
predefined token activation restrictions. Complex token text outside the
compiled vocabulary still needs an explicit ability definition.

Native calls require a registered operation and version. Use a priority
action to activate an ability. The standalone `native.action.activate` macro
lacks the proposal needed for announcement and payment. The mana adapter
handles intrinsic lands, fixed WUBRGC output (up to 4096 units per activation)
and the registered reveal-top producer. Arbitrary mana programs remain
unsupported.

A mana ability can have any combination of costs that the payment pipeline can
pay without a payment window of its own (`payments/mana_costs.rs`;
`docs/DECISIONS.md`, "#449"): `{T}`, `{Q}`, life, energy, tapping, sacrificing,
discarding, exiling, returning, revealing, counters, exerting, detaching,
beholding, blighting, evidence and forage, also in a `COMPOSITE`. One mana part
without X is paid from the mana that is already in the pool. `{0}`, `{X}`,
`WATERBEND`, `PAY_ONE_OF`, `LOYALTY` and every cost that moves cards to or from
a library are faults at registration, and so is a mana ability that functions
outside the battlefield without exiling or discarding its own card there. The
auto-tap solver, the default payment and the highest X count only abilities that
cost `{T}`, the sacrifice of their source, or both. The player activates all
others, at priority or in the payment window, and an offer counts their mana
only once it is in the pool.

Costs use the announcement and payment pipeline. Choose hybrid and life-paid
symbols in written order, including symbols on selected modes and additional
costs. A mode may carry an optional nonempty `cost` array (CR-051). A reduction
with a choice of halves prompts separately during cost calculation. The player
may activate mana abilities inside the payment window and use supported payment
methods including convoke, improvise and delve. Tap and self-sacrifice mana
abilities on one source offer their own outputs and share one preview opportunity.
The preview probes up to 4096 mode subsets and a bounded set of symbol assignments
per subset. The auto-tap solver has its own search budget. A large or conditional
mana combination can therefore need pre-floating.

Plot, foretell, suspend, unlocking a door and turning a card face up use the
special-action payment path. A face-down cast uses the morph or disguise
profile. The controller can use the keyword cost on a manifested or cloaked
card as well as a qualifying creature mana cost. Synthetic pregame markers are
`BEGIN_ON_BATTLEFIELD` and `REVEAL_FROM_OPENING_HAND`.

## Wire protocol and redacted views (#80 FP-078)

The `view` module (`crates/fineprint-core/src/view/`) is the engine's security boundary: what a
client may see (REQ-NET-001, REQ-NET-002, REQ-CORE-004; SRS 2.4, 15.1, 15.2).

**API.** `ViewSource::new(game, zones, permanents, memories, knowledge, defs)` borrows the engine
components; builder setters `with_events` (phase, step, counters, marked damage, the turn log;
default none: phase and step `null`), `with_format` (`rulesBaseline`; default
`RULES_BASELINE`), `with_state_version` (default 0), `with_match_id` (default `match-0`) and
`with_sandboxed` (default false). `project_view(&src, Viewer::Player(p) | Viewer::Spectator)`
returns the `RedactedGameStateView`; `omniscient_state(&src)` returns the `OmniscientGameState`.
The facade exposes both as `IRulesEngine::get_player_view(session, viewer)` (`getPlayerView`) and
`IRulesEngine::get_omniscient_state(session)` (`getOmniscientState`), re-exporting `Viewer`,
`RedactedGameStateView`, `OmniscientGameState` and `ViewError` from `api`. Errors:
`UnknownSession`; `UnknownPlayer` for a player viewer who is not in the match (a spectator is
always valid). Both calls are pure and deterministic.

**Never client-safe.** The omniscient state, `ViewSource` and the omniscient
`StepResult.events` must never be sent to a client. Per-viewer redaction of event deltas
(SRS 15.1, second bullet) is `view::redact_events` (see "Domain event stream" below); it is not
wired into the facade yet, so clients get state through `getPlayerView` only.

**Root** (every view and the omniscient state): `matchId` (`match-<session id>` in the facade),
`stateVersion` (u64), `stateHash`, `rulesBaseline`, `sandboxed`; views add `viewerId`
(`PLAYER_<n>`, `null` for the spectator). Then `turnInfo`, `players[]` (turn order) and `zones`.

- `stateHash` = `"0x"` + the 64 lowercase hex digits of `GameState::state_hash()` of the live
  game (the canonical game-state hash, not the facade's internal world digest).
- `stateVersion` (facade) = the number of answers the match has accepted, plus 1 once a
  concession or a timeout loss ended the game. Every state-changing call raises it; a restored
  session (`deserializeState`) reports the same value.
- Both are computed from the omniscient state only and are identical for every viewer and for
  the omniscient state at the same moment.

**`turnInfo`**: `turnNumber`, `activePlayerId`, `priorityPlayerId`, `phase` (`BEGINNING`,
`PRECOMBAT_MAIN`, `COMBAT`, `POSTCOMBAT_MAIN`, `ENDING`), `step` (`UNTAP`, `UPKEEP`, `DRAW`,
`BEGINNING_OF_COMBAT`, `DECLARE_ATTACKERS`, `DECLARE_BLOCKERS`, `FIRST_STRIKE_DAMAGE`,
`COMBAT_DAMAGE`, `END_OF_COMBAT`, `END`, `CLEANUP`), `dayNight`, `monarch`, `initiative` (the
first player in turn order holding the `monarch` / `initiative` player designation).

**`players[]`**: `playerId`, `life`, `inGame` (no `lostTheGame` designation), `manaPool[{color,
amount, restrictions[]}]`, `counters` (player counters by kind), `designations{speed,
citysBlessing, ringTemptCount}` (from the player designations `speed`, `citysBlessing`,
`ringTemptCount`), `landsPlayedThisTurn`, `landPlaysAllowed`, `maxHandSize`, `handCount`,
`libraryCount`, `leaderDamageTaken` (by `CARD_<n>`).

**Play state (#339).** The facade supplies mana pools, land counts and per-player limits
through `ViewSource::with_play_state`. An empty pool is `[]`, zero plays is `0`, and
an unlimited hand uses `i64::MAX`. A source without play state keeps the original defaults
of `[]`, `null`, one land play and seven cards. A source can use `with_day_night` to supply
the game-level designation. The facade currently reports `null` for `dayNight` and `{}`
for `leaderDamageTaken`. Object views compute `manaValue` off the stack (X = 0).
Use priority offers for activation legality. The `isActivatableNow` descriptor remains
a placeholder.

**Zones**: `battlefield`, `stack` (top first), `hands` and `libraries` and `graveyards` (maps by
`PLAYER_<n>`), `exile`, `command`. An object entry has `objectId`, `ownerId`, `controllerId`,
`status{tapped, flipped, faceDown, phasedOut}`, `summoningSick`, `designations` (permanent
designations: `true`, an integer or a text), `memory`, `counters`, `markedDamage`,
`combatState{attacking, blocking, blocked}` (`attacking` is `PLAYER_<n>`, `OBJ_<n>`, `REMOVED`
for an attacker whose target left combat, or `null`; `blocked` is `null` unless attacking),
`attachedTo`, `attachments`; and, only when the viewer may identify it, `cardId`, `cardDefId`,
`definitionHash` (`sha256:<hex>`), `supportStatus` (as loaded; nothing here sets `VERIFIED`) and
`evaluatedCharacteristics{name, manaCost, manaValue, colors, cardTypes, subtypes, power,
toughness, basePower, baseToughness, abilities[]}`. Characteristics come from the layer
evaluator (`evaluate_all` over a `GameEnvironment`); `cardTypes` are upper case, `colors` are
`W U B R G` letters. `summoningSick` (identified battlefield objects only) is computed: a
creature without haste that has not been under its controller's control continuously since
their most recent turn began (`Permanent::controlled_continuously_since_start_of`, the turn
taken from the active player or the event log). Ability descriptors are `{abilityId, kind,
textSpan?, keyword?, isActivatableNow?, grantedBy?}` with `kind` the DSL kind (`SPELL`,
`ACTIVATED`, `TRIGGERED`, `STATIC`, `REPLACEMENT`, `KEYWORD`), `textSpan` the definition's own
span when present, `keyword` the keyword id, `grantedBy` the `EFF_<n>` of the layer-6 effect
that added it, `isActivatableNow` (`ACTIVATED` only) `false` for the object's controller and in
the omniscient state, absent for everyone else. No rules text. `memory` holds the remembered
choices (`{kind, value}` with `kind` `COLOR`, `CREATURE_TYPE`, `CARD_NAME`, `PLAYER`, `NUMBER`,
`MODE`, `ANCHOR`) of identifiable objects only; a choice made in secret as the permanent entered
is shown only to the player who made it and in the omniscient state; spell history and Linked
Store references are never exposed. An entry of the stack has `announcement` when the viewer may
know it (see "Domain event stream").

**Id strings**: `PLAYER_<n>`, `OBJ_<n>`, `CARD_<n>`, `EFF_<n>` with `n` the numeric id
(`fineprint_base` ids define no display form). Opaque hand slots: `HAND_<owner>_<slot>`.

**Redaction per viewer** (built on `Knowledge::project`, the projection V(S, P)):

- *Player*: the own hand in full; another player's hand as one entry per card, `{slotId,
  hidden: true}`, or `{slotId, hidden: false, cardDefId, knownBecause: "REVEALED"}` for a card
  the viewer knows; identified cards first, sorted by `cardDefId`. Slot ids are per view and are
  never engine object ids. Libraries: `{count, knownContents}` (sorted `cardDefId`s, set
  knowledge only); the viewer's own library adds `knownPositions` (index to `cardDefId`, from
  `Knowledge::position_known`). Public-zone objects carry identity unless face down and not
  identifiable (CR 708.5: the controller identifies its face-down permanents and spells).
- *Spectator*: what a player who knows nothing beyond public information sees: every hand as
  hidden slots, no library knowledge, no positions, no face-down identities, `viewerId: null`.
- The facade tracks `Knowledge` in the host (#338). A reveal grants identity to its audience.
  A look grants it to the specified player. Both use `REVEALED` because the ledger records
  who knows the identity. Bottoming after a mulligan records positions for the chooser.
  Drawing the top card advances those positions. A shuffle clears positions and retains
  known contents. Restoring a session rebuilds each player's entitlements by replay.

**Encodings.** JSON: `to_json` / `from_json`; MessagePack: `to_msgpack` / `from_msgpack`
(`rmp_serde::to_vec_named`, structs as maps keyed by member name). Keys are camelCase; enums are
UPPER_SNAKE strings; every map is ordered (`BTreeMap`), so repeated encodings of the same value
are byte-identical (R3). No floating point. MessagePack is transport only and never feeds a
hash. The decoders take untrusted input (R12): unknown members are refused, input is capped at
`MAX_VIEW_BYTES` (16 MiB), MessagePack nesting at `MAX_VIEW_DEPTH` (64), JSON nesting at
`serde_json`'s 128; trailing bytes are refused; they never panic.

### Domain event stream (#81 FP-079)

`view/events.rs` implements the SRS 15.4 event stream (REQ-NET-004) with per-viewer redaction
(REQ-NET-001, REQ-CORE-004). **Not wired into the facade yet:** `StepResult` is unchanged and no
engine path produces these events; a follow-up unit wires per-viewer events into the facade
(see `docs/DECISIONS.md` "#81 FP-079 — Facade wiring and event producers deferred").

**API** (all re-exported from `view`):

- Input, trusted and omniscient, never sent to a client: `OmniscientEvent` (`TriggerPutOnStack`,
  `TriggerRemoved`, `CostPaid`, `DesignationChanged`, `Transform`, `Merge`, `Meld`,
  `ControlChanged`, `AttachmentChanged`, `PlayerLeftGame`, `ShortcutApplied`, `EngineFault`,
  `CardsDrawn`, `LookedAtCards`, `DieRolled`, `CoinFlipped`, `VoteCast`, and `RulesTrace(RulesTraceInput)` in debug builds), with
  `Holder`, `TriggerRemovedReason`, `PlayerLeftReason`, `EventZone`, `TraceEffect`,
  `TraceLayerStep`, `TraceReplacementChoice`.
- `redact_events(&src, &events, viewer) -> Result<Vec<EngineDomainEvent>, ViewError>`: exactly
  one output event per input event, in the input order. `UnknownPlayer` for a player viewer not
  in the match (the same checks as `project_view`). Pure and deterministic; never panics; ids
  unknown to the zones count as not visible. It reads the CURRENT state of `src`: redact right
  after the call that produced the events.
- Codecs: `events_to_json`, `events_to_msgpack` (`rmp_serde::to_vec_named`), `events_from_json`,
  `events_from_msgpack`. The encoding is a plain array of event objects; the decoders are strict
  (unknown members and unknown `type` values refused), capped at `MAX_VIEW_BYTES`, MessagePack
  nesting at `MAX_VIEW_DEPTH`, no trailing bytes, and never panic.

**Wire shape.** Each event is an object with `type` the SRS name verbatim and camelCase members;
every member is always present (`null` when withheld), so the shape is the same for every viewer.
No floats; enum values are UPPER_SNAKE. `HolderView` is `{kind: "OBJECT" | "PLAYER", id}`.

| `type` | members |
|---|---|
| `TriggerPutOnStackEvent` | `controllerId`, `sourceId`, `stackObjectId`, `abilityId`, `announcement` |
| `SpellCastEvent` | `playerId`, `objectId`, `announcement` |
| `AbilityActivatedEvent` | `playerId`, `sourceId`, `stackObjectId` (`null` for a mana ability), `announcement` |
| `StackResolvedEvent` | `controllerId`, `objectId` (the entry that left the stack) |
| `TriggerRemovedEvent` | `controllerId`, `sourceId`, `abilityId`, `reason` (`INTERVENING_IF_FALSE`, `NO_LEGAL_TARGETS`) |
| `CostPaidEvent` | `playerId`, `sourceId`, `costKinds`, `objectIds`, `withheldObjectCount` |
| `DesignationChangedEvent` | `designation`, `holder`, `value` (`true`, an integer or a text) |
| `TransformEvent` | `objectId`, `faceIndex` |
| `MergeEvent` | `resultId`, `mergedIds`, `withheldCount` |
| `MeldEvent` | `resultId`, `partIds`, `withheldCount` |
| `ControlChangedEvent` | `objectId`, `fromPlayerId`, `toPlayerId` |
| `AttachmentChangedEvent` | `attachmentId`, `from`, `to` (`HolderView` or `null`) |
| `PlayerLeftGameEvent` | `playerId`, `reason` (`CONCEDED`, `TIMED_OUT`, `LOST_THE_GAME`) |
| `ShortcutAppliedEvent` | `playerId`, `iterations` |
| `EngineFaultEvent` | `kind`, `details` |
| `CardsDrawnEvent` | `playerId`, `count`, `objectIds` |
| `LookedAtCardsEvent` | `playerId`, `count`, `zone` (`LIBRARY`, `HAND`, `BATTLEFIELD`, `GRAVEYARD`, `STACK`, `EXILE`, `COMMAND`), `objectIds` |
| `DieRolledEvent` | `playerId`, `sides`, `natural`, `result` (integers; `natural` is the face, `result` includes modifiers). Not for a die with symbols |
| `CoinFlippedEvent` | `playerId`, `heads`, `won` (`null` for a flip that nobody wins or loses) |
| `VoteCastEvent` | `playerId`, `targetId` (a vote for a player or an object), `label` (a vote for a word; `yes` or `no` for a yes-or-no vote) |
| `RulesTraceEvent` (debug) | `layerOrder[{layer, effectId}]`, `dependencyLoopsResolved[[effectId]]`, `replacementTierChoices[{tier, effectId}]` |

**Redaction policy.** From the viewer's projection (`Knowledge::project` for a player, the
spectator's public-only projection for a spectator): an object is *visible* iff the projection
lists it as an object (the viewer's own hand, every graveyard, the battlefield, the stack, exile,
the command zone), and *identified* iff visible with its card. Player ids are always public.
"Withheld" means `null`, or omitted from a list and counted where a count exists.

| event | policy |
|---|---|
| TriggerPutOnStack, TriggerRemoved | controller and reason always; `sourceId` / `stackObjectId` iff visible; `abilityId` iff the source is identified |
| `announcement` of an event or of a stack entry in a view: `{abilityId, modes, targets: [{slot, target: HolderView}]}` | everybody if the source was public information when the announcement was complete, else only the players who could identify the source and the controller; otherwise `null` in an event and omitted in a view. `abilityId` is `null` for a spell; a target's `id` is `null` if the object isn't visible. Never for what a sandbox command injected or put on the stack |
| StackResolved | everything always: ids of stack entries are public |
| CostPaid | player and cost kinds always; `sourceId` iff visible; `objectIds` the visible ones in order, `withheldObjectCount` the rest |
| DesignationChanged | player holder: all shown; visible object: all shown; hidden object: `designation` and `value` null, `holder` `{OBJECT, null}` |
| Transform | `objectId` iff visible; `faceIndex` iff identified |
| Merge, Meld | `resultId` iff visible; the list holds the visible ids in order; `withheldCount` the rest |
| ControlChanged | `objectId` iff visible; both players always |
| AttachmentChanged | `attachmentId` iff visible; `null` stays `null`; a player holder shown; an object holder `{OBJECT, id iff visible}` |
| PlayerLeftGame, ShortcutApplied | everything always |
| EngineFault | `kind` always; `details` always `null` (may contain hidden information) |
| CardsDrawn | the drawing player: `count` and the visible drawn ids; everyone else: `count` only, `objectIds: []` |
| LookedAtCards | the looking player: `count`, `zone` and the visible ids; everyone else: `count` and `zone`, `objectIds: []` ("P1 looked at a card") |
| DieRolled, CoinFlipped | everything always |
| VoteCast | an open vote: `playerId`, `label`, and `targetId` iff the object is visible. A secret vote (`hidden` choice) is published after the last vote; the voter and the players that `revealTo` names see it, everyone else gets `targetId` and `label` `null` |
| RulesTrace | structure preserved; `effectId` (`EFF_<n>`) iff the effect's source is identified |

**Debug gate.** `RulesTraceEvent`, `RulesTraceInput`, `TraceLayerStepView` and
`TraceReplacementChoiceView` exist under `cfg(any(debug_assertions, feature = "rules-trace"))`:
in debug builds, and in release builds only with `--features fineprint-core/rules-trace` (default
off). A release decoder without the feature refuses `RulesTraceEvent` as an unknown `type`.

## Tests

- Unit tests sit next to the code. Independent spec tests are named
  `crates/<crate>/tests/spec_<area>_*.rs`.
- Every test names the `REQ-*` IDs it covers. Rules behaviour gets a `.pzl` scenario once the
  format exists (#51 FP-049).
- Fixtures use synthetic cards only (R5): `tests/fixtures/cards/`, scenarios in
  `tests/scenarios/` (`.pzl`), golden hashes in `tests/golden/`.

## `.pzl` scenarios

Every rules regression test, card smoke test and client behavioural test is a `.pzl` scenario
(REQ-TEST-001 item 1; #51 FP-049; conventions in `.claude/skills/pzl-test/SKILL.md`). A scenario
is one JSON object (UTF-8, extension `.pzl`; docs/DECISIONS.md "#51 FP-049 — .pzl file syntax")
holding an exact starting state, a scripted sequence of player choices and assertions. The loader
is `fineprint_core::scenario::parse_scenario`, the runner `run_scenario`, the reference host
`StateHost`.

Samples (one per assertion kind, each with a deliberately wrong twin) live in
`tests/scenarios/format/`; the loader's negative tests read malformed files from
`crates/fineprint-core/tests/data/pzl_negative/`.

### Schema

Every object rejects unknown members; names are camelCase; numbers are integers only (`i64`, or
`u64` where noted); a float anywhere is an error (R3).

| Member | Type | Notes |
|---|---|---|
| `pzlVersion` | integer | required, exactly `1` (checked first) |
| `title` | string | required, 1 to 200 characters |
| `requirements` | array of strings | required; each starts `REQ-`; may be empty only with `ruling` |
| `cr` | array of strings | required; CR rule numbers, free-form, may be empty |
| `ruling` | `{"date": "YYYY-MM-DD", "ref": string}` | optional |
| `format` | string | required, non-empty; a format id (metadata for the reference host) |
| `rulesBaseline` | string | required, non-empty (library cards use `test-baseline`) |
| `cardDatabase` | `{"version": string, "definitionHashes": {cardDefId: hash}}` | required; a hash is 64 lowercase hex characters; every card used must have an entry |
| `prngSeed` | `u64` | required |
| `players` | array of player objects | required, 1 to 8, in turn order |
| `battlefield` | array of object entries | optional (default empty) |
| `stack` | array of `{"id", "card", "owner", "controller"?}` | optional, BOTTOM FIRST (the last entry is the top) |
| `sharedExile` | array of object entries without `attachedTo` | optional; exiled objects not listed under a player |
| `turn` | `{"number": u64 >= 1, "activePlayer", "phase", "step"}` | required; `phase` is `BEGINNING`, `PRECOMBAT_MAIN`, `COMBAT`, `POSTCOMBAT_MAIN` or `ENDING`; `step` is `UNTAP`, `UPKEEP`, `DRAW`, `MAIN`, `BEGINNING_OF_COMBAT`, `DECLARE_ATTACKERS`, `DECLARE_BLOCKERS`, `FIRST_STRIKE_DAMAGE`, `COMBAT_DAMAGE`, `END_OF_COMBAT`, `END` or `CLEANUP` and must belong to the phase (`MAIN` in both main phases) |
| `priority` | player id or `null` | required |
| `script` | array of steps | optional (default empty) |
| `assertions` | array of assertions | required |

A **player** is `{"id", "life": i64, "counters"?: {kind: i64 >= 1}, "designations"?: {key: true |
false | string | i64}, "zones"?: {"library", "hand", "graveyard", "exile", "command"}}`; each
zone list is optional. The library is TOP FIRST, the graveyard BOTTOM FIRST. A designation `false`
means absent. A zone entry (a cardRef) is a cardDefId string, or `{"id", "card"}` when an
assertion or answer must name it; an unnamed entry gets the id `<player>.<zone>.<index>` (for
example `p1.library.0`).

A battlefield or shared-exile **object entry** is `{"id", "card", "owner", "controller"?,
"tapped"?, "flipped"?, "faceDown"?, "phasedOut"?, "counters"?, "designations"?, "attachedTo"?,
"timestamp"?: u64, "controlledSinceTurn"?: u64}`. `controller` defaults to the owner;
`attachedTo` names another battlefield object or a player; objects are stamped in ascending
`timestamp` (absent counts as 0), ties in declaration order; `controlledSinceTurn` (default 0)
is the turn since which the controller has controlled it continuously.

Every id (players and objects together) is declared once; every player, object and card named
anywhere must be declared.

A **script step** is `{"expect"?: {"chooser"?, "choiceType"?}, "answer": {"type": <response
name>, ...}}`. `choiceType` is an SRS 15.3 choice type (`PRIORITY_ACTION`, ...); the answer
`type` is a `ChoiceResponse` wire name (`PASS_PRIORITY`, `PLAY_LAND`, ...) with that response's
other members. Before each step the runner checks the pending choice against `expect`, then
gives the answer to the pending chooser.

**Assertions** (each has `"kind"` and an optional `"note"`; all are evaluated, in file order):

| `kind` | Members | Passes when |
|---|---|---|
| `characteristics` | `object`, `expect`: any of `power`, `toughness`, `types`, `subtypes`, `supertypes`, `colors`, `abilities`, `controller`, `manaValue` | each listed value equals the evaluated one; arrays compare as sets; colors are `W U B R G` (full names accepted); an ability key is a keyword id (`FLYING`) or, for another ability, its kind (`ACTIVATED`, `STATIC`, ...) |
| `zone` | `owner` (required for per-player zones), `zone` (`library`, `hand`, `graveyard`, `exile`, `command`, `battlefield`, `stack`, `sharedExile`), `contents` (object ids), `order` (`exact` default, `any`, or `includes`) | `exact` checks the list in setup order. `any` checks equality in any order. `includes` requires each listed object, permits other objects, and fails on an empty expectation |
| `life` | `player`, `equals` | the life total equals |
| `counters` | `target` (player or object), `counter`, `equals` | the count equals (0 = none) |
| `designation` | `target`, `key`, `equals` (value, or `null`/`false` = absent) | the designation equals |
| `events` | `mode` (`subsequence` default, or `exact`), `events`: `[{"type", "fields"?}]` | subsequence: the listed events occur in that order, not necessarily adjacent; exact: the whole stream is exactly the list. An event matches by `type` and every listed field; extra fields are ignored in both modes |
| `absent` | `what`: `event` with `event`; or `zoneMember` with `zone`, `object`, `owner` (per-player zones) | no event matches; or the object is not in the zone |
| `pendingChoice` | `chooser` (player, or `null` = none pending), `choiceType`?, `options`?, `optionsMode`? (`exact` default, or `contains`; options compare as sets) | the pending choice matches |
| `result` | `status` (`IN_PROGRESS`, `WON`, `DRAWN`), `winners`?, `losers`? (sets) | the result matches |

### Generated smoke scenarios

`fineprint_ingest::tests::smoke` exports a canonical `.pzl` pinned to the supplied definition.
`run_smoke` also executes the document through the reference scenario runner. The reserved
`fineprint-smoke-v1` format selects a two-seat trial with one named subject in the active
player's hand. Costs are prepaid. The first action plays the land or initiates the cast.
Both players pass priority on spells. The runner uses the live resolver with deterministic
target and mode selection. It checks the zone changes, final characteristics and empty stack.
A creature Aura also receives a hash-pinned synthetic creature and an attachment assertion.
The target exists only in that trial. The smoke plan selects the main face or left half
and checks explicit `functionsIn` declarations when it builds the scenario. The eight
non-castable layouts use placement checks in the battlefield or command zone, as
appropriate to the layout. Invalid placements and face sets return a diagnostic. Generated trials are excluded from behavioral verification.

`fineprint_ingest::tests::triage` maps client ruling text to possible assertion kinds. The
result contains the original text, so keep it in the client's local cache. No suggestion
becomes a test or changes a card's support status on its own.

### Limits and errors

`parse_scenario` treats the file as untrusted input (R12) and never panics. It rejects: input
over `MAX_SCENARIO_BYTES` (1 MiB) or with more than `MAX_ARRAY_ELEMENTS` (10,000) array elements
in total (`TooLarge`), nesting deeper than `MAX_DEPTH` (64, `TooDeep`), empty input, non-UTF-8
bytes and bad JSON (`Syntax`), duplicate keys (`DuplicateKey`, at the object, positioned at the second key), unknown members (`UnknownField`, at the object holding them, positioned at the key),
missing members (`MissingField`, at the object that lacks them), wrong JSON types and every float (`WrongType`), integers
outside `i64`/`u64` and out-of-range lengths and counts, including a `definitionHash` that is not
64 lowercase hex characters (`OutOfRange`), unknown enumerated names
(`UnknownTag`), undeclared players, objects and cards (`UnresolvedReference`), ids declared twice
(`Duplicate`), a `pzlVersion` other than 1 (`Unsupported`) and malformed values such as a bad
date, requirement id, empty name or a step outside its phase (`Invalid`). A leading byte-order
mark is tolerated. Each error is a `ScenarioError { path, line, column, kind, message }`: `path` is
a JSON pointer (`""` for the root), `line`/`column` are 1-based (columns count characters) and
present for syntax errors and wherever the value's position is known; `message` quotes at most 80
characters of input. `Display` is `path:line:col: message` (`?` for an unknown line or column).

### Runner and host

`run_scenario(&scenario, &mut dyn ScenarioHost)` calls `build(&setup)`, then for each step
checks `pending()` against `expect` and calls `answer(chooser, answer)`, then evaluates every
assertion against `observe()`. A host that cannot build, refuses an answer, has no pending choice
for a step or a different chooser or choice type stops the script: the report's `script_error`
names the step (a build failure is step 0 with a message starting `setup could not be built: `;
its assertions are not evaluated), and the scenario fails. `ScenarioReport::to_text()` is
deterministic (R3). `ScenarioHost` is the seam: later units give hosts more abilities.

The reference host `StateHost` (load cards with `add_card_json`) builds the exact state on
`GameState`, `Zones`, `Permanents` and `EventState`, evaluates characteristics through the layer
system and drives answers through `ChoiceSession` and the priority heartbeat with the real
state-based-action pass. A regular script operates on one heartbeat. The reserved
`LIVE` format instead uses the engine's turn driver from the specified segment
through cleanup. Use `LIVE:<preset-id>` to select the rules of a registered
format, for example `LIVE:paired-teams` with four seats, the primary
player of the active team first in its pair, and matching life and poison
values within each pair. Populate supplemental command cards through
each player's `zones.command`. Unknown preset IDs and incompatible seat
counts fail setup. Start a combat script at `DECLARE_ATTACKERS` for the declaration
prompt. For other segments, start at active player priority with an empty stack.
All answers use the fields of the session response wire form (snake case).
For example, `{"type":"INITIATE_CAST","object":"card","face_index":0,"cast_mode":"NORMAL"}`
starts a cast and `{"type":"SUBMIT_ATTACKERS","attacks":[["unit",{"player":"p2"}]]}`
declares one attacker. ID strings name the current incarnation of a setup card.
The applicable live host action, layout and effect support limits still apply.

A single leading step without `expect` may have `answer.type` equal to `SETUP`.
The host applies it before asking any questions. It takes optional object-to-value
maps `damage`, `prepared` (exiled copy ID to source permanent ID), `counterLimits` (counter kind to limit), `finalChapter`, `protectors`
(player ID), and optional lists of IDs `deathtouch`, `emptyDraw` (players),
`tokens`, `cardCopies`, `spellCopies`, `bottommost`. The optional ordered `events`
list accepts `{"attach":{"attachment":"gear","target":"unit"}}`,
`{"unattach":"gear"}`, `{"leave":"unit"}` (move to graveyard),
`{"merge":{"component":"other","onto":"unit","under":true}}` or
`{"meld":{"object":"first","partner":"second"}}`. Every removed
link produces an `UNATTACHED` observation with `attachment` and `host`.
Battle protector is observable as the `protector` designation.

Every card must be loaded and its
`definitionHash` must equal the scenario's (R11).

Observed zones are keyed `<player>/<zone>` for the per-player zones and `battlefield`, `stack`,
`sharedExile` and `command` (the whole command zone) for the rest. Observed
events are the executed game events since the build, named after the `GameEvent` variant in upper
snake case (`ZONE_CHANGE {object, from, to, cause}`, `LIFE_CHANGE {player, delta}`,
`ADD_COUNTERS {target, kind, amount}`, ...; zones and causes in upper snake case, players and
objects by scenario id), plus `PLAYER_LOST {player}`, `PRIORITY_PASSED {player, result, to?}`
(`result` is `PRIORITY_MOVED`, `TOP_RESOLVED` or `STEP_ENDS`) and `STEP_ENDS {phase, step?}`.
The observation is the omniscient test view and never reaches a client (R12).

### Command

`cargo xtask pzl [--cards <dir>] <path.pzl|dir>...` runs each `.pzl` file, or every `*.pzl` file
under a directory (recursive, sorted by path), on `StateHost` loaded with every `*.json` card under
`--cards` (default `tests/fixtures/cards` under the workspace root). It prints `PASS <file>` or
`FAIL <file>` on stdout and, for a failure, one line per problem on stderr as
`<file>:<line>:<col>: <pointer>: <message>` (`1:1` when the position is unknown). Exit codes: 0
every scenario passed (one summary line on stdout), 1 a scenario failed an assertion, hit a script
error or did not parse, 2 usage or I/O error (no path, an unreadable path, a path with no `.pzl`
file, an unreadable or invalid card library).

## Golden replays

### Command

`cargo xtask golden record [--cards <dir>] --out <dir> <seed>...` plays, for each seed, the
scripted pass-only game of `replay::golden::record_scripted_game` with every `*.json` card under
`--cards` (default `tests/fixtures/cards` under the workspace root, sorted by path) and writes
`<out>/pass_seed_<seed>.fpreplay` (creating `<out>`), printing `WROTE <file>`.
`cargo xtask golden check [--cards <dir>] [--runs <n>] <path.fpreplay|dir>...` replays each file
(or every `*.fpreplay` under a directory, recursive, sorted by path) `--runs` times (default 10) on
fresh engines and requires the recorded final state hash every time; it prints `PASS <file>` or
`FAIL <file>` on stdout, for a failure `<file>: <error>` on stderr, then a summary line. Exit
codes: 0 every file passed (or every replay was written), 1 a file failed (malformed, drift,
diverged) or a recording failed, 2 usage or I/O error (no subcommand, an unknown option, no seed
or no path, a seed that is not a `u64`, `--runs` not a positive integer, an unreadable path, a
path with no `.fpreplay` file, an unreadable or invalid card library, an unwritable `--out`).
Files are read with a size bound. No golden corpus is committed yet (#106 FP-104).

## Commands

Available now:

```
cargo build --workspace
cargo test --workspace
cargo fmt --all --check          # apply with: cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo xtask coverage                 # runs cargo llvm-cov, prints the per-crate table, checks floors
cargo xtask coverage --input <file>  # same, from `cargo llvm-cov --json --summary-only` output
cargo xtask coverage --root <dir>    # workspace root for path-to-crate mapping (default: git toplevel, else cwd; a relative dir is resolved against the current directory)
                                       # exits 1 if the report has files but none maps to a workspace crate under the root
cargo xtask guard headers            # MPL-2.0 header in every source file
cargo xtask guard card-data          # no committed card data or rules text
cargo xtask guard card-branch        # no card-name/id literal comparisons in fineprint-core
cargo xtask guard all                # the three guards, every violation reported
cargo xtask lumen-db                 # builds the Lumen showcase collection into target/lumen (see below)
cargo xtask cr fetch [--url <url>] [--force] [--cache <dir>]
                                     # download the official CR text into git-ignored cr-cache/ (uses curl)
cargo xtask cr index [--cache <dir>] [--root <dir>] [--out <file>]
                                     # parse the CR, scan citations, write docs/cr-citations.json
cargo xtask cr check [--cache <dir>] [--root <dir>] [--index <file>]
                                     # fail on a cited rule missing from the CR, not indexed, or with changed text
cargo xtask pzl [--cards <dir>] <path.pzl|dir>...
                                     # run .pzl scenarios on the reference host (see ".pzl scenarios")
cargo run --locked --release -p xtask -- demo-acceptance
                                     # golden-corpus checks every interactive decision in two 60-card matches
cargo run --locked --release -p fineprint-bot --features fineprint-core/simulation --example seed_acceptance
                                     # golden-corpus runs 10,000 complete matches on synthetic decks
cargo xtask golden record [--cards <dir>] --out <dir> <seed>...
                                     # record scripted games as .fpreplay files (see "Golden replays")
cargo xtask golden check [--cards <dir>] [--runs <n>] <path.fpreplay|dir>...
                                     # replay .fpreplay files on fresh engines; identical final hash required
cargo run --locked -p fineprint-ingest -- vocab --cr cr-cache/rules.txt
                                     # regenerate crates/fineprint-dsl/data/vocab.json (RulesVocabulary, #15 FP-014)
cargo run --locked -p fineprint-ingest -- vocab --cr cr-cache/rules.txt --check
                                     # compare the committed vocab.json with regeneration (writes nothing)
cargo run --locked -p fineprint-ingest -- fetch [--cache <dir>] [--force] [--mtgjson]
                                     # download the card and ruling bulk files (and,
                                     # with --mtgjson, MTGJSON AtomicCards) into git-ignored ingest-cache/,
                                     # at most once per 24 hours (uses curl; #87 FP-085)
cargo run --locked -p fineprint-ingest -- import [--cache <dir>] [--out <file>|-] [--mtgjson-report <file>|-] [--strict]
                                     # normalize the cached bulk files into ingest-cache/normalized/cards.json
FINEPRINT_REQUIRE_CR_CACHE=1 cargo test --locked -p fineprint-ingest --test spec_ingest_vocab
                                     # the real-CR vocabulary test; with the variable set a missing
                                     # cr-cache/rules.txt fails it (without it, the test is skipped)
cargo test --workspace --locked --features fineprint-core/full-recompute
                                     # the whole suite with the layer cache bypassed (REQ-LAYER-005)
rm -rf target/differential && \
FINEPRINT_DIFF_DIR="$PWD/target/differential/cached" cargo test --workspace --locked --test spec_layers_cache_diff --test spec_layers_cache_diff_state && \
FINEPRINT_DIFF_DIR="$PWD/target/differential/full" cargo test --workspace --locked --features fineprint-core/full-recompute --test spec_layers_cache_diff --test spec_layers_cache_diff_state && \
diff -r target/differential/cached target/differential/full
                                     # layer-result digests (*.digest) and GameState state hashes (*.statehash) of the differential scenarios, both modes; must be identical
cargo bench --locked -p fineprint-core --bench layers_recompute -- --noplot
                                     # 200-permanent layer recompute benchmark (criterion; REQ-NFR-009)
cargo llvm-cov --workspace --all-targets --no-default-ignore-filename-regex --ignore-filename-regex '(/\.cargo/(registry|git)/|/\.rustup/|/rustc/)' --json --summary-only   # needs: rustup component add llvm-tools;
                                                   # cargo install cargo-llvm-cov --locked --version 0.9.1
```

`cargo xtask lumen-db` builds the Lumen showcase collection from `clients/lumen/cards` into
`target/lumen/lumen.fpdb` and `lumen.json`, and validates every deck list of every format.
`--games <n> [<format>]` also plays n seeded bot games per table; use a release build for it.
`npm run data` in `clients/lumen` runs it and copies both files to the git-ignored `public/data`.
Card files follow the `tests/fixtures/cards` conventions with `lumen.` ids. After editing one, update
its `definitionHash` (SHA-256 of the canonical JSON without that member); the loader rejects a stale
hash. Names, rules text and art slugs are in `labels.json`.

`cargo xtask cr` (REQ-DOC-001, REQ-NFR-007; details in `xtask/src/cr/mod.rs` and its
submodules): the rules body is the text between the last `1. Game Concepts` line and the last
`Glossary` line; a rule's text is its first line plus following non-blank lines up to a blank line
or the next rule (examples included); a section heading's text is the heading line. Normalization
`sha256-normalized-v1`: strip the BOM, replace every run of Unicode whitespace (CR and LF
included) with one ASCII space, trim; nothing else changes. The hash is the lowercase hex SHA-256
of the normalized text. Citations come from `docs/SRS.md` (`CR` lists and bare dotted rule
numbers) and from `CR ...` lists in comments of tracked `.rs .cs .c .cpp .h .ts .js .py .toml .yml
.yaml` files, except `xtask/src/cr/` (its own fixtures). `check` compares citation sets and hashes,
never line numbers.

Environment: none needed. `RUSTFLAGS="-D warnings"` is optional; `CARGO_TERM_COLOR=never` for
logs. xtask is run as `cargo xtask <command>` (alias in `.cargo/config.toml`);
`cargo run -p xtask -- <command>` is equivalent. xtask uses the standard library only (apart from `pzl` and `golden`) and takes
its file list from `git ls-files`, so new files must be `git add`ed to be checked (`pzl` is
the exception, as is `golden`: they link `fineprint-core` and read the paths they are given). Exit codes: 0
success (one summary line on stdout), 1 violations (`path:line: message` per line on stderr),
2 usage or input error.

`fineprint-ingest vocab --cr <rules.txt> [--out <file>|-] [--check]` (#15 FP-014; details in
`crates/fineprint-ingest/src/vocab/mod.rs`): generates the `RulesVocabulary` from the cached CR
text. `--out` defaults to `crates/fineprint-dsl/data/vocab.json` relative to the current directory
(run it from the repository root); `--out -` writes the JSON to stdout and the summary line to
stderr. A file is written atomically (a temporary file next to it, then a rename). `--cr` and
`--out` never take one of the options as their value (`--out --check` is a usage error; write
`./--check` for such a file). `--check` writes nothing and compares bytes with the `--out` file;
a mismatch names the first differing top-level member (never a value from the file) and says to
rerun the same command without `--check`. A missing default `vocab.json` must be restored from
git (`git checkout -- crates/fineprint-dsl/data/vocab.json`): `fineprint-dsl` embeds it, so
nothing builds without it. Exit codes as for xtask: 0 success, 1 violations (check
mismatch, missing committed file, keyword id collision), 2 usage or input error (unreadable or
unparseable CR text, a missing required rule). Output is byte-identical for the same CR bytes
whatever the line endings or BOM.

`fineprint-ingest fetch [--cache <dir>] [--force] [--mtgjson]` (#87 FP-085; details in
`crates/fineprint-ingest/src/import/mod.rs`): makes at most one request to the Scryfall
`bulk-data` metadata endpoint per run (none when every needed file is fresh) and downloads the
`oracle_cards` and `rulings` entries' `download_uri` (accepted only as `https://` on
`scryfall.com`, `*.scryfall.com` or `*.scryfall.io`, never the API host `api.scryfall.com`, and
without curl glob characters `[ ] { }`); it never requests a per-card endpoint.
`--mtgjson` also downloads MTGJSON `AtomicCards.json`; without it MTGJSON is never contacted. A file
fetched less than 24 hours ago is skipped unless `--force`. The cache (default `ingest-cache/`
relative to the current directory, git-ignored) holds `scryfall/oracle-cards.json`,
`scryfall/rulings.json`, `mtgjson/AtomicCards.json` and a `source.json` per group
(`sourceUrl`, `updatedAt`, `sha256`, `byteCount`, `fetchedAtEpochSeconds` per file). Concurrent
runs on one cache serialize on an exclusive lock of `<group>/.lock` (the lock file is left in
place). Downloads go to a per-run part file `{file}.{pid}.part` that is validated; a failed or
invalid download leaves the cache unchanged. The commit then writes `source.json` without the
entries of the files being replaced, renames the part files into place, and writes the full new
`source.json` (each write atomic), so after any failure a file is either absent from the metadata
(refetched next run) or consistent with it. It needs `curl` on the `PATH`; every response (the
1 MiB metadata and each bulk file, at most the per-file cap) is streamed through the program and
cut off, the curl process killed, as soon as the cap is exceeded, so the cap does not depend on the
curl or libcurl version (`--max-filesize` stays as a second line of defence; a curl older than
8.4.0 or an unparseable version only prints a warning). curl runs with `--disable` (no `~/.curlrc`) and `--globoff`, HTTPS only, and
follows no redirect (proxy and CA settings come from the environment, as for `cargo xtask cr
fetch`). Exit codes: 0 success, 2 usage, input or network error.

`fineprint-ingest import [--cache <dir>] [--out <file>|-] [--mtgjson-report <file>|-] [--strict]`
(#87 FP-085): reads the cached bulk files and writes version 2 normalized records, keyed and sorted by
`cardDefId`, with the sources' `updatedAt` and sha256, the rulings, the rejected objects and the
warnings, to `<cache>/normalized/cards.json` (or `--out`; `-` is stdout, the summary line then goes
to stderr). Mana value, colors and color identity are recomputed with integers; the float `cmc` only
flags a mismatch. `--mtgjson-report` writes the MTGJSON cross-validation report (needs
`fetch --mtgjson`). `--out` and `--mtgjson-report` must not name the same file (exit 2, nothing written); a
report destination that only aliases the records file on the file system (for example a name that
differs in case on a case-insensitive volume) is also rejected, after the records are written: exit
2, no report written, the records file intact. A missing bulk card file is exit 2 (run `fetch`); rejected records and
diagnostics are reported and exit 0, or 1 with `--strict`. Output is byte-identical for the same
cache. Card data stays in the git-ignored cache or the explicit `--out`/`--mtgjson-report` path.

The offline database builder uses the same cache. Run it on data you supply.

```sh
cargo run --locked -p fineprint-ingest -- build --cache ingest-cache --out ingest-cache/local.fpdb --report ingest-cache/local-report.json
```

Use `--overrides <dir>` for client definitions and tests and `--previous <file.fpdb>`
to detect changes against an unsigned database. Use `--readings <file.json>` for lines that the
grammar doesn't read: `{"version":1,"lines":[{"sourceId","face","ability","textHash","words"}]}`,
with `abilities` (an array of ability nodes whose ids start with `@`) in place of `words` where no
words do. `textHash` is the SHA-256 of the normalized printed line, so a reading stops counting when
the line changes. The grammar always goes first, and a build without the file works. Nodes that
aren't in the definition language are listed under `readingProblems` in the printed summary. A card
whose readings fail its generated trial is listed there too, and is built without them. A
readings file is card data: keep it out of this repository. The `define-cards` skill
(`.claude/skills/define-cards/SKILL.md`) writes one with agents; its engine side is
`cargo run --release -p fineprint-ingest --example card_definitions`. The command emits a deterministic
unsigned database. The optional local report includes source dates and checksums,
generated smoke results, rulings triage, per-definition issues, format and set breakdowns, ranked parser residue and partial
card gaps. It contains client data and must not be published as aggregate CI output.

### Card updates

Players with an older database don't need the whole new one. An update file (REQ-ING-017) holds only the
definitions that changed. Name every older database that players may still have:

```sh
cargo run --release -p fineprint-ingest -- update --new <new.fpdb> --old <old.fpdb> --old <older.fpdb> --out <cards.fpup>
```

Both Lumen clients take the file under *Settings > Collection > Card update*. An update is card data like
the database itself, so it never goes into this repository.

After a change to the definition language, a card whose definition the engine no longer reads is set aside
alone, and the rest of an older database keeps working (REQ-ING-014). Make an update for those cards.

For signatures use `fineprint_ingest::artifact::encode_signed` with a client signing
callback over the SHA-256 payload digest. A consuming host must use the signed
decoder with its trusted verification key when signatures are required. No private
key enters the database. Signed or unsigned, loading still validates definitions
and reproduces behavioral evidence.

Fine Print never hosts or distributes databases. Clients who redistribute their
databases must follow all applicable source terms, permissions and notice requirements.

`crates/fineprint-core/build.rs` computes a fingerprint of the sources of `fineprint-base`,
`fineprint-dsl` and `fineprint-core`. An import receipt (REQ-ING-014) counts only for the engine
with that fingerprint, so any change to those sources leads to one full import. Nothing has to be
counted up by hand.

CI format, lint and test on Linux, Windows and macOS is available now; see "CI" below.

Lands later:

- `cargo run -p xtask -- check-paths`: not delivered by #4 FP-003 (its guards are the three
  above); a path check lands only if a later issue asks for it.
- Replay and golden-hash verification: the replay format, the recorder, drift detection and
  `cargo xtask golden` landed with #83 FP-081; the golden corpus and its CI jobs land with
  #106 FP-104.
- Fuzzer: lands with #119 FP-117.
- `dotnet test` for FinePrint.Core: lands with #103 FP-101.
- `wasm-pack test` / wasm-bindgen + npm: lands with #104 FP-102.
- Parser-coverage measurement from the CI cache: lands with #101 FP-099.

## C ABI (#102 FP-100)

Build with `cargo build --locked -p fineprint-ffi`. The shared library is
`libfineprint_ffi.so`, `libfineprint_ffi.dylib` or `fineprint_ffi.dll`.
The same build produces a static library. C11 and C++ callers include
`include/fineprint.h`. Keep all calls on a given engine serialized.

```c
#include "fineprint.h"
#include <stdio.h>

int main(void) {
    FpEngine *engine = fp_engine_new();
    if (!engine) return 1;
    const uint8_t args[] = "[]";
    FpResult result = fp_get_engine_info(engine, FP_JSON, args, sizeof(args) - 1);
    fwrite(result.data, 1, result.len, result.code == FP_OK ? stdout : stderr);
    fp_buffer_free(result.data, result.len);
    fp_engine_free(engine);
    return result.code != FP_OK;
}
```

The named functions and `fp_call` take a positional array, encoded as UTF-8 JSON
(`FP_JSON`) or MessagePack (`FP_MSGPACK`). Method names in `fp_call` use the spelling in
SRS §13.2. For example, `fp_get_player_view` takes `[sessionId, playerId]` or
`[sessionId, "SPECTATOR"]` with a numeric session ID. Preserve full unsigned 64-bit
integers for seeds and IDs. Session IDs belong to their originating engine. Use the
trusted host API only on the host, delivering redacted views and the chooser's own
requests to individual clients. An engine method rejected by the host returns
`FP_ENGINE_ERROR` and its diagnostic, including any unsupported-operation reason.

Input pointers remain owned by the caller and are borrowed for the call only.
Each result contains exactly `len` bytes with no trailing terminator. Success
returns the requested encoding. Error messages are always UTF-8. Free each result
once, even on errors, with `fp_buffer_free(result.data, result.len)`. The same
function frees the optional input storage returned by `fp_buffer_alloc`.
`fp_engine_free` drops all sessions and leaves outstanding buffers valid. After
`FP_INTERNAL`, discard the engine. A call accepts up to 256 MiB of input.
Use `fp_import` for raw database, saved-state or replay bytes, and `fp_export`
for a raw saved state or replay. These avoid large arrays of integer byte values.

Regenerate the header from the repository root with cbindgen 0.29.4. The C
transcript runner takes a file generated from the Rust engine and compares every
step of a synthetic game. On Linux, run the following after building the library.

```sh
cargo install --locked --version 0.29.4 cbindgen
cbindgen --config crates/fineprint-ffi/cbindgen.toml --crate fineprint-ffi --output include/fineprint.h
git diff --exit-code -- include/fineprint.h
cargo run --locked -p fineprint-ffi --example ffi_vectors -- target/debug/ffi-vectors.tsv
cc -std=c11 -Wall -Wextra -Wpedantic -Werror -fsanitize=address -fno-omit-frame-pointer \
  -Iinclude crates/fineprint-ffi/tests/abi.c -Ltarget/debug -lfineprint_ffi \
  -Wl,-rpath,"$PWD/target/debug" -o target/debug/ffi-caller
target/debug/ffi-caller target/debug/ffi-vectors.tsv
```

The engine moves whole matches through its stack frames, and an unoptimised build keeps every copy:
`forkMatch` then needs more than 1 MiB, which is the whole main thread on Windows. The generator
therefore runs on a thread of 16 MiB, the stack that the C caller is linked with on Windows. Give a debug build of a native host at least 4 MiB. CI
runs the generator on Linux with a main thread of 1 MiB (`ulimit -s 1024`).

## CI

The workflow is `.github/workflows/ci.yml` (owned by #3 FP-002). It runs on every
`pull_request`, on pushes to `main`, nightly on `main` (schedule) and on `workflow_dispatch` (a
push to a pull-request branch is already covered by its `pull_request` run). On a pull request a
newer push cancels the superseded run; runs on `main` are never cancelled (one concurrency group
per commit), because they are the cross-platform gate.

**Tiers** (docs/DECISIONS.md "CI — PR load" and "CI — PR tiers"). The first job, `changes`,
classifies a pull request with three outputs:

- `code`: anything besides documentation (Markdown files other than `docs/SRS.md`, which the
  xtask `cr` tests read, and `.claude/**`). When false, every job except `guards` and
  `req-coverage` reports success under its name with its steps skipped.
- `full`: Windows and macOS tests. True when the PR carries the `ci:full` label (read through the
  API when the job starts, so a re-run sees a label added later) or changes `rust-toolchain.toml`,
  `Cargo.lock`, any `Cargo.toml`, `.cargo/**` or `ci.yml`. When false, `test (windows-latest)` and
  `test (macos-latest)` report success with their steps skipped and a notice.
- `differential`: true when the PR changes `crates/fineprint-base/**`, `crates/fineprint-dsl/**`,
  `crates/fineprint-core/**` (Markdown excepted), `tests/**`, or the build files listed under
  `full`. When false, `differential (ubuntu-latest)` reports success with its steps skipped.

Pushes to `main`, the nightly run and `workflow_dispatch` set all three to true and run
everything. Job `main-status` (runs on `main` only, permissions `contents: read` and
`issues: write`) gives each such run one of three verdicts from the other jobs' results, using
`python3 scripts/main_ci.py verdict`:

- **Broken:** a job ended `failure`. It opens an issue labelled `ci:main-broken`, or comments on
  the open one. A `golden` failure does not count when none of `golden-corpus`, `golden-native`
  and `wasm` failed and at least one did not succeed.
- **Passed:** every job ended `success`. It comments on the open issue and closes it.
- **Incomplete:** anything else (`abandoned`, `cancelled`, `skipped`, ...). It prints a notice and
  leaves the issue as it is.

**Automatic re-run.** Workflow `.github/workflows/rerun-main.yml` starts when a CI run on `main`
completes and failed. `python3 scripts/main_ci.py rerun` re-runs its failed jobs only when jobs that
got no runner are the sole cause, judged by the same verdict function. It waits 30 minutes first,
stops at 3 attempts per run, and skips a run that is no longer the newest on `main`. In every other
or unclear case it prints a notice and does nothing. Its job runs from the default branch, so a
change to it takes effect only after merge (docs/DECISIONS.md "#378 — main-status verdicts and
runner shortages").

`work-issue` §1 step 0 works that issue before any plan issue. Gate PRs and platform-specific
changes carry `ci:full` (`work-issue` §5).

The toolchain comes from `rust-toolchain.toml` (no version is repeated in the workflow). Cargo
caches are keyed on OS, toolchain, job and `Cargo.lock`, with a fallback to the same OS, toolchain
and job; every run restores them, but only runs that are not pull requests save them
(`actions/cache/restore` and `actions/cache/save`: a pull request's cache is visible only to that
pull request). Jobs `test` (on all three platforms) and `differential` cache only the cargo
registry and git db and build `target/` from scratch; the other jobs that cache cargo still cache
`target/` as well (docs/DECISIONS.md "#414 — A faster test job" and "#430 — A faster differential
job"). The workflow sets `CARGO_INCREMENTAL=0` and `CARGO_PROFILE_DEV_DEBUG=line-tables-only`
(smaller `target/`, faster links; panics keep file and line); jobs `test` and `differential` set
`CARGO_PROFILE_DEV_DEBUG=0` (panic messages still keep file and line, backtraces do not). Line
endings are checked out as committed (`core.autocrlf false`) so all three systems see the same
bytes.

| Job name | Command |
|---|---|
| `changes` | `git diff --no-renames --name-only` between the pull request's base and head, and the PR's labels; outputs `code`, `full` and `differential` (all `true` when not a pull request) |
| `fmt (ubuntu-latest)` | `cargo fmt --all --check` |
| `clippy (ubuntu-latest)` | `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| `test (ubuntu-latest)` | The suite under coverage: `cargo llvm-cov --workspace --locked --all-targets --no-default-ignore-filename-regex --ignore-filename-regex '(/\.cargo/(registry\|git)/\|/\.rustup/\|/rustc/)' --json --summary-only --output-path target/llvm-cov-summary.json`, then `cargo test --workspace --locked --doc` (`--all-targets` runs no doctests), then `cargo xtask coverage --input target/llvm-cov-summary.json` (cargo-llvm-cov 0.9.1, `llvm-tools` added in the job). The coverage step builds with `CARGO_PROFILE_DEV_OPT_LEVEL=1` (debug assertions and overflow checks stay on; setting both this and `CARGO_PROFILE_DEV_DEBUG=0` locally reproduces the CI build); the doc tests and the floor check do not. `differential` runs the whole suite on Linux at opt-level 1 as well. This replaced the separate `coverage (ubuntu-latest)` job, which ran the same suite a second time |
| `test (windows-latest)` | `cargo test --workspace --locked` with `CARGO_PROFILE_DEV_OPT_LEVEL=1` (debug assertions and overflow checks stay on); on a pull request only when `full` (above) |
| `test (macos-latest)` | `cargo test --workspace --locked` with `CARGO_PROFILE_DEV_OPT_LEVEL=1` (debug assertions and overflow checks stay on); on a pull request only when `full` (above) |
| `guards` | `cargo xtask guard all` |
| `pzl (ubuntu-latest)` | `cargo xtask pzl tests/scenarios` (the sample scenarios; #51 FP-049). Skips its steps on documentation-only pull requests like `test`. NOT a required status check yet |
| `differential (ubuntu-latest)` | `cargo test --workspace --locked --features fineprint-core/full-recompute`, then `spec_layers_cache_diff` (layer-result `*.digest` files) and `spec_layers_cache_diff_state` (`GameState::state_hash` `*.statehash` files) in both modes (`cargo test --workspace --locked --test spec_layers_cache_diff --test spec_layers_cache_diff_state`, without and then with `--features fineprint-core/full-recompute`) with an absolute `FINEPRINT_DIFF_DIR` (`target/differential/cached` and `target/differential/full`), then a step that fails unless both directories hold the same files with identical bytes and at least 7 `*.statehash` files (REQ-LAYER-005; the cached-mode suite is the `test` job). The whole job builds with `CARGO_PROFILE_DEV_OPT_LEVEL=1` and `CARGO_PROFILE_DEV_DEBUG=0` (debug assertions and overflow checks stay on). On a pull request, only when `differential` (above) |
| `bench (ubuntu-latest)` | `cargo bench --locked -p fineprint-core --bench layers_recompute -- --noplot`; Criterion writes to `$RUNNER_TEMP/criterion` (`CRITERION_HOME`, outside the cached `target`, so no earlier result is published); the summary step fails unless all four groups have results, writes their median table to the job summary, and that directory is uploaded as an artifact (actions/upload-artifact v4.6.2) for the trend (REQ-NFR-009). NOT a required status check |
| `c-abi` | Regenerate the header and run the C transcript with AddressSanitizer on Linux, plus native C runs on Windows and macOS for code changes |
| `dotnet` | `dotnet test` of the .NET binding on Linux, Windows and macOS with `coverlet.collector`, then `scripts/dotnet_coverage.py`: at least 75% of the lines of `FinePrint.Core`. A missing report or one without a hit fails as lost data. NOT a required status check |
| `req-coverage` | `python3 -m unittest discover -s scripts/tests -v` runs the scanner regression suite and the `main-status` and `rerun-main` tests before `python3 scripts/req_coverage.py` (whole plan, `GH_TOKEN` from `github.token`, permissions `contents: read`, `issues: read`) |
| `main-status` | `main` only (skipped on pull requests): opens or comments on the `ci:main-broken` issue when broken, closes it only when every job succeeded, and leaves it alone when incomplete (permissions `contents: read`, `issues: write`). NOT a required status check |
| `rerun-main` (workflow `.github/workflows/rerun-main.yml`) | `python3 scripts/main_ci.py rerun` after a failed CI run on `main` (permissions `actions: write`, `contents: read`). NOT a required status check |
| `lumen …` (workflow `.github/workflows/lumen.yml`) | The Lumen client: type check and build, the browser suite in Chromium, Firefox and WebKit, and a debug build of the desktop shell on Linux, Windows and macOS (REQ-NFR-003). Runs on pushes to `main` that change `clients/lumen/**`, the browser binding, `xtask/src/lumen_db.rs` or an engine or card crate it is built from. NOT a required status check |
| `lumen godot …` (workflow `.github/workflows/lumen-godot.yml`) | The native Lumen client: its extension and headless tests on Linux, and the exported app on Linux, Windows and macOS, each started for a short match between computer players (REQ-NFR-003). Only Linux draws it. Runs on pushes to `main` that change `clients/lumen-godot/**`, the shared card content or an engine or card crate it is built from. NOT a required status check |
| `cr` (workflow `.github/workflows/cr.yml`) | `cargo xtask cr fetch` (pull requests; `--force` on the weekly schedule and `workflow_dispatch`), then `cargo xtask cr check`, then `cargo run --locked -p fineprint-ingest -- vocab --cr cr-cache/rules.txt --check` (runs even if the citation check failed), then `cargo test --locked -p fineprint-ingest --test spec_ingest_vocab` with `FINEPRINT_REQUIRE_CR_CACHE=1` (step `env:`; the real-CR test fails instead of skipping when `cr-cache/rules.txt` is missing; also runs even if an earlier check failed), then `cargo test --locked -p fineprint-core --lib keywords::` and the `spec_keywords_*` tests of `fineprint-core` (FP-074; the keyword macro tests) with the same `FINEPRINT_REQUIRE_CR_CACHE=1` step `env:` (their rule-exists checks skip without the cache in the CI test jobs and fail here; also runs even if an earlier check failed); `cr-cache/` cached with actions/cache. Runs on pull requests touching `docs/SRS.md`, `docs/cr-citations.json`, `xtask/src/cr/**`, `crates/fineprint-dsl/data/vocab.json`, `crates/fineprint-dsl/src/vocab/**`, `crates/fineprint-ingest/src/vocab/**`, `**/*.rs` or the workflow, and weekly (Monday). NOT a required status check (it depends on the network) |

`fmt` and `clippy` run on Linux only: formatting and lints do not depend on the OS, and `test`
builds and runs the whole workspace on all three systems (REQ-NFR-003). Ruleset "main" requires
eight contexts on `main` (REQ-NFR-011; checked 2026-12-09): `fmt (ubuntu-latest)`,
`clippy (ubuntu-latest)`, `test (ubuntu-latest|windows-latest|macos-latest)`, `guards`,
`req-coverage` and `differential (ubuntu-latest)`. Coverage floors are enforced by the required
`test (ubuntu-latest)`. Not required: `pzl`, `bench`, `golden`, `cr` (path-filtered, needs the
network) and `main-status` (skipped on pull requests). Do not rename a required job without updating the
ruleset. Binding and
browser jobs are added by later issues (#6, #104).

## Coverage floors (REQ-NFR-008)

Line coverage by `cargo-llvm-cov`: at least 90% for the rules core (state model, zones, objects
and layouts, events, layers, turn structure, casting, SBAs, DSL runtime, API and redaction); at
least 75% for everything else (bindings, `fineprint-ingest`, CLI and tooling). Each new public
function has at least one test. `cargo xtask coverage` enforces these per crate; the table lives
in `xtask/src/coverage.rs` (`FLOORS`) and is mirrored here.

What is measured: every workspace crate's `src/`, `tests/`, `examples/` and `benches/` files
(`--all-targets` with cargo-llvm-cov's default filename filter turned off). Excluded: registry and
git dependency sources (`/.cargo/registry/`, `/.cargo/git/`), the rustup toolchain (`/.rustup/`)
and std sources (`/rustc/`). Files outside the workspace crates (for example `spikes/bindings`) are
not attributed to any crate. `xtask coverage` runs the same flags as the CI job
(`llvm_cov_args` in `xtask/src/coverage.rs`).

| Crate | Floor |
|---|---|
| `fineprint-base` | 90% |
| `fineprint-dsl` | 90% |
| `fineprint-core` | 90% |
| `fineprint-ingest` | 75% |
| `fineprint-ffi` | 75% |
| `fineprint-bindings` | 75% |
| `fineprint-wasm` | 75% |
| `fineprint-bot` | 75% |
| `fineprint-cli` | 75% |
| `lumen-decklist` | 75% |
| `xtask` | 75% |
| `fineprint-spike-libs` | 75% |

- Percent per crate is the sum of covered lines over the sum of measured lines of all that
  crate's files (not an average of per-file percentages), judged with integer arithmetic:
  `covered * 100 >= floor * lines`. Files outside the workspace (registry sources) are ignored.
- A crate with zero measured lines, or absent from the JSON, prints `n/a` and passes (the
  stub crates have no code yet); the row is still printed.
- A workspace crate found in the JSON but missing from the table fails the check: add it to
  `FLOORS` in `xtask/src/coverage.rs` and to the table above in the same change; a new crate
  directory outside `crates/<dir>`, `clients/cli`, `clients/decklist`, `xtask` and `spikes/libs` also needs an arm in
  `crate_of_rooted`. `spikes/libs/**` (`src`, `examples`, `tests`) is measured as
  `fineprint-spike-libs` with no exemption.
- CI installs `llvm-tools` and `cargo-llvm-cov` itself (not in `rust-toolchain.toml`).

### Performance comparison (REQ-LAYER-005, REQ-NFR-009)

The **Performance trend** check publishes a Markdown table in the Actions summary for rules PRs.
It compares the head with the nearest reachable `phase-<NN>-green` baseline. Each phase tag
stores its medians as a `trend-<commit>` artifact for 90 days. An expired artifact is recovered
by measuring the tagged commit in a separate worktree. The first phase with this harness
establishes the baseline. Missing or malformed measurements fail the job.

Use the `review-base/*` review PR, a `gate/*` branch or the `review:gate` label for the
phase gate. For a late gate, run **Performance trend** manually on the candidate branch with
`gate` selected before tagging. A regression over 10% in any metric fails a gate, including a
decrease in throughput or an increase in latency. Other PRs show the comparison for diagnosis.

To reproduce locally, run from the repository root with an empty Criterion output directory.

```sh
export CRITERION_HOME="$(mktemp -d)"
cargo bench --locked -p fineprint-core --bench layers_recompute -- recompute_200 --noplot
cargo run --release --locked -p xtask -- bench "$CRITERION_HOME" medians.json
# To compare with a previously saved baseline, append its path and optionally --gate.
```

Both fixed boards apply the same effect mix to 200 permanents. The evaluator visits candidate
objects at each applicable layer and tests dependencies between effects. More applicable
selectors and dependent effects can increase cost even at a fixed board size. Criterion
reports median elapsed time per full evaluation. The four-player Leader target
is **≤2 ms** on the standard GitHub-hosted `ubuntu-latest` runner. This target is informational.

For `full_recompute_200`, the harness opens a four-seat Leader session with
synthetic 100-card decks and checks that each seat has a leader in the command zone.
It places those four leaders on the synthetic benchmark board alongside 49 other
permanents per seat. Only the full layer pass and result disposal are timed. With the
local Linux release build, five runs of 101 evaluations yielded a median of run medians
of 1.72 ms (range 1.58–2.27 ms). The hosted Criterion run is the reference measurement.

For the original synthetic boards, hosted job 152221993539 measured 8.60 ms for each board before the
dependency optimization. For a local comparison on a shared Linux x86-64 AMD EPYC 9V74,
an isolated release build of the layer modules ran the benchmark's board and effects
through `evaluate_all` (Rust 1.97, optimization level 3). The median of three run medians,
61 evaluations per run, fell from 12.14 to 1.71 ms for two players and from 11.78 to
1.57 ms for four players. Both complete evaluated boards matched the originals in every
run. These timings include dropping the results. Use the hosted Criterion job to assess
the reference target.

The main cost was copying complete objects, including abilities, for each dependency
trial. For fixed grants, ability removal, and P/T adjustments, the evaluator now checks
selector and generator changes with reversible writes. Other operations and loops keep
the full trial comparison. The evaluator discards trial results after each actual step.

The throughput workload uses the same two synthetic decks and seeded demo policy as the
clients. It registers the database before timing and repeats a complete seed-1 game five
times, including match creation. The heartbeat rate counts distinct priority requests
per second including the work between decisions. Consecutive retries count once.
The bot rate counts games completed per second. Both use the median of the five rates.

Illustrative local measurements from the shared Linux development machine under concurrent
build load used the optimized simulation engine at `55db005` with the two board generators
from this change. The local layer probe timed eleven individual calls per board.
Use the hosted table for phase comparisons.

| Measurement | Local median |
|---|---:|
| Two players, 200 permanents | 98.22 ms |
| Four players, 200 permanents | 107.53 ms |
| Priority decisions per second | 39.57 |
| Bot games per second | 0.143 |


## Repository guards (REQ-NFR-012, REQ-NFR-004, REQ-ARCH-001, REQ-DSL-013)

`cargo xtask guard` runs over `git ls-files` (tracked and staged files).

- `headers`: every `.rs .cs .c .cpp .h .ts .js .py .gd .gdshader .gdshaderinc` file has the
  MPL-2.0 header sentence within its first 20 lines (after an optional `#!` line); comment markers (`//`, `///`, `//!`, `#`,
  `/*`, `*`, `<!--`) are stripped and whitespace collapsed before a case-sensitive containment
  check. Skipped: paths under `target/`, `node_modules/`, `dist/`. Generated files need the
  header too.
- `card-data`: file-name checks apply everywhere, including `docs/` and `.github/ISSUE_TEMPLATE`;
  content checks are skipped under those two. Rejected: `*.fpdb`, `*.fpup`,
  `*.cr.txt`; file names `scryfall-*.json`, `oracle-cards-*.json`, `default-cards-*.json`,
  `all-cards-*.json`, `unique-artwork-*.json`, `rulings-*.json`, `AtomicCards*.json`,
  `AllPrintings*.json`, `AllIdentifiers*.json` (case-insensitive); `.json` files with a
  `rules_text`, `rulesText`, `oracle_text` or `oracleText` key; any text file with five or more lines that start with a
  rules-number shape followed by prose. Content is scanned for UTF-8 files under 5 MiB; a file of
  5 MiB or more outside the exempt directories is reported as an incomplete scan (a violation).
- `card-branch`: `.rs` files under `crates/fineprint-core/` must not compare `card_def_id`,
  `cardDefId`, `card_name`, `name`, `def_id`, `definition_id`, `source_id` or `sourceId` (including `.name()` and
  `.card_def_id()`) with a string literal: `x == "..."`, `"..." != x`, `matches!(x, "...")`,
  `match x { "..." => .. }`, `x.eq("...")`, `x.eq_ignore_ascii_case("...")`. Comments are
  ignored. Allowlist: files under `crates/fineprint-core/src/support/`, and a line ending in
  `// guard-allow: card-branch (<reason>)` with a non-empty reason. The full list of what the
  scan does not catch is in the doc comment of `xtask/src/guard.rs`.

## Cache and fixture paths

- `ingest-cache/`: git-ignored bulk-data cache; never committed or published.
- `cr-cache/`: git-ignored fetched rules text (`rules.txt` plus `source.json` with the source
  URL, effective date, SHA-256 and byte count, written by `cargo xtask cr fetch`); rules text is
  never committed, only the citation index `docs/cr-citations.json` (#7 FP-006) is.
- Committed synthetic data: `tests/fixtures/cards/`, `tests/scenarios/`, `tests/golden/`.
- Already git-ignored: `target/`, `*.fpdb`, `*.cr.txt`, `*.wasm`, bulk-data json
  (`scryfall-*.json`, `oracle-cards-*.json`, `rulings-*.json`, `AtomicCards*.json`), `dist/`,
  `node_modules/`, `.env`, `*.log`.

## Owned paths and shared files

Each issue lists its owned paths (R1); change nothing outside them. Shared append-only files
(`docs/DECISIONS.md`, `docs/HUMAN_QUEUE.md`) take appended entries only. Contract changes after
the owning unit merges go through `contracts/CHANGE_REQUESTS.md` (R2). Blast radius levels
(local, module, very-high) are defined in PROCESS.md P3.

## Contracts (PROCESS P3) and owners

| Contract | Owner |
|---|---|
| Workspace, toolchain, lint config | FP-001 (#2) |
| CI | FP-002 (#3) |
| Coverage gates and repository guards (xtask) | FP-003 (#4) |
| Dependency spike | FP-004 (#5) |
| Binding spike | FP-005 (#6) |
| CR citation index | FP-006 (#7) |
| Public engine API (`IRulesEngine`, SRS 13.2) | FP-077 (#79) Rust facade |
| Bindings | FP-100 (#102) C ABI; FP-101 (#103) .NET; FP-102 (#104) WASM |
| Card DSL schema and `dslVersion` (SRS 14) | FP-010 (#11), FP-011 (#12), FP-012 (#13), FP-013 (#14) |
| State model | FP-017 (#18) |
| Canonical state hash (Merkle framework) | FP-009 (#10) |
| Replay format `*.fpreplay` and header | FP-081 (#83) |
| Card database artifact `*.fpdb` | FP-098 (#100) |
| `RulesVocabulary` artifact (see below) | FP-014 (#15) |
| Override submission format and card support report | FP-084 (#86) |
| Synthetic test-card library | FP-016 (#17) |
| `.pzl` scenario format | FP-049 (#51) |
| Wire protocol (wire schema) | FP-078 (#80) |
| `PendingChoiceRequest` taxonomy (choice protocol) | FP-027 (#28) |
| Native-effect registry IDs (`id@version`) | FP-062 (#64) |
| PRNG algorithm and seed derivation | FP-008 (#9) |

**Data versions** (CR-082). Use DSL 2.0 definitions with the version 2 vocabulary,
card database, normalized records and cross-validation reports. Overrides identify
the source with `sourceId` and `rulesTextHash`. Sessions and replay logs use version 2.
Standalone state uses version 3. Regenerate artifacts and start new sessions for
this version of the engine.

**RulesVocabulary** (owner FP-014, #15; REQ-OBJ-001, REQ-SUB-001, REQ-DSL-014): the rules
vocabulary the CR defines (card types, supertypes, subtypes by card type, keyword abilities and
actions with their ids, counter kinds that carry rules, the CR 111.10 predefined tokens) as data.
Schema and loader: `fineprint_dsl::vocab::RulesVocabulary` (`crates/fineprint-dsl/src/vocab/`,
wire version `vocabularyVersion` 2). Committed file: `crates/fineprint-dsl/data/vocab.json`
(RFC 8785 canonical JSON plus one trailing newline; names, ids, rule references and token
characteristics only, no rules prose), embedded by `RulesVocabulary::bundled()`. Generator:
`fineprint-ingest vocab` (`crates/fineprint-ingest/src/vocab/`). Regenerate after every CR
baseline change; the `cr` workflow fails when the file and the regeneration differ.
