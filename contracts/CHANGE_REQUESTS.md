# Contract Change Requests

Changes to a contract (PROCESS.md P3) after its owning subphase merged (rule R2). Append only.
Additive changes merge immediately as a contract-only PR; breaking changes merge only between waves.

Format:

```
## CR-<NNN> — <contract>: <title>
Requested by: <work item>   Kind: additive | breaking   Status: open | merged (<PR>) | rejected
Change: <exact types/fields/schema>
Why: <the requirement or finding that needs it>
Consumers affected: <modules, bindings, artifacts>
```

## CR-001 — `fineprint_dsl::mana::ManaSymbol`: colorless-hybrid variant `{C/x}`
Requested by: #169 FP-142   Kind: additive   Status: open
Change: add variant `ManaSymbol::ColorlessHybrid(Color)`, appended LAST so the existing variant
order (and the derived `Ord`) is unchanged. Canonical text `{C/x}` for x in W U B R G (`{C/W}`,
`{C/U}`, `{C/B}`, `{C/R}`, `{C/G}`); `C` first is the only spelling the parser accepts (strict
decode); `is_valid` is true for every color. No existing variant, signature or spelling changes.
Why: CR 107.4 lists {C/W}..{C/G} as monocolored hybrid symbols; REQ-DSL-002 (ManaCostDSL covers
every mana symbol) and REQ-OBJ-001 (mana value and colors for every symbol).
Consumers affected: fineprint-dsl mana (parser, Display, serde), fineprint-core objects
(`symbol_mana_value`, `symbol_colors`), fineprint-ingest import recompute (`symbol_mana_value`,
`symbol_colors`).

## CR-002 — Card DSL (SRS §14): seal and load validate ASTs against the real DSL types
Requested by: #159 FP-140   Kind: breaking   Status: merged (#233)
Change: `CardDefinitionDSL::seal` and `CardDefinitionDSL::from_json` now decode every AST member
(`power`, `toughness`, `text`, `abilities`, partner abilities) as the real SRS §14 type and
reject the definition (`CardDefinitionError::Schema`, or `CanonicalError::Serialize` from `seal`)
when a member is not a valid AST. A definition that carried placeholder content, for example
`power: 1` instead of `power: {"LITERAL": 1}`, was accepted before and is rejected now, even with
its original correct digest. `dslVersion` stays "1.0": no version bump, no legacy reader. The
struct fields and the canonical serialisation of valid definitions are unchanged.
Why: REQ-DSL-010 and REQ-DSL-012 require typed, validated ASTs; the placeholder content was never
a valid SRS §14 AST. This change was merged without an R2 entry and is recorded retroactively by
the phase 02 gate review (a phase boundary), as the process requires for breaking changes.
Consumers affected: fineprint-core, fineprint-ingest (migration: #232 FP-164 moves core and
ingest to the real typed ASTs).

## CR-003 — Card DSL (SRS §14.3): abilities hold the real `effect::Instruction`
Requested by: #161 FP-141   Kind: breaking   Status: merged (#234)
Change: `ability::EffectInstructionAST` (any `op` matching `[A-Z][A-Z0-9_]*` plus opaque members)
is deleted; every `effect`, mode `effect` and `INSTEAD.instructions` position now decodes as
`effect::Instruction`. An ability document whose instruction used an unknown `op` (for example
`{"op":"NOT_AN_OP"}`), omitted a required member (`{"op":"DRAW"}`) or carried an unknown member
parsed before and is rejected now, so card definitions containing such abilities no longer seal
or load. Valid real instructions are unchanged. `dslVersion` stays "1.0".
Why: REQ-DSL-010 (typed ASTs; the placeholder was always marked as temporary until FP-013) and
REQ-NFR-006. The placeholder content was never a valid SRS §14 instruction.
Consumers affected: fineprint-dsl ability and card modules; fineprint-core and fineprint-ingest
through #232 FP-164. Recorded retroactively by the phase 02 gate review.

## CR-004 — Events (REQ-EVENT-001) executed-event encoding: lost attachment links
Requested by: #180 FP-143   Kind: breaking   Status: open
Change: new type `events::UnattachRecord { attachment: ObjectId, host: AttachTarget }`
(`Clone, Copy, Debug, PartialEq, Eq`; canonical encoding: `attachment`, then `host`).
`ExecutedEvent` gains a LAST field `unattached: Vec<UnattachRecord>`, encoded last as a
length-prefixed sequence (`put_len` then the records), so every `ExecutedEvent`'s canonical bytes,
and with them the replay and state hashes, change. `GameEvent` gains a variant
`UnattachFrom { attachment: ObjectId, host: AttachTarget }`, appended LAST with canonical tag 17,
then `attachment`, then `host`. `Outcome` is unchanged; no existing `GameEvent` tag (0..=16) or
`Outcome` tag (0..=5) changes.
Why: REQ-EVENT-001 and REQ-EVENT-002 (the executed log is what trigger detection reads); CR 701.3d
(attaching to a different host, a host leaving the battlefield or an attachment leaving the
battlefield counts as becoming unattached) and CR 603.10c (UNATTACHED looks back in time). Today
those links are dropped without a record, so `UNATTACHED` never triggers for them.
Consumers affected: events executor (`events/exec.rs`), trigger normalizer (`triggers/event.rs`),
replacement bus kind mapping (`replacement/types.rs`), replay and state-hash goldens.

## CR-005 — State model and canonical state hash: layers in GameState
Requested by: #183 FP-144   Kind: breaking   Status: merged (#243)
Change: the placeholder type `state::EffectRegistry` (and its `is_empty`) is removed, with no
compatibility alias. `GameState` stores the real `layers::ContinuousEffects`, the
`layers::TimestampLedger` and the links `BTreeMap<EffectId, state::GeneratingAbility>` (new type
`GeneratingAbility { source: ObjectId, ability: AbilityAST }`); `GameState::effects()` now returns
`&ContinuousEffects`. Merkle layout (`GameState::merkle_tree`): `/effects` keeps its path and its
payload becomes the canonical encoding of `ContinuousEffects` (`put_len` of the effect count, then
per effect in ascending `EffectId` order the id, every field of the effect and its `SameAsLayer`
anchor link as `Option<EffectId>`); two NEW leaves: `/timestamps`, the canonical encoding of the
`TimestampLedger` (`put_len` of the entry count, then object entries tag 0, counter entries tag 1
and sticker entries tag 2, each in ascending key order), and `/effect_generators`, the
`BTreeMap<EffectId, GeneratingAbility>` (each value the source id and the ability as tag 0 and its
RFC 8785 canonical JSON). Every enum has an explicit stable one-byte tag (table in the
`layers::encode` module documentation); DSL values are RFC 8785 canonical JSON (tag 0) with a
structural fallback (tag 1) for values without a JCS form, never MessagePack. Each empty
collection is `put_len(0)` (4 zero bytes). Every other leaf (`/prng`, `/ids/*`, `/turn/*`,
`/players/<id>/*`, `/history`) encodes exactly as before. Wire format: `STATE_FORMAT_VERSION`
1 -> 2; `StateWire` member `effects` now holds `{effects: [{id, effect}], links: [{part,
anchor}]}`, and the required members `timestamps` (`{objects, counters, stickers}`) and
`effect_generators` (`[{effect, source, ability}]`) are added; the top level is a 10-member map.
Version 1 is rejected; there is no legacy reader. The decoder validates the layer data (effect
ids and timestamps issued by the state's generators, registration through
`ContinuousEffects::register`/`register_group` including group links, the 7a CDA rule, the
generating-ability links, ordered unique ledger and link entries). Golden state digests:
`GameState::new(42, 2, 20)` f32bbec462508986efd89ed35f9184bec86a107f774505e19c4f65d3db4fb0d5 ->
7389c79ba648f778a6925577d462382782418b603f487e7eef53a39898a87030; the mutated golden state
7ebe9f5c17abfc986c0168e1722807514fd1372a1e6dcc10dca594afdfa58371 ->
61143120a7a8869bc2fb299244f20d4d6085bf324fefe398afb16d6cf354cb7c; new pinned non-empty layer
state 49b4707ebee9e40df30c49d6ca4fe2289e328f66814ef2b84833e58400ce7cc1.
Why: REQ-LAYER-001, REQ-CORE-002, REQ-NFR-006 (effects and CR 613.7 timestamps stored in the
state, hashed and replayed); REQ-LAYER-002 existence (CR 613.8a): each static (and ETB) effect is
linked to the ability on its source that generates it.
Consumers affected: fineprint-core state and txn; golden state hashes; bindings and replay format
(not yet implemented); #184, #186, #193.
Process note: the contract change and its implementation merged together in #243 (phase 04)
without a separate contract-only PR, and #243 is not a phase boundary. It is recorded as merged and
ratified by the phase 06 gate review (a phase boundary, docs/DECISIONS.md "Gate 06-turn F30 — CR-005
recorded as merged"), as the phase 02 gate did for CR-002 and CR-003.

## CR-006 — Card DSL (SRS 14.4.3): optional "defines" on layer-4 CHAR modifications
Requested by: #198 FP-151   Kind: additive   Status: open
Change: a `CHAR` static effect whose `layer` is `"4"` (with or without `isCDA`) may carry the
flat modification param `"defines"`, e.g. `{"type":"CHAR","layer":"4","affected":{"ref":"SELF"},
"modification":{"op":"ANY_OP","defines":["SUBTYPES"]},"isCDA":true}`. Its value is a non-empty
JSON array of distinct strings drawn from exactly `"SUPERTYPES"`, `"CARD_TYPES"`, `"SUBTYPES"`
(case-sensitive). Decoding and writing a layer-4 `CHAR` effect reject an empty array, a
duplicate, an unknown or wrongly-cased name, and a non-array or non-string element. Absent
`defines` means the effect defines all three parts. On every other layer, and in `PLAYER`
modifications and `RULE` params, `defines` stays an ordinary opaque param. New public API in
`fineprint_dsl::ability` (defined in `ability/statics.rs`; `TypePart` needs adding to the
`pub use self::statics::{...}` re-export list): `enum TypePart {Supertypes, CardTypes, Subtypes}` (with
`SUPERTYPES`, `CARD_TYPES`, `SUBTYPES` wire-name consts, `ALL`, `as_str`, `from_wire`,
`parse_defines`), `CharacteristicEffect::DEFINES` and `CharacteristicEffect::defined_type_parts()`
(`None` off layer 4). `dslVersion` stays "1.0"; decode and RFC 8785 canonical serialisation of
every existing valid definition are unchanged and a valid `defines` round-trips byte-identically.
The only definitions that become invalid are ones that already used a layer-4 `CHAR` `defines`
param with a non-conforming value (none exist in the repository). Numbered CR-006 because
CR-003 to CR-005 were already taken (docs/DECISIONS.md "#198 FP-151 — Change request number").
Why: REQ-OBJ-002 / CR 707.9d needs to know which type-line part (supertypes, card types,
subtypes; separate characteristics, CR 109.3, 205.1b) a layer-4 characteristic-defining ability
defines, so a copy exception touching one part drops only the CDAs that define that part.
Consumers affected: fineprint-dsl ability statics, fineprint-core layers/copy.

## CR-007 — Layer evaluator (REQ-LAYER-001/002): sourced static effects use the source's evaluated controller
Requested by: #203 FP-152   Kind: breaking   Status: open
Change: for a `ContinuousEffect` with `origin: EffectOrigin::Static { .. }` and `source:
Some(s)`, the `MatchContext::effect_controller` passed to `LayerEnvironment::matches` is now the
controller of `s` as evaluated in the layer pass at the point the effect applies (the candidate's
own state so far when `s` is the candidate; otherwise `s` evaluated through the end of the
effect's layer without the effect, the view the existence question already uses), not the
`ContinuousEffect::controller` stored at registration. For effects of layers 3-7d this is the
controller after layer 2; for layers 1a, 1b and 2 the source's state so far in that layer. The
stored controller remains the fallback when the source is not in the universe or has no
evaluated controller. Effects with `EffectOrigin::Resolved`, without a source, with a locked
`Affected::Objects` set or linked `Affected::SameAsLayer` parts are unchanged. New provided
method `LayerEnvironment::static_source_state(&self, effect: EffectId, source: ObjectId) ->
Option<&Evaluated>` (default `None`), answered by the board pass's own environments
(`layers::board` `BoardEnv` / `NestedEnv`); a caller's environment is never asked. The
`MatchContext` field set and the `matches` signature are unchanged. In `replacement::etb`, the
copied statics bound to the entrant (`bind_to`) therefore use the entrant's controller after the
existing layer-2 effects; their stored `entry.controller` is only the fallback.
Why: REQ-LAYER-002 (CR 109.5: "you" of a static ability is the current controller of the object
it is on; CR 611.3a: a static effect is not locked in; CR 613.1b: control changes apply in layer
2, before every later layer; CR 613.7/613.8 order only within a layer); REQ-LAYER-001; ETB
projection CR 614.12, 110.2. Issue #203.
Consumers affected: fineprint-core layers pipeline and board, layer cache (`LayerCache`),
replacement::etb projection, every `LayerEnvironment::matches` implementor reading
`MatchContext::effect_controller` (spec-test environments whose stored controller differs from
the source's controller, e.g. `tests/spec_layers_each_layer.rs`
`selector_sees_layer_2_result_and_context_fields`).

## CR-008 — CharacteristicsProvider::controller (REQ-LAYER-001, REQ-CORE-003, REQ-REPL-*): evaluated controller for LKI capture and the replacement chooser
Requested by: #216 FP-160   Kind: additive   Status: open
Change: new provided method on `memory::CharacteristicsProvider`:
`fn controller(&self, id: ObjectId) -> Option<PlayerId>` (default `None`): the controller of `id`
after layer 2 as of now; `None` means the provider names none and the caller falls back to the
stored controller. `layers::LayeredProvider` overrides it with the controller of
`evaluate(effects, env, id)` (`None` for an unknown or unevaluable object). `capture_lki_on_move`
records, for an object leaving the battlefield, `provider.controller(id)` falling back to the zone
record's controller; every other zone is unchanged (`ObjectRecord::rules_controller`). The
destination of a move stays owner-based. In `replacement::bus`, the CR 616.1 chooser of an affected
permanent is `ctx.provider.controller(object)`, falling back to `Permanent::controller`; the
stack-object, affected-player, token and APNAP paths are unchanged. No existing signature, no
`LkiRecord` field or canonical encoding changes; only the recorded controller VALUE can differ
(REQ-NFR-006).
Why: REQ-LAYER-001 (CR 613.1b: control-changing effects apply in layer 2); REQ-REPL-* (CR 616.1:
the affected object's controller chooses); REQ-CORE-003 (CR 603.10a, CR 603.3a, CR 701.21a: a
look-back sacrifice trigger reads the controller as the permanent last existed on the battlefield,
through `LkiRecord::controller`). The SBA registry already reads the evaluated controller (PR #214,
F4); this gives LKI capture and the chooser the same source of truth. Issue #216.
Consumers affected: every `CharacteristicsProvider` implementor (default `None`: base-only fakes
keep the stored-controller behaviour, source-compatible), `layers::LayeredProvider`,
`memory::capture_lki_on_move`, `replacement::bus` (`Bus::chooser`). Known limit: the wrapping
providers `LkiProvider` in `events/exec.rs` and `CeasingLki` in `sba/perform.rs` do not forward
`controller` yet, so the event-driven (`EventContext::execute`) and SBA perform paths fall back to
the stored controller until they forward it; that is a follow-up (those files belong to another
unit, #209).

## CR-009 — SBA perform (REQ-SBA-001, REQ-REPL-*): `post_batch` is also called before each Prevent follow-up batch
Requested by: #50 gate 06-turn (round 2, R1; change made by round 1, F6/F13)   Kind: breaking   Status: merged (#284)
Change: `sba::perform_all_relayered` and `sba::perform_all_post_batch` now call their `post_batch` provider, besides the single call after the batch for retained zero-defense battles, once before each `Prevent` follow-up batch of the pass's batch (through `replacement::process_batch_refreshing`), so the follow-up batch is resolved and executed with characteristics evaluated from the inputs it supplies. A pass with a prevention follow-up and no retained battle therefore calls it, where it was called at most once and only for a retained battle before. `sba::perform_all` is unchanged (follow-ups use the pre-pass provider). No signature or type changes. Breaking: requested at the phase 06-turn boundary by its gate review (PR #280) and merged between phases (R2) as the contract-only PR #284; the implementation lands with the gate issue PR #279.
Why: REQ-LAYER-001 (CR 613.1b), REQ-REPL-* (CR 616.1), REQ-CORE-003 (CR 603.10a): follow-up batches must see the state the previous batch left. Gate 06-turn F6/F13.
Consumers affected: every caller of the two entry points whose `post_batch` is not a pure function of its context or counts its calls (it must remain pure, R3); none in-tree besides tests.

## CR-010 — MulliganDecision payload validator (REQ-NET-003): TAKE_MULLIGAN rejected on the final request
Requested by: #50 gate 06-turn (round 2, R8)   Kind: breaking   Status: merged (#284)
Change: `PendingChoiceRequest::validate_response` (choice/request.rs) now rejects `TAKE_MULLIGAN` for a `MULLIGAN_DECISION` payload whose `to_bottom` is at least the hand size (the last mulligan: the whole hand goes on the bottom, CR 103.5). Before, every non-KEEP_HAND answer passed the payload check and the game-start procedure rejected TAKE_MULLIGAN afterwards. The payload fields, canonical encoding, wire names and `ValidatorRule` are unchanged. Breaking: requested at the phase 06-turn boundary by its gate review (PR #280) and merged between phases (R2) as the contract-only PR #284; the implementation lands with the gate issue PR #279.
Why: REQ-NET-003 (the request describes the legal answers); gate 06-turn F86/R8.
Consumers affected: any client or host that submitted TAKE_MULLIGAN on the final request (it was a procedure error at the next replay; it is now a submit-time rejection). No signature changes.

## CR-011 — CastState (REQ-CAST-001): hybrid and Phyrexian symbol slots follow the chosen costs
Requested by: #50 gate 06-turn (round 5, CodeRabbit thread 4718412739)   Kind: additive   Status: merged (#286)
Change: new provided method on `casting::CastState`:
`fn symbol_slots(&self, req: &CastRequest, modes: &[u32], costs: &CostChoice) -> Vec<Vec<String>>`
(one option list per hybrid or Phyrexian symbol of the costs that WILL BE PAID once `modes` and
the alternative, additional, X and harmonize parts of `costs` are chosen; `costs.symbol_options`
is empty in the call). Default: `Vec::new()` when `costs.alternative.is_some()` (an alternative
cost is paid rather than the mana cost, CR 118.9), otherwise `self.cost_spec(req, modes).symbol_slots`.
Hosts whose alternative or additional costs carry symbols of their own override it.
`CostSpec::symbol_slots` is documented as the slots of the normal cost. `announce` change: when
the `CostSpec` lists at least one alternative or additional cost, it asks `CHOOSE_COSTS_AND_X`
first WITHOUT symbol slots (payload `symbol_slots` empty), then calls `CastState::symbol_slots`
with the answer and, when the result is non-empty, asks a second `CHOOSE_COSTS_AND_X` whose
payload has empty `alternative_costs`, `additional_costs` and `harmonize_candidates`, `x_range:
None` and the returned `symbol_slots`; its answer is a `ConfigureCosts` with `alternative: None`,
`additional: []`, `x: None`, `harmonize: None` and one option per slot, and the two answers are
merged into the `CostChoice`. When the spec lists neither an alternative nor an additional cost,
the single request is unchanged. `ChoicePayload`, `ChoiceResponse`, `ValidatorRule`, the payload
validator and all canonical encodings are unchanged.
Why: REQ-CAST-001 (SRS 7.1 step 2); CR 601.2b: "If a cost that will be paid as the spell is being
cast includes hybrid mana symbols, the player announces the nonhybrid equivalent cost they intend
to pay." and CR 118.9 (an alternative cost is paid "rather than paying the spell’s mana cost"):
a spell with a hybrid mana cost and a symbol-free alternative cost asked for the hybrid choice
even when the alternative was chosen, and `PendingChoiceRequest::validate_response` requires one
option per slot. Gate 06-turn round 5.
Consumers affected: every `CastState` implementor (source-compatible: the method is provided),
`casting::announce`; a spell with an alternative or additional cost and a symbol slot now takes two
`CHOOSE_COSTS_AND_X` requests (no replay with such a request exists: no integrating host yet).

## CR-012 — CastState (REQ-CAST-001): mode legality probes the cost choices
Requested by: #50 gate 06-turn (round 5, CodeRabbit thread 4718412705)   Kind: additive   Status: merged (#286)
Change: no signature or type changes. `casting::announce` decides whether a mode (an original
index `m`) is offered by probing the host: for the normal cost and for each alternative cost `i` of
`cost_spec(req, &[m])`, combined with additional-cost subsets (every subset when the spec lists at
most 6 additional costs; otherwise none, each one alone, and all), it calls
`target_slots(req, &[m], &probe)` where `probe` is a `CostChoice` with that `alternative`, that
`additional` (ascending), `x` = the low end of the X range if any, empty `symbol_options` and
`harmonize: None`. The mode is offered when at least one probe gives every target slot at least
`min` legal candidates; before, only `CostChoice::default()` was probed. The check of CR 601.2c
with the costs the player actually chose is unchanged. This supersedes the statement of the
decision "#52 FP-050 - Mode legality and index translation" that mode legality cannot depend on costs.
`CastState::target_slots` may therefore be called before the costs are chosen with a non-default
`CostChoice` for a one-mode list; it must stay pure (R3).
Why: REQ-CAST-001; CR 700.2a: "If one of the modes would be illegal (due to an inability to choose
legal targets, for example), that mode can’t be chosen."; CR 601.2c: "A spell may require some
targets only if an alternative or additional cost (such as a kicker cost) or a particular mode was
chosen for it" and "a spell may require alternative targets only if an alternative or additional
cost was chosen for it." A mode whose only legal targets come through an alternative cost was
removed (and the cast rolled back with `NoLegalMode` when it was the only mode). Gate 06-turn round 5.
Consumers affected: `casting::announce`; `CastState::target_slots` implementors (extra calls only).

## CR-013 — CastState (REQ-CAST-001): mode legality probes every additional-cost subset within a budget (amends CR-012)
Requested by: #50 gate 06-turn (round 6, CodeRabbit thread 4718412705 re-opened)   Kind: additive   Status: merged (#287)
Change: no signature or type changes. Amends the probe set of CR-012. `casting::announce` probes the host
for a mode (original index `m`) over the Cartesian product of {the normal cost, each alternative cost
`i` of `cost_spec(req, &[m])`} and EVERY subset of the additional costs of that spec (ascending
bit-mask order, so the empty subset is first, each subset ascending), calling
`target_slots(req, &[m], &probe)` with the probe fields of CR-012 (`x` = low end of the X range,
empty `symbol_options`, `harmonize: None`), and stops at the first probe that gives every target slot at
least `min` legal candidates (mode offered). The exhaustive product is used only when
`(alternatives + 1) * 2^additional <= 4096` (`alternatives` = the number of alternative costs,
`additional` = the number of additional costs, both from the host's spec; computed without overflow,
and for `additional >= 64` the bound is exceeded). That is at most 4096 calls of `target_slots` per
mode, so untrusted card data cannot force more (R12). When the product exceeds the budget no legality
claim can be proved either way, so the mode is OFFERED without calling `target_slots` at all: the CR
601.2c check of step 3 with the costs the player actually chose is unchanged and rolls the cast back
(CR 734.1) with `MissingTarget` if that choice leaves a slot without enough legal candidates, so no
legal mode is ever omitted and no illegal proposal completes. The CR-012 rules "at most 6 additional
costs" and "none, each one alone, and all" are withdrawn. A spell with no alternative and no additional
cost still makes exactly one call per mode. `CastState::target_slots` must stay pure (R3).
Why: REQ-CAST-001; CR 700.2a: "If one of the modes would be illegal (due to an inability to choose
legal targets, for example), that mode can’t be chosen."; CR 601.2c: "A spell may require some targets
only if an alternative or additional cost (such as a kicker cost) or a particular mode was chosen for
it" and "a spell may require alternative targets only if an alternative or additional cost was chosen
for it."; CR 601.2: "If a player is unable to comply with the requirements of a step listed below
while performing that step, the casting of the spell is illegal; the game returns to the moment before
the casting of that spell was proposed". With CR-012 a mode legal only through a subset that was
not probed (for example the pair [2, 5] of seven additional costs) was omitted. A host-supplied legality
hook was rejected: it would add a required or defaulted host method for a check the existing
`target_slots` already answers. Gate 06-turn round 6.
Consumers affected: `casting::announce`; `CastState::target_slots` implementors (up to 4096 calls per
mode before the costs are chosen, instead of at most 64 per alternative); the spec tests that asserted
the omission.

## CR-014 — CastState (REQ-CAST-001): mode legality probes X (amends CR-012 and CR-013)
Requested by: #50 gate 06-turn (round 7, CodeRabbit thread 4720021411 and re-opened thread 4718412705)   Kind: additive   Status: merged (#289)
Change: no signature or type changes. Amends the probe set of CR-013: X is a probed dimension. For a
mode (original index `m`), `casting::announce` probes the host over the Cartesian product of {the
normal cost, each alternative cost `i` of `cost_spec(req, &[m])`} (outermost), EVERY subset of the
additional costs of that spec (ascending bit-mask order, empty subset first, indices ascending;
middle) and EVERY X value of the spec's X range (ascending; innermost), calling
`target_slots(req, &[m], &probe)` with `probe.x = Some(value)` and, as in CR-012 and CR-013, empty
`symbol_options` and `harmonize: None`, and stops at the first probe that gives every target slot at
least `min` legal candidates (mode offered). The X values are `lo..=hi` when `cost_spec` gives
`x_range: Some((lo, hi))` with `lo <= hi`; when `x_range` is `None` the probe has `x: None` (one
value); when `x_range` is `Some((lo, hi))` with `lo > hi` it is the single value `x = Some(lo)`
(as before). The exhaustive product is used only when
`(alternatives + 1) * 2^additional * x_count <= 4096` (`x_count` = `hi - lo + 1`, or 1 as above;
computed without overflow: `hi - lo + 1` of 2^64 or more, an overflowing product, or
`additional >= 64` exceeds the bound). That is still at most 4096 calls of `target_slots` per mode (the
budget of CR-013 now covers the full product). When the product exceeds the budget, including an X
range too wide to enumerate, the mode is OFFERED without calling `target_slots` at all, exactly as
CR-013 says: the CR 601.2c check of step 3 with the costs and X the player actually chose rolls the
cast back (CR 734.1) with `MissingTarget` if that choice leaves a slot without enough legal
candidates. A spell with no alternative cost, no additional cost and no X range (or a one-value X
range) still makes exactly one call per mode. Hybrid and Phyrexian symbol choices and the harmonize
creature are NOT probed dimensions: they do not change which targets a spell requires (CR 601.2c lists
the mode and alternative or additional costs), and the harmonize creature is tapped in payment
(601.2h), after targets. `CastState::target_slots` must stay pure (R3).
Why: REQ-CAST-001; CR 601.2b: "...If the spell has a variable cost that will be paid as it’s being
cast (such as an {X} in its mana cost; see rule 107.3), the player announces the value of that
variable." and CR 601.2c (targets are announced after 601.2b, so X is known): a target restriction can
refer to X (for example a target whose mana value equals X), so a mode with no legal target at the low
end of the X range and legal targets at a higher X is NOT illegal under CR 700.2a: "If one of the modes
would be illegal (due to an inability to choose legal targets, for example), that mode can’t be
chosen." and was omitted by CR-013, whose check at step 3 runs only after the costs are chosen and
cannot recover a mode that was never offered. CR 107.3a: "...the controller of that spell or ability
chooses and announces the value of X as part of casting the spell or activating the ability."
Alternatives rejected: probing only the low and high end of the X range (unsound: a legal middle X would
be omitted); a host-supplied legality hook (extra host method for what `target_slots` already answers).
Gate 06-turn round 7.
Consumers affected: `casting::announce`; `CastState::target_slots` implementors (up to 4096 calls per
mode before the costs are chosen, now including calls with different `x`); the unit and spec tests that
asserted a single low-end X probe.

## CR-015 — PAY_MANA_AND_COSTS (REQ-CAST-001): the mana-ability window is asked again after each answer that activates abilities
Requested by: #50 gate 06-turn (round 7, CodeRabbit thread 4720021419)   Kind: additive   Status: merged (#289)
Change: no type, field, `ValidatorRule`, validator or canonical-encoding change (`ChoicePayload::PayManaAndCosts`
and `ChoiceResponse::PayCosts` are unchanged); only the request SEQUENCE of step 7 changes, as CR-011
changed the sequence of CHOOSE_COSTS_AND_X. `casting::pay_total_cost` asks PAY_MANA_AND_COSTS one or more
times while the locked mana part is payable and not {0}. Each request lists `mana_abilities` = the abilities
available NOW (`PayState::available_mana_abilities`, ascending, deduplicated) on a state in which the
activations of the earlier answers of this window have been applied, and `methods` and `auto_pay`
computed from that state. An answer that lists at least one ability and in which at least one listed
ability is actually activated (it is available at that moment, not already in progress, and the host
accepts it; abilities are tried in listed order, CR 605.3c) is followed by a NEW request; the `methods`
of such an answer are discarded and its `auto_pay` is ignored (the player chooses them in the request that
ends the window). The window ends with the first answer that is `auto_pay: true`, or lists no ability, or
lists abilities none of which was activated, and on CANCEL_AND_ROLLBACK (which reverses the cast; nothing
has changed in the real state). At most 256 requests are asked per window: the 256th lists no
`mana_abilities`, so it ends the window. Nothing in the real state changes until the window has ended:
the earlier rounds are simulated on a copy of the state, then the concatenation of all listed abilities is
activated for real, in order, exactly as if one answer had listed them (the CR 734.1 dependent-activation
probe covers the concatenation, so an activation of an early round whose mana a library-touching
activation of a later round consumed is committed durably). A request still rejects by membership any
ability not in its own list (R12). `activate_all` keeps checking availability at each activation. An answer
that lists no ability gives the single request of before.
Why: REQ-CAST-001 (SRS 7.1 step 7); CR 601.2g: "If the total cost includes a mana payment, the player
then has a chance to activate mana abilities (see rule 605, "Mana Abilities"). Mana abilities must be
activated before costs are paid."; CR 605.3a: "A player may activate an activated mana ability whenever
they have priority, whenever they are casting a spell or activating an ability that requires a mana
payment, ..."; CR 605.3b: "...it resolves immediately after it is activated."; CR 605.3c: "Once a player
begins to activate a mana ability, that ability can’t be activated again until it has resolved." A single
snapshot offer made an ability that becomes available only after an earlier activation of the same window
(for example one whose source an earlier ability untaps, or whose mana cost needs the mana an earlier
ability produced) unselectable, so the cast rolled back. Alternatives rejected: a host method listing
abilities that could become activatable (the client could not tell which are legal now); a payload field of
conditional abilities (changes `ChoicePayload` and its canonical encoding: breaking); dropping the
membership check (weakens R12). Gate 06-turn round 7.
Consumers affected: `casting::pay` and its unit tests; every client of PAY_MANA_AND_COSTS (an answer that
activates abilities is now followed by another request; no replay with such a request exists: no
integrating host yet).

## CR-016 — PayState (REQ-CAST-001, REQ-CORE-005): the host reports which pool units the last mana-ability activation removed
Requested by: #50 gate 06-turn (round 7, CodeRabbit thread 4720021426 and comment 4720082538)   Kind: additive   Status: merged (#289)
Change: new provided method on `casting::PayState`:
`fn last_activation_removed(&self, player: PlayerId) -> Option<Vec<usize>>`, default `None`.
After a successful `activate_mana_ability(player, ..)`, `Some(v)` lists every unit of
`mana_pool(player)` that this call removed (its cost payment and the triggered mana abilities it caused,
together), as indices into that pool as it was immediately BEFORE the call, strictly ascending, without
duplicates. The units that were not removed keep their relative order and the units the call added come
after them, in the order added. A unit the call removed and an equal unit the call added are reported as
removed and added respectively (the pool may be identical before and after). The value is transient
bookkeeping of the last call: it must not enter the state hash or any canonical encoding, it must survive
`Clone`, and it is read only directly after a successful call on the same value (the scratch copy of the
dependent-activation probe). `None` means the host does not report. `casting::pay` uses `Some(v)` when
it is valid (every index below the pool length before the call, strictly ascending, and
`before.len() - v.len() <= after.len()`); otherwise, and for `None`, it infers the removal from the pool
before and after: the removed units are the multiset difference, each credited to the earliest equal unit
(lowest pool index among equal units), the survivors keep their order and the extra units at the end are
new. The inference is sound exactly when (1) the host removes, among equal units, the lowest-index one
(the tie-break of `plan_payment`) and (2) the activation does not both remove a unit and add an equal unit.
Documented host requirement (added to the `PayState::activate_mana_ability` documentation): a host that
cannot guarantee both MUST override `last_activation_removed`. `ManaActivation` (adding a field is
breaking: it is not `#[non_exhaustive]` and hosts build it as a struct literal), `ManaUnit` equality,
`ChoicePayload` and all encodings are unchanged.
Why: REQ-CORE-005; CR 734.1: "...Each player may also reverse any legal mana abilities that player
activated while making the illegal play, unless mana from those abilities or from any triggered mana
abilities they caused to trigger was spent on another mana ability that wasn’t reversed." and SRS 2.5(a)
(the exception is mandatory). `ManaUnit` equality ignores production history, so a before/after pool
comparison cannot tell which of two equal units an activation removed, and sees nothing when a durable
activation spends a unit produced by an earlier activation and produces an equal one (the pool is
identical): the dependency is missed and the earlier activation is reversed although its mana was spent
on an activation that is not reversed. Alternatives rejected: a `consumed` field on `ManaActivation`
(breaking); a production id on `ManaUnit` (breaking: equality, canonical encoding, state hash; very-high
blast radius); inference only (relies on host invariants the contract did not state). Gate 06-turn round 7.
Consumers affected: `casting::pay::probe_activations`; every `PayState` implementor (source-compatible: the
method is provided; hosts that spend and reproduce equal units, or remove other than the lowest-index equal
unit, must override it).

## CR-017 — PAY_MANA_AND_COSTS (REQ-CAST-001, REQ-CORE-005): CANCEL_AND_ROLLBACK after an activating round keeps the durable activations (amends CR-015)
Requested by: #50 gate 06-turn (round 8, CodeRabbit thread 4761871975)   Kind: additive   Status: merged (#293)
Change: no type, field, `ValidatorRule`, validator or canonical-encoding change; only the request
SEQUENCE semantics of CANCEL_AND_ROLLBACK in the step-7 window of CR-015 change. CR-015 says that
CANCEL_AND_ROLLBACK "reverses the cast; nothing has changed in the real state". That holds only for a
cancel in the FIRST request of the window (no ability listed by an earlier answer): that cancel stays an
exact rollback to the cast checkpoint. A cancel in a LATER request (at least one earlier answer of the
window listed an ability) first activates for real the concatenation of the abilities listed by the
earlier answers, in order, by the same procedure that ends a window without a cancel (availability
checked at each activation, each activation in its own nested checkpoint, the CR 734.1
dependent-activation probe over the whole concatenation), and then reverses the cast (CR 734.1): the
spell and the non-durable activations are reversed with it; a library-touching activation, and every
activation whose mana a kept activation spent, stays, exactly as when the cast is reversed at step 8 or
step 9. The outcome is unchanged (`PayOutcome::Cancelled`, `PayStopReason::Cancelled`); its state hash
is the checkpoint's with the durable activations carried over. The 256-request cap, the membership
check and the rest of CR-015 are unchanged.
Why: REQ-CORE-005, SRS 2.5(b): "Mana abilities in category (b) SHALL be committed as their own
sub-transactions, so that rolling back the outer action leaves them in place." and CR 734.1 (last
sentence): "Players may not reverse actions that moved cards to a library, moved cards from a library to
any zone other than the stack, caused a library to be shuffled, or caused cards from a library to be
revealed." The engine models CANCEL_AND_ROLLBACK as a CR 734.1 reversal (SRS 11 lists it as an answer of
PAY_MANA_AND_COSTS; the CR itself has no player-initiated cancel of a cast, so the SRS routing decides).
Mana abilities resolve immediately (CR 605.3b: "...it resolves immediately after it is activated."), so
the library action of an earlier round has already happened when the player backs out. Before this
change the same library-touching activation survived when the cast was reversed at step 8 (not payable)
but was lost when the player cancelled in a later request of the window: the outcome depended on how the
cast was reversed. Alternatives rejected: activating each round for real (nested open checkpoints,
rejected in docs/DECISIONS.md "#54 FP-052 - SRS 2.5 category (b)..."); forbidding a cancel after an
activating round (removes an answer the SRS table lists for every request); leaving the cancel as an
exact rollback (violates the SRS 2.5(b) SHALL). Gate 06-turn round 8.
Consumers affected: `casting::pay` and its unit and spec tests (`req_core_005_window_cancel_in_second_request`
encoded the old behaviour); every client of PAY_MANA_AND_COSTS (no integrating host and no replay with
such a request exists yet).

## CR-018 — mana::preview_auto_tap (REQ-API-002, REQ-CAST-001): the submission guarantee and the input contract (documentation narrowing; amends the FP-053 docs)
Requested by: #50 gate 06-turn (round 8, CodeRabbit threads 4761871993, 4761872017, 4761872082, 4761872158)   Kind: additive (documentation only: no signature, type or behaviour changes; it removes a guarantee the code never met, and no production caller or host exists)   Status: merged (#293)
Change: `preview_auto_tap`, `ManaSource`, `AutoTapActivation`, `AutoTapSolution` and every result are
unchanged. The documented guarantee "every solution is accepted when its activations are answered, in
order, as the `mana_abilities` of PAY_MANA_AND_COSTS" is replaced by the following (in the docs of
`preview_auto_tap`, `ManaSource`, `AutoTapActivation::output` and the `mana` module).
1. VALIDITY (unchanged, always true): a returned solution is one for which `plan_payment` pays the cost
   from `AutoTapSolution::pool_after`, and every activation contributes a spent unit. The solution is a
   preview.
2. SUBMISSION (conditional): when the activations are answered, in order, as the `mana_abilities` of one
   PAY_MANA_AND_COSTS request, followed by the follow-up request of CR-015 (an answer that activates an
   ability is followed by a new request; the plain or auto-pay answer to it closes the window and pays),
   `casting::pay_total_cost` commits and spends exactly the units `plan.spent` names in `pool_after`,
   PROVIDED all of these hold: (a) every used entry has exactly one output (`outputs.len() == 1`);
   (b) the host's activation adds exactly the units of that output and has no other cost than the
   optional `{T}` that `uses_tap` says; (c) the availability of every listed ability changes during the
   sequence only through the modelled `{T}` conflict: no listed activation, and no triggered mana
   ability it causes, makes another listed ability unavailable (or newly available) by any other means;
   (d) no activation or triggered mana ability adds mana beyond its output. When a condition fails the
   solution is still VALID (point 1) but payment may skip an activation that is no longer available
   (CR 118.3c) so the cast rolls back (CR 734.1), or spend other units.
3. HOST CONVENTIONS. (i) An ability whose controller selects one of several outputs is exposed as one
   `ManaSource` per selectable output, each with its own ability id and one output; entries that share
   one `{T}` (one object) set `uses_tap` on each, so one solution never uses two of them. An entry with
   more than one output is PREVIEW-ONLY: `PAY_COSTS` carries `(source, ability_id)` and no output, and
   `PayState::activate_mana_ability(player, source, ability_id)` has no output parameter, so two
   solutions that differ only in the chosen output give the identical answer and at most one of them can
   be realised. (ii) An ability that "can be activated only while its source is untapped" but has no
   `{T}` in its cost is listed with `uses_tap = true` (conservative: it is never paired with a `{T}`
   entry of the same object, so the guarantee holds; only the order "that ability first, then the `{T}`
   ability" is lost), or is listed at a lower index than the `{T}` entries of the same object (entries
   are activated in ascending index order). A non-tap ability that stays available on a tapped source
   is still listed with `uses_tap = false`. (iii) An ability whose activation (or whose triggered mana
   abilities) taps, untaps or otherwise changes another listed source, or adds extra mana, is outside
   point 2.
Why: REQ-API-002, REQ-CAST-001 (SRS 7.1 step 7). Activations are separate (CR 605.3b: "...it resolves
immediately after it is activated."; CR 605.4a: "...it resolves immediately after the mana ability that
triggered it, without waiting for priority."), so each is checked against the state the earlier ones
left: CR 602.5 "A player can’t begin to activate an ability that’s prohibited from being activated." and
CR 118.3 "...a permanent that’s already tapped can’t be tapped to pay a cost.". The solver models only
the `{T}` conflict between listed entries (docs/DECISIONS.md "#55 FP-053 - auto-tap scope" already
excludes other activation costs). The choice among alternative outputs is the controller's, made as the
mana ability resolves, immediately after activation (CR 608.2d, first sentence: "If an effect of a spell
or ability offers any choices other than choices already made as part of casting the spell, activating
the ability, or otherwise putting the spell or ability on the stack, the player announces these while
applying the effect."); the CR does not say how that choice travels in the payment protocol, so this is a
protocol gap, not a CR violation. Alternatives rejected for this gate, filed as the work-unit issue #292 (FP-182) "Mana
payment: carry a chosen mana-ability output through PAY_MANA_AND_COSTS and add a state-checked auto-tap
preview" (non-blocking; its first deliverable is the contract entry): (1) an output field in
`ChoiceResponse::PayCosts` (breaking: canonical and wire encoding, validator, every binding; between
phases only) or a follow-up CHOOSE_OPTION_OR_VALUE request per multi-output activation (sequence change
plus new `PayState` methods); (2) a `requires_untapped`-style field on `ManaSource` (breaking: public-field
struct); (3) an additive `preview_auto_tap_on<S: PayState>` that simulates each solution on a clone of the
host state and keeps only those that commit. Gate 06-turn round 8.
Consumers affected: none in the tree (no production `PayState` host and no production caller of
`preview_auto_tap` exist; the facade unit FP-080 maps the session onto it later). The acceptance property
test host (`spec_mana_autotap_property.rs`) now derives each activation's units from `(source,
ability_id)` only.

## CR-019 — mana::preview_auto_tap (REQ-API-002, REQ-CAST-001): the submission guarantee covers the mana spend only (documentation narrowing; amends CR-018 point 2)
Requested by: #50 gate 06-turn (round 9, CodeRabbit thread 4762813031)   Kind: additive (documentation only: no signature, type or behaviour changes; it removes a guarantee `casting::pay_total_cost` never met, and no production caller or host exists)   Status: merged (#294)
Change: `preview_auto_tap`, `ManaSource`, `AutoTapActivation`, `AutoTapSolution`,
`casting::pay_total_cost` and every result are unchanged. CR-018 point 2 is amended; points 1 and 3 and
the rest of CR-018 are unchanged. In point 2 the words "`casting::pay_total_cost` commits and spends
exactly the units `plan.spent` names in `pool_after`, PROVIDED all of these hold" are replaced by
"`casting::pay_total_cost` spends exactly the units `plan.spent` names in `pool_after` (the mana spend of
the payment), PROVIDED all of these hold", and this sentence is added at the end of point 2: "The
guarantee covers the mana spend only. It does not say the cast succeeds: the other locked costs of the
same payment (including the Phyrexian life payment, whose failure rolls the cast back, and every other
cost item) can still fail and roll the cast back (CR 734.1), exactly as when a condition (a)-(d) fails."
Conditions (a)-(d) and their consequence ("payment may skip an activation that is no longer available (CR
118.3c) so the cast rolls back (CR 734.1), or spend other units") are unchanged. The docs of
`preview_auto_tap` and the `mana` module carry the same scope (the `preview_auto_tap` docs already do:
"This covers the mana spend only. Other locked costs, including Phyrexian life (a failed life payment
rolls the cast back), can still roll the cast back, so a caller must not treat the preview as a
prediction that the cast succeeds."). A solution is still only a preview; the guarantee of CR-018 point 1
(validity) is unchanged.
Why: REQ-API-002, REQ-CAST-001 (SRS 7.1 steps 7-9). In `casting::pay_total_cost` the mana plan exists
first (CR 601.2h, 118.3: no partial payment), then the Phyrexian life is paid (CR 118.3b) and, after the
mana is spent, the remaining cost items are paid; a failure of the life payment or of any of those items
rolls the cast back (`PayStopReason::UnpayableMana`) whatever the activations did. "Commits" in CR-018
point 2 therefore overstated what conditions (a)-(d) imply; they bound only what the mana spend is. Found
by CodeRabbit as a follow-up to the round 9 reply on CR-018 (threads 4762813031, reply 4763188772).
Alternatives rejected: extending (a)-(d) to include "the other locked costs are payable" (the auto-tap
solver and its `ManaSource` input have no view of life totals or the other cost items; that is the
facade's check, and it would make the preview depend on state it never receives); leaving the contract as
is (the docs and the contract would disagree). Gate 06-turn round 9.
Consumers affected: none in the tree (documentation only; the `preview_auto_tap` docs and the acceptance
property test, `spec_mana_autotap_property.rs`, already match: its host has no life or other cost items);
the facade unit FP-080 maps the session onto the preview later.

## CR-020 — SpecialActionRegistry: per-half Room unlock kinds `UNLOCK_LEFT` / `UNLOCK_RIGHT` (REQ-OBJ-002, REQ-API-002)
Requested by: #65 FP-063 (deferred finding F5 of gate 06-turn, PR #280)   Kind: additive   Status: merged (#304)
Change: `SpecialActionRegistry::standard()` registers two additional special-action kinds, `UNLOCK_LEFT` and
`UNLOCK_RIGHT` (both "CR 116.2m" like `UNLOCK`, `SpecialTiming::SorceryTiming`); the `STANDARD` array grows
from 11 to 13 entries, appended after the existing entries so the order of the existing eleven is unchanged. `UNLOCK`
stays registered and unchanged (no breaking change). `ChoiceResponse::SpecialAction { kind, object }`, `SpecialCandidate`
and the wire form are unchanged. For a Room permanent a host offers one `SpecialCandidate` per payable locked half, with
kind `UNLOCK_LEFT` for the left half and `UNLOCK_RIGHT` for the right half; the two responses are distinct, so a Room
with both halves locked and both unlock costs payable offers two responses and each half can be unlocked. The mapping
half <-> kind is `fineprint_core::layouts::actions::{unlock_kind, parse_unlock_kind}`.
Why: REQ-OBJ-002 (CR 116.2m, 709.5e: unlock a locked half by paying its mana cost). `SpecialAction{kind:"UNLOCK", object}`
carries no half, so a Room with both halves locked and both unlock costs payable could offer only one response (gate
06-turn review, PR #280, finding F5, deferred to #65).
Alternatives rejected: a `half` field on `ChoiceResponse::SpecialAction` (breaking for every constructor and pattern of a
wire contract, three or more consumers); a follow-up CHOOSE_OPTION_OR_VALUE request after the special action (a second
decision after a special action has begun, which CR 116 does not allow: special actions don't use the stack and can't be
backed out mid-way); removing `UNLOCK` (breaking).
Consumers affected: `actions::registry` (`STANDARD`, count 11 -> 13) and its tests; the action generator offers whatever
kinds the host's `special_candidates` returns, so no generator change; `layouts::actions` (the mapping helpers); the
facade unit FP-080 maps hosts onto the candidates later. No binding, replay or hash change (no state field changes).

## CR-021 — IRulesEngine (SRS 13.2): `get_player_view` and `get_omniscient_state` (REQ-NET-001, REQ-NET-002, REQ-CORE-004)
Requested by: #80 FP-078   Kind: additive   Status: open (owner FP-077 #79; applied by FP-078 #80)
Change: two methods appended to `fineprint_core::api::IRulesEngine`, implemented on `RulesEngine`; every
existing method, type and the session serialization format are unchanged:
`fn get_omniscient_state(&self, session: MatchSessionId) -> Result<OmniscientGameState, ApiError>`
(`getOmniscientState`; for trusted hosts and tests only, never sent to a client) and
`fn get_player_view(&self, session: MatchSessionId, viewer: Viewer) -> Result<RedactedGameStateView, ApiError>`
(`getPlayerView`; `viewer` is `Viewer::Player(PlayerId)` or `Viewer::Spectator`). Both are pure. Errors:
`ApiError::UnknownSession`; `ApiError::UnknownPlayer` for a player viewer not in the match; `ApiError::Internal`.
`api` re-exports `Viewer`, `RedactedGameStateView`, `OmniscientGameState` and `ViewError` from the new `view`
module. Every view and the omniscient state carry `matchId` (`match-<session id>`), `stateVersion` (accepted
answers, plus 1 after a concession or timeout loss) and `stateHash` (`0x` + hex of `GameState::state_hash()`).
Why: REQ-NET-001 (every message carries `stateVersion` and `stateHash`), REQ-NET-002 (`getPlayerView` emits the
SRS 15.2 `RedactedGameStateView`), REQ-CORE-004 (the projection V(S, P)); issue #80 deliverable
"getPlayerView / getOmniscientState".
Consumers affected: `api` (trait, `RulesEngine`); any other `IRulesEngine` implementor (none in the tree) must
add the two methods; the FFI, .NET and WebAssembly bindings wrap them later. No hash, replay or session-format
change.

## CR-022 — view::events: the SRS 15.4 domain event stream (REQ-NET-004)
Requested by: #81 FP-079   Kind: additive   Status: open (owner FP-078 #80; applied by FP-079 #81)
Change: a new private module `view/events.rs`, its items re-exported from `fineprint_core::view`:
the trusted input `OmniscientEvent` (with `Holder`, `TriggerRemovedReason`, `PlayerLeftReason`, `EventZone`,
`TraceEffect`, `TraceLayerStep`, `TraceReplacementChoice`, and the debug-only `RulesTraceInput`), the wire output
`EngineDomainEvent` (internally tagged by `type` with the SRS 15.4 names `TriggerPutOnStackEvent` ...
`LookedAtCardsEvent`, plus `RulesTraceEvent` in debug builds or with the new `fineprint-core` feature `rules-trace`),
`HolderView` / `HolderKind`, the debug-only `TraceLayerStepView` / `TraceReplacementChoiceView`, and the functions
`redact_events(&ViewSource, &[OmniscientEvent], Viewer) -> Result<Vec<EngineDomainEvent>, ViewError>`,
`events_to_json`, `events_to_msgpack`, `events_from_json`, `events_from_msgpack`. `view/build.rs`
`spectator_projection` becomes `pub(super)` (module-internal). Nothing existing changes: `IRulesEngine`,
`StepResult`, the redacted view and omniscient state schemas, state hashes, replay and session formats are
unchanged; the facade does not call `redact_events` yet.
Why: REQ-NET-004 (an ordered array of redacted `EngineDomainEvent`s, `RulesTraceEvent` in debug builds only),
REQ-NET-001 (event deltas redacted per viewer with the projection V), REQ-CORE-004; issue #81 deliverables.
Consumers affected: none today. A follow-up unit wires per-viewer events into `StepResult` (a change to the
FP-077 contract, to be requested separately); the FFI, .NET and WebAssembly bindings wrap the events later.

## CR-023 — IRulesEngine (SRS 13.2): export_replay_log and load_replay_log (REQ-API-005)
Requested by: #83 FP-081   Kind: additive for callers   Status: open (owner FP-077 #79)
Change: two methods appended to `fineprint_core::api::IRulesEngine`, implemented on `RulesEngine`, with the
signatures and semantics of the replay module's free-standing versions (`fineprint_core::replay`):
`fn export_replay_log(&self, session: MatchSessionId) -> Result<ReplayLog, ReplayError>` (`exportReplayLog`; as
`ReplayRecorder::export_replay_log`: the SRS 13.5 header, seed, decks, starting player, every accepted action and
the omniscient state hash after each; `NotRecorded`, `MissingDefinition`) and
`fn load_replay_log(&mut self, log: &ReplayLog, database: &[CardDefinitionDSL], up_to_action_index: Option<usize>) -> Result<ReplayLoadResult, ReplayError>`
(`loadReplayLog`; as `replay::load_replay_log`: drift report, strict replay only on the exact pinned database,
`up_to_action_index` = the number of actions to apply). No existing method, type, hash or session format
changes. Until applied, hosts wrap an engine in `ReplayRecorder` and call `replay::load_replay_log`.
Why: REQ-API-005 and SRS 13.2 list `exportReplayLog` and `loadReplayLog` on the engine interface; this unit
does not own `api/` (R1, R2), so it delivered them in `replay/` (docs/DECISIONS.md "#83 FP-081 — A recording
wrapper instead of trait methods").
Consumers affected: `api/engine.rs` (trait and `RulesEngine`; the engine records actions and checkpoints
natively or through the replay module), any other `IRulesEngine` implementor (`ReplayRecorder` delegates or
answers from its recording), and the FFI, .NET and WebAssembly bindings, which wrap the methods later.

## CR-024 — IRulesEngine (SRS 13.2): execute_sandbox_command (REQ-API-003)
Requested by: #84 FP-082   Kind: additive for callers   Status: accepted via CR-030
Change: one method appended to `fineprint_core::api::IRulesEngine`, implemented on `RulesEngine`:
`fn execute_sandbox_command(&mut self, session: MatchSessionId, request: &SandboxRequest) -> Result<StepResult, ApiError>`
(`executeSandboxCommand`, SRS 13.2), with `fineprint_core::sandbox::{SandboxRequest, SandboxCommand}` as delivered by
#84 FP-082. The session keeps a `sandbox::SandboxMode` (records one snapshot per decision tick, runs the command through
`SandboxMode::execute` over a `SandboxHost` for the session's `World`, gated by FormatConfig per SRS 2.5); the `sandboxed`
flag is set via `SandboxMode` and never cleared, and the view (`ViewSource::with_sandboxed`) and the replay header read
it instead of the hardcoded `false`. No existing method, type, hash or replay-format change.
Why: REQ-API-003 and SRS 13.2 list `executeSandboxCommand` on the engine interface; this unit does not own `api/`,
`replay/` or `view/` (R1, R2), so it delivered the command layer in `sandbox/` (docs/DECISIONS.md "#84 FP-082 — A trait
seam plus a reference host; facade wiring deferred").
Consumers affected: `api/engine.rs` (trait and `RulesEngine`), the view and replay recorder (read the flag), any other
`IRulesEngine` implementor (`ReplayRecorder` delegates and must record sandbox use), and the FFI, .NET and WebAssembly
bindings, which wrap the method later.

## CR-025 — IRulesEngine (SRS 13.2): fork_match with determinizeFor (REQ-API-004)
Requested by: #85 FP-083   Kind: additive   Status: applied by #347 FP-201 (see docs/DECISIONS.md)
Change: one method appended to `fineprint_core::api::IRulesEngine`, implemented on `RulesEngine`:
`fn fork_match(&mut self, session: MatchSessionId, opts: ForkOptions) -> Result<MatchSessionId, ApiError>`
(`forkMatch`, SRS 13.2 and 13.4), with `pub struct ForkOptions { pub determinize_for: Option<PlayerId>, pub fork_salt:
Option<u64> }` (an omitted salt is 0). It builds `fineprint_core::fork::ForkComponents` from the session, calls
`fork::fork_components` as delivered by #85 FP-083 and registers the result as a new session. Design requirements of
the wiring: (a) the facade does not track `Knowledge` (`World` has no such field and views are built with
`Knowledge::new()`), so it must track knowledge first, or a determinized fork would treat every library card and
opponent card as unknown and nothing a player learned would be preserved; (b) `api::Session` is re-executed from
(origin seed, true decks, answers), which a determinized state cannot be, and `origin.decks` holds the true hidden
decks, so a forked session needs a state-rooted representation (a serialized state as its origin) and a defined
interplay with serialize/deserialize and replay recording (a forked session is not a replay of the parent's decks);
(c) the SRS `forkMatch` options carry no `UnknownCardPrior`, so a way to supply it (an extra option, or a per-session
setter such as `set_unknown_card_prior(session, prior)`) is a contract addition; (d) the `ForkContext` deck lists are
`FormatConfig.deck_lists_open` plus the session's decks (cardDefId counts of each main deck) and the catalog is the
session's card database; (e) an LKI removal API is no longer a prerequisite: every zone exit (draws included)
captures a record with evaluated characteristics, and `fork_components` drops the records of cards it resamples with
`memory::LkiStore::retain`, an additive public method of `memory::lki` shipped by #85 FP-083 (no state hash, replay or
session format change), so a consistent context never fails on LKI (docs/DECISIONS.md "#85 FP-083 — LKI of resampled
cards is dropped via LkiStore::retain"). No existing method, type, state hash,
replay format or session format changes.
Why: REQ-API-004 and SRS 13.2 list `forkMatch` on the engine interface; this unit does not own `api/` or `memory/`
(R1, R2), so it delivered the procedure in `fork/` (docs/DECISIONS.md "#85 FP-083 — A component-level fork instead of
facade wiring").
Consumers affected: `api/engine.rs` (trait, `RulesEngine`, `World`, `Session`) (`memory/lki.rs` no longer: its
`LkiStore::retain` shipped with #85 FP-083), any other
`IRulesEngine` implementor (`ReplayRecorder` delegates and must decide how a forked session records), and the FFI, .NET
and WebAssembly bindings, which wrap the method later.

Resolution (#347): `ForkOptions` also carries `unknown_card_prior: UnknownCardPrior` (default empty).
`ReplayRecorder` delegates without recording search sessions. A determinized session uses a new optional
`forkRoot` key in the session envelope, absent on ordinary saves. It addresses an immutable sampled state
in the same engine. Only subsequent actions are replayed. The original session, its submitted decks, seed,
answers and rewind snapshots are unnecessary. No existing replay or network state hash changes.
Binding spelling: `forkMatch(session, {determinizeFor?, forkSalt?, unknownCardPrior?: {lists: {PLAYER_n: {cardDefId: count}}}})`.

## CR-026 — PayState and state-checked auto-tap (REQ-API-002, REQ-CAST-001, REQ-CORE-005)
Requested by: #292 FP-182   Kind: breaking (request sequence for opt-in hosts)   Status: open

Change: select option (b) of #292. Keep the PAY_COSTS payload and all canonical and wire
encodings. Add three provided methods to `casting::PayState`:

- `fn mana_sources(&self, player: PlayerId) -> Vec<ManaSource>` returns preview entries in
  stable rank order, default empty (pool-only preview).
- `fn mana_output_count(&self, player: PlayerId, source: ObjectId, ability_id: &str) -> usize`
  returns the current number of selectable outputs, default one. Indices follow the entry's
  `outputs` order. A zero count or an unrepresentable last index makes the activation unavailable.
- `fn activate_mana_ability_with_output(&mut self, player: PlayerId, source: ObjectId,
  ability_id: &str, output: usize) -> Result<ManaActivation, PayError>` follows the activation
  and removal contracts of CR-016. The default delegates index zero to `activate_mana_ability`
  and rejects any other index without mutation. Multi-output hosts override both output methods.

Walk each answer's activations in order on the scratch state, checking availability after each
prior activation. For each still-available activation with multiple outputs ask its controller
CHOOSE_OPTION_OR_VALUE, source the activating object, numeric range zero through count minus one,
timeout default zero. Validate SUBMIT_CHOICE_VALUE against that request. Single-output activations
use zero without a request. Replay the selected indices in the dependency probe and real
activations, including on cancellation. CR-015's next payment request follows these choices.
The reversal rules of CR-016 and CR-017 stay unchanged.

Add `mana::preview_auto_tap_on<S: PayState>(state: &S, player: PlayerId,
cost: (ObjectId, &ManaComponent), max_solutions: usize) -> Vec<AutoTapSolution>`.
The stack object identifies the spending purpose. Take the first MAX_SOLUTIONS ranked raw
solutions independently of the requested limit. On a fresh clone per solution require every
activation to be offered initially and available at its turn, the output to be selectable and
the activation to succeed. Require the resulting pool and payment plan for the final purpose
to match the preview. Return the first `max_solutions` survivors in the original order.
This conservative bounded prefix may omit payable alternatives. For unchanged deterministic
state the answer sequence above followed by plain payment spends exactly the planned units.
CR-019 still limits this promise to mana. CR-018's raw solver remains available with its
original conditional guarantee.

Why: a selectable output and changing availability must survive submission to the actual
payment window. Option (a) would change every PAY_COSTS encoder, validator and binding even
for one output. Option (c) would still conflate different choices for one ability id.

Consumers affected: casting, mana, future host and inspection API (#82), clients and replay
logs for hosts opting into multiple outputs. Existing hosts, single-output answers, pool-only
payments and their golden replays retain the existing sequence.

## CR-027 — `zones::OutsidePool` for dungeon cards (REQ-SBA-001, REQ-SUB-003)
Requested by: #215 FP-159   Kind: additive   Status: open

Change: append `Dungeon` to the non-exhaustive `OutsidePool` enum with canonical tag 6.
Existing pool order and tags 0 through 5 stay unchanged. A dungeon card outside the game
belongs to its owner's pool by `CardId`. Reentry creates a fresh command-zone object.

Why: removing a completed dungeon (CR 704.5t, 309.7) must preserve the card for a later
venture (CR 701.49c). Retiring the card would prevent choosing it again.

Consumers affected: zones, the dungeon state-based action and venture. Existing states
encode identically. The action and venture wiring follow separately under #215.

## CR-028 — Compiled card database and detailed coverage (REQ-ING-013, REQ-ING-014, REQ-API-002)
Requested by: #100 FP-098 and #336 FP-195   Kind: breaking   Status: open

Change: replace the placeholder `api::CardDatabaseArtifact` struct by an enum. Existing
struct literals become `CardDatabaseArtifact::InMemory { database_version, cards }` with
the same per-card registration policy. Add a compiled variant holding a validated,
immutable database. Construct it from client-supplied bytes via
`CardDatabaseArtifact::from_bytes`, or use `from_signed_bytes` with a client verifier.
Keep `IRulesEngine::register_card_database` object-safe and its signature unchanged.
Replay recording reads submitted definitions through `CardDatabaseArtifact::cards()`.

The v1 .fpdb envelope binds a deterministic payload to a SHA-256 digest. The payload
includes a SHA-256 Merkle root over definitions sorted by cardDefId, token records,
rules vocabulary, behavioral suites, provenance for computing coverage and a coverage
summary. Optional client signatures cover the payload digest. The host supplies a
verifier for signed inputs. Reject malformed, noncanonical, incompatible, truncated or
inconsistent packages. Treat every definition and test as untrusted even after signature
verification. Stage compiled registration atomically and reproduce support evidence
before changing the registry or setting database_loaded.

Extend `CoverageReport` with a detailed breakdown by format and set, native-effect
usage, ranked residue patterns and partial-card gaps. Existing totals remain available.
The report is cloneable but no longer Copy. Recompute coverage after overrides.

Why: the old pair of fields cannot carry provenance, integrity, tests or coverage.
A host-only file loader would lose this evidence before the engine could validate it.
The engine continues to perform no file I/O.

Consumers affected: registration, replay recorder, support reports, artifact writer,
bindings and their tests. Ban lists remain external versioned format data.

## CR-029 — Facade domain events and shared answer codec (REQ-NET-004, REQ-API-005)

Requested by #341 and #343. Additive for callers. Implementors and consumers constructing
or exhaustively matching public event types need an update.

Add `StepResult.domain_events: Vec<EngineDomainEvent>`, projected for the authenticated
acting seat on submit, timeout and concession. The host selects a viewer for broadcast
with `IRulesEngine::get_domain_events(session: MatchSessionId, viewer: Viewer) ->
Result<Vec<EngineDomainEvent>, ApiError>`. This returns only the most recent successful
step, or the opening delta for a new match. Project against that same committed view.
A host-issued action without an acting seat returns the spectator projection. Keep the
existing trusted `events` and `pending` fields for server-side consumers only. Never
serialize them to players via a binding. Unknown or hidden object IDs are withheld.
New domain event variants cover choices, zone changes, spells, abilities, stack
resolution, combat, life, counters, and disclosures alongside the CR-022 events.
Derived deltas are excluded from hashes, save files and replays.

Apply CR-023 with a single answer schema and conversions. Keep legacy session field
names in snake_case and replay fields in camelCase, including their distinct strict
decoders. No version bump, session migration or change to existing replay hashes.
Replay exports include the hashes of definitions instantiated during play.

Why: trusted executed batches expose private identities and omit actions outside the
event bus. A single acting-seat stream cannot safely serve every recipient. Two
separately maintained answer schemas can drift when the choice protocol grows.
Consumers: RulesEngine, ReplayRecorder, native and browser bindings, player clients.

## CR-030 — Format options and replayable sandbox commands
Requested by: #212 FP-158 and #345 FP-200   Kind: additive wire fields and new action   Status: accepted

Apply CR-024. Add independent FormatConfig flags freeGraveyardReorder and
allowEngineUndo (both false when absent and omitted when false). Include enabled
options in the format hash. Gate rewind before executing it. Add a Sandbox action
carrying the request JSON to replay logs and persist the sandbox flag and ordered
edits in saved sessions. Existing matches without sandbox activity keep their
wire representation. Expose request serialization for bindings. Add a default
priority checkpoint hook to HeartbeatHost for applying pending sandbox edits
before collecting legal actions.

Why: the engine re-executes the current turn at each decision, so an edit to a
temporary projected state alone disappears. Both format switches belong to the
match settings and must survive serialization.
Consumers: FormatConfig constructors, RulesEngine, ReplayRecorder, bindings and
replay readers.

## CR-031 — Negotiated shortcuts through the facade (FP-194, REQ-API-002, REQ-LOOP-001)

Add `IRulesEngine::propose_shortcut(session, player, sequence: Vec<(PlayerId,
ChoiceResponse)>) -> Result<StepResult, ApiError>`. The priority holder proposes
a bounded sequence of concrete choices. Other seats answer the resulting
`ShortcutResponse` through submitAction. Each proposal advances the request
counter. Fast-forwarded answers use the ordinary validation and event path.

Add a `ReplayAction::ProposeShortcut { player, sequence }` variant and an optional
`shortcuts` list of proposals indexed by answer count to session saves. Omit the
list for ordinary games to preserve existing bytes. The shared binding takes
`proposeShortcut(session, player, [{player, response}, ...])` with the existing
submitAction response schema.

The loops protocol lacked a match entry point. Consumers include facade
implementors, the replay recorder, replay codec and loaders, native and browser
bindings, and clients matching all replay actions.

## CR-032 — Scheduled turn effects and controlled choice routing (#275, #276, #277, #278)

Requested by FP-177–180. Additive for existing callers. REQ-TURN-002, REQ-TURN-003,
REQ-CORE-004, REQ-DSL-009, REQ-DSL-013.

Add scoped access to the installed TurnScheduler in ChoiceContext during a segment,
including a way to execute a turn effect with mutable access to both scheduler and choices.
Add scheduler entry points for DSL skips and choice-aware turn selection. Route regular and
planned turns through the same driver and stop priority after a turn or combat termination.
Add authenticated ChoiceSession submission, controlled session construction and routed
pending requests. Keep legacy unscoped sessions available for trusted replay. Add
Knowledge::project_controlled for the union of in-game visibility, excluding outside cards.
Expose end-turn support through an optional NativeHost hook and register version 1 natives
for extra turns, phases and steps, skips, ending the turn and ending combat alongside the
existing restart and player control natives.

The scheduler lives outside the host during a turn. Resolvers need access to the actual
mutable plan, and a controlled player must remain the subject of their controller's decisions.
Consumers include the priority heartbeat, replacement bus, match facade, native registry,
view builders and interactive clients. No new response variant or event tag is required.

## CR-033 — Persistent copy status (FP-156, REQ-SBA-001, REQ-CORE-002)

Requested by #210. Add ObjectMarkers lifecycle methods for spell copies, card copies,
prepared card copies and permanent spell copy resolution. Store status by CardId, with
prepared exemption scoped to the exile ObjectId and prepared source ObjectId. Retire on
ceasing. Encode the extended marker block with a reserved impossible copy-link count
(u64::MAX) before the ordinary links and ordered status collections. Preserve the old
encoding when no status exists. Keep SbaEnvironment copy answers for legacy fixtures
only, subordinate to authoritative engine status.

Why: residency-scoped flags lose the copy on an unrelated zone change.
Consumers: event state, copy hosts, SBA registry, deterministic hashes.

## CR-034 — Exact scenario setup and live choices (REQ-TEST-001, REQ-EVENT-001)

Requested by #113–117 and #281. Additive for hosts and existing scripts.
Allow one leading script directive with answer type SETUP and no expect. A new
default ScenarioHost::build_with_setup rejects unsupported initial directives and
otherwise forwards to build. StateHost supports initial transient markers, SBA
inputs and attachment event batches. Directives never answer a player choice.
The LIVE format resumes the game at the authored turn segment. Response payloads
use the API response fields, with scenario aliases in ID positions. Each removed
attachment link adds an UNATTACHED event naming attachment and host.

These inputs let the regression suite exercise real procedures with no scripted
timeouts or post-setup state mutations. Existing formats retain single-heartbeat
execution. Consumers are the scenario decoder, StateHost and xtask pzl.

## CR-037 — Live replacement field bindings (#113)

FP-111. REQ-EVENT-001, REQ-EVENT-002, REQ-DSL-009. Additive interpretation of
the existing filter and MODIFY_EVENT fields. No event discriminants change.

* A zone destination filter HAND_OR_LIBRARY accepts either. The affected player's
  optional command-zone redirect uses overrides614_5. Declining it suppresses it
  for the current event shape. A destination change permits a new decision.
* For ENTERS, controller CONTROLLER installs the source controller, copyFrom
  SOURCE copies the replacement source, and counterKind plus amount stages
  counters. The controller filter OPPONENT reads the projected controller.
  COUNTERS_PUT multiply scales the resulting counter event.
* DRAWN filters.player CONTROLLER scopes a replacement to its controller.
  drawSelection LAND_OR_NONLAND chooses the category before revealing to a
  matching card. dredge takes the positive mill count and requires that many
  cards in the library. Replaced draws do not generate DRAWN events.
* Competing replacements use SELECT_REPLACEMENT in stable source and ability
  order. A selected optional effect requests YES or NO before it is consumed.
  Text choices use SUBMIT_CHOICE_VALUE.

These bindings allow a single synthetic ability definition to drive live play,
replay and scenario tests. Consumers include the match host and the replacement
and trigger adapters.

## CR-035 — Search-window casting and reveal mana (REQ-CAST-001, REQ-DSL-014)

Requested by #114 and #321. Additive, preserves existing choice tags and serialization.

A self CAST_PERMISSION with from = ["LIBRARY"] and duringSearch = true supplies an
INITIATE_CAST action with cast mode SEARCH to the searching player in a private
PRIORITY_ACTION request. Passing continues the search. The nested cast uses the
usual cost, activation and rollback protocol.

A tap mana ability may use NATIVE_EFFECT id native.mana.reveal_top version 1 with a
single colored mana symbol in mana and a nonnegative integral life amount. Each
player reveals their top card. The activating player produces that mana and gains
that much life per nonland revealed. Each player draws their revealed card. These
library actions require the durable mana subtransaction on a failed cast.

Consumers are the live casting host, scripted scenario runner and choice clients.

## CR-036 — Face status of merged components (FP-114, REQ-OBJ-002)

Requested by #116. Extend the private Permanent composite representation with
an ordered set of face-down component CardIds. Encode component orientations
for merged permanents with hidden components by prefixing the ordered card-id
list with the impossible collection count u64::MAX, followed by the card-id
list and the ordered set. All other states keep their existing bytes.
Only the top card determines the permanent's face status. Expose no hidden
component identities to clients.

Why: merging two objects currently loses the lower component's orientation.
Consumers: merge, layer evaluation, state hashing, player view, scenario host.

## CR-038 — Combat declarations and grouped trigger bindings (#115, #317, #318)

Requested by FP-113 and FP-185/186. Additive for callers except exhaustive event-field matches.

* After attack selection, use SELECT_OBJECTS_FROM_ZONE for each optional band before
  paying attack costs. Empty selection finishes. Add a default BlockState hook returning
  the attacked band for a blocked attacker (by default just that attacker). Expand only
  after legal declaration and costs. Encode announced bands in combat state when present.
* Add EventField::Objects for ONE_OR_MORE object bindings. A single-object match in
  ordinary mode retains EventField::Object. Track the first transition to blocked in
  each combat separately from subsequent blocker pairs.

Consumers are the live host, combat solver, trigger interpreter, scenario runner and replay.
Existing client answer schemas and no-band match formats are unchanged.

## CR-040 — Heartbeat observation and scripted stack chains (#331, #118)

Requirements REQ-LOOP-001, REQ-TEST-001. Extend HeartbeatHost with optional
loop projection, configuration and halt notifications. Uninstrumented hosts
retain their existing settlement limit. A repeated mandatory position ends
the game with the existing draw reason. A budget pause publishes the existing
EngineFaultEvent with STEP_BUDGET_EXCEEDED and no game result. A pause has
no pending decision. No ordinary replay or hash field changes.

Extend scenario SETUP with repeat {source, count?, unless?, kMax?} for an
abstract stack ability which reinstalls itself with a fresh id until its
remaining count runs out or the optional alternative is taken. Supply the
usual priority passes and YES_NO answers. Alternatively use shortcut
{proposer, passes} to negotiate priority passes with SHORTCUT_RESPONSE.
Observations include MANDATORY_LOOP, STEP_BUDGET_EXCEEDED, CHAIN_COMPLETE
and SHORTCUT_SHORTENED (passes executed). Consumers are the turn engine,
client facade, and scenario runner.

## CR-041 — Native invocation journal and usage breakdown (#302)

Requested by #302 FP-183 for REQ-DSL-015, REQ-API-005 and REQ-ING-013.

Add an ordered native invocation journal to GameState and ReplayLog. Each entry
is the existing NativeRecord (id, version, params). Empty journals are omitted
from saved state, state hashes and replay bytes. Nonempty journals contribute a
dedicated state-hash leaf. Validate all recorded keys against the built-in
registry before replay, including when requesting only a prefix. Expose
NativeError through ReplayError. Full replay checks the reconstructed journal.

Add per-key counts, the number of definitions scanned and the strict integer
target result to the coverage breakdown alongside nativeCards and nativeEffects.
The fraction is nativeCards over definitions scanned. This is informational
and never changes support status.

## CR-042 — Live layer inputs and characteristic values (#241, #245)

Requested by FP-167 and FP-169 (REQ-LAYER-001, REQ-NFR-006). Additive.
Add a default `ObjectWorld::eval_value_with_view(expr, object, &EvaluatedView)`
with the same fallback as LayerEnvironment. GameEnvironment, SourceEnvironment
and the entering-permanent projection forward the layer-major snapshot.

Add default `layer_inputs()` to ObjectWorld and LayerEnvironment returning
`Option<(&Zones, &Permanents, &ObjectMarkers)>` (default None). Live boards
supply their containers. Each container marks its mutation cause in derived
cache metadata. LayerCache synchronizes those marks before every read, so
separate caches need no shared mutable ownership. Other inputs still require
explicit invalidation. Existing caller implementations remain valid. No
state encoding, equality, replay or public player projection changes.

## CR-043 — Structural mana production and entry modification markers (#249, #252)

REQ-ING-009, REQ-DSL-009, REQ-TEST-001. Add a typed projection on
`NativeEffectAST` for the existing `native.mana.add` version 1 wire form.
The `mana` parameter is a nonempty sequence of WUBRGC symbols in braces,
`amount` is a positive integer defaulting to one, and `player` defaults to the
controller. The conditional reveal producer from CR-035 also has a typed mana
symbol. Only directly executable production counts toward mana ability status.
Produced symbols contribute to color identity even in delayed instructions.

The entry modification classifier reads `MODIFY_EVENT.set` structurally.
`controller: "CONTROLLER"` and `copyFrom: "SOURCE"` retain CR-037 meanings.
`backFace: true` means entering on the back face. The first applicable class
in controller, copy, back-face order determines a declared tier hint.
No new instruction discriminants or changes to opaque extension decoding.
Consumers include the DSL linter, ingest, synthetic library and live mana host.

## CR-044 — Trigger snapshots, occurrence selection and shared limits (#182)

Requested by FP-144, REQ-EVENT-002. Status: accepted for integration.

- Add StateTriggers::check_with_memory with the current turn and the same MemoryTable
  as event detection. Keep check as a single-turn standalone tracker.
- PendingTrigger gains an optional executable ability snapshot and alternative
  eligible event bindings for a one-shot delayed trigger. Direct constructors
  supply None and an empty list for synthetic triggers with no executable.
- Before ordering triggers, the controller selects among simultaneous matching
  occurrences using CHOOSE_MODES (one index, first eligible on timeout).
- PlacementEnv gains a default whole-target predicate. Placement searches for
  a legal default and rejects illegal combinations.

The registration may be consumed before resolution. Keeping executable data and
alternatives on the pending trigger avoids a second lifetime-bound lookup.
Consumers: stack placement, heartbeat, resolver, API host and test fixtures.
No additional choice wire types.

## CR-045 — Live keyword actions and proposed DSL extensions (#327, #329)

For REQ-DSL-014 and REQ-DSL-015, add a default-rejecting keyword action hook to
NativeHost. The built-in registry routes supported version-one action, damage,
attachment and mana operations to this hook. Existing turn and custom native
hosts need no changes. Parameters are interpreted as selectors in the resolving
context. Choices use the active choice session and native calls retain their
existing replay journal representation.

Proposed next DSL minor (pending version owner): add HistoryQuery variants for
battlefield-to-graveyard permanent counts and discard this turn, UNBLOCKED and
SAME_NAME predicates, a minimum totalPower expression on TAP_OBJECTS, an
as-enters instruction sequence for DEVOUR and a pairing operation for SOULBOND.
Also propose player attachment and detach, named discard, life/zone/value/text
exchange, regeneration shields, nonlibrary searches, face-down pile shuffling,
vote counts, amass subtype, dungeon quality and repeated connive. Old readers
must reject rather than misinterpret unknown operations. Until adopted, partial
fits should use existing expressible operations or report unsupported inputs.

## CR-050 — Nested card copy casts and retained stack proposals (#334)

REQ-CAST-003, REQ-DSL-015, REQ-CORE-006. Add an optional NativeHost
procedure for native.copy.cast_copy_of_card version 1. Its objects selector
identifies the cards to copy and withoutPaying selects the free casting
procedure. The default host rejects unsupported invocations. Reuse the
existing announcement, payment, replacement and replay procedures.

Retain chosen modes, cost choices and division on stack entries through
copy and retarget operations. Encode nonempty additional decision data
in the canonical stack projection. Existing unmodified proposals keep
their byte representation. The session envelope and answer types are
unchanged. Consumers include the engine, native registry and replay checks.

## CR-047 — Registered dungeon rooms and exits (#334, #215)

REQ-SUB-003, REQ-SBA-001, REQ-API-002. Additive. For a DUNGEON
definition, the first face's DUNGEON_LAYOUT keyword instance carries a
`rooms` parameter, an ordered array of objects with a string `id` and
an array of string `exits`. The id of the first room identifies the
entrance. Validate the graph as a DungeonLayout keyed by cardDefId.
A TRIGGERED ability on that face with abilityId matching a room id
is that room's ability. The face's name and subtypes are eligible
qualities for a restricted venture.

Each registered layout supplies one card per player outside the game.
Include these definitions in the session catalog at match creation.
Existing registration, binding, hashing and save formats carry all room
data, including unchosen paths. Definitions without a layout supply no
dungeon. No new wire fields or instruction discriminants.

## CR-049 — Identify recipients of an announced division (#334)

REQ-CAST-001, REQ-DSL-010. Add a provided method
`CastState::division_slot(&self, &CastRequest, &Proposal) -> Option<usize>`.
The default `None` retains division among distinct targets across all slots.
For a divided damage instruction addressed to one target group, the live
host supplies its zero-based position in `Proposal.targets`. CR 601.2d
applies to that group alone. Other targets receive no allocation. The
procedure continues to record each share against its chosen recipient
and rechecks legality on resolution under CR 608.2b.

Existing implementors remain source compatible. No choice schema changes.

## CR-052 — RuleModification: host rule parameters and live queries
Requested by: #121 FP-119 and #334   Kind: additive   Status: open

Change: define the interpretation
of the existing RuleModification params map at the SRS §14.4.3 owners.
Use the existing players selector and uppercase action convention.
Unknown parameter sets confer no new behavior. No new discriminants.

* SKIP with step DRAW omits the entire step before its beginning (CR 614.10).
  The turn host can answer this query immediately before the step.
* MANA_RULE with action KEEP_MANA preserves unspent mana at step and phase
  boundaries (CR 106.4).
* LIFE_RULE with action CANT_GAIN_LIFE or CANT_LOSE_LIFE forbids that
  change. DRAW_RULE with action CANT_DRAW or a nonnegative integer
  maxPerTurn limits individual draws (CR 101.2, 119.8, 121.2b).
* ZONE_RULE with zone GRAVEYARD and action LOSE_ABILITIES suppresses the
  affected players' graveyard card abilities there (CR 113.6).
* WIN_LOSE_RULE with action CANT_LOSE prevents state-based game loss.
  Pass immunity to the SBA registry through its environment. CANT_WIN
  cannot prevent victory as last player remaining (CR 104.2a).
* PAYMENT_METHOD uses existing method labels or keyword ids. Optional
  spells selector restricts the grant. STATION_SUBSTITUTE names a
  characteristic POWER or TOUGHNESS, with optional creatures selector
  for the tapped creature (CR 702.184c).

The rule's lifetime and player scope continue to come from pass B.
These parameters do not change keyword-specific payloads.

CR-052 adapter signatures (additive defaults). TurnHost::skip_draw_step
(&self, active: PlayerId) -> Result<bool, Interrupt> defaults to Ok(false).
SbaEnvironment::cannot_lose(&self, player: PlayerId) -> bool defaults to
false, backed by the per-pass set `StoredSbaEnvironment.cannot_lose: BTreeSet<PlayerId>`. To keep damage
and derived life changes distinct, CharacteristicsProvider::prohibits_life_change
(&self, player: PlayerId, delta: i64) -> bool defaults to false. Query the
same pre-batch view when life loss is a consequence of damage.

Why: REQ-DSL-008, REQ-DSL-009, REQ-DSL-013, REQ-TURN-003 and REQ-EVENT-001
require the designated procedures to consult the live rule set. Indexing
a rule alone leaves those procedures unable to apply it.

Consumers affected: fineprint-core layers, API host, turn sequencer,
SBA registry, events, memory, casting, activation, payment and resolution,
Rust callers constructing StoredSbaEnvironment, DSL authors, and the
xtask query guard. Existing wire fields and bindings remain unchanged.

## CR-051 — ModeAST optional additional cost (#334, #219)
Requested by: #334   Kind: additive   Status: open

Change: add `ModeAST.cost: Option<Vec<CostAST>>` encoded as the optional
`cost` member of a mode. When present it is a nonempty array in the
existing cost grammar. Absence omits the member and preserves the existing
encoding. A selected mode adds its cost once per selection. The labels in
`CHOOSE_MODES.mode_costs` follow original mode order, including an empty
string for a mode without a cost when another has one.

Why: REQ-DSL-005, REQ-DSL-007, REQ-CAST-001 and the SRS CHOOSE_MODES
contract require distinct costs on modes. SPREE and TIERED signal these
costs through modeCosts but the existing mode definition cannot carry them.

Consumers affected: DSL parser and serializer, Rust struct literals (set
`cost: None` for old fixtures), announcement and payment, support checks,
and clients displaying mode labels. Older strict readers reject the new
member. Existing choice and replay envelopes stay unchanged.

## CR-054 — Interactive cost selection during payment and activation (#334)
Requested by: #334   Kind: additive   Status: open

Change: add default `PayState::pay_cost_item_with_choices(&mut self, ctx:
&mut ChoiceContext<'_>, player: PlayerId, stack_object: ObjectId, item:
&CostAST) -> Result<Result<ManaActivation, PayError>, Interrupt>` delegating
to `pay_cost_item`. Add default `ActivateState::choose_reductions(&self, ctx:
&mut ChoiceContext<'_>, req: &CastRequest, stack_object: ObjectId, proposal:
&Proposal) -> Result<Vec<ReductionStep>, Interrupt>` delegating to
`reduction_order`. Propagate decisions through the transaction using the
existing choice protocol and preserve rollback of failed payments.

Why: REQ-CAST-001 and REQ-DSL-007 require the paying player to choose
eligible objects and hybrid reduction halves. Availability can change in
the mana window, so selection needs the live state and choice context.

Consumers affected: casting, activation, live host, and test hosts. Existing
hosts inherit deterministic defaults. No new serialized fields or variants.

## CR-055 — PlayerRules: asymmetric influence and multiplayer sessions
Requested by: #124, #125, #126   Kind: additive   Status: open

Change: add `PlayerRules::seat_ranges: Vec<Option<u32>>` (`seatRanges`, omitted
when empty and defaulting to empty). An empty list uses `rangeOfInfluence`
for every player. A nonempty list must have one entry per submitted deck in
seat order, with null meaning unlimited. Keep `api::SUPPORTED_SEATS = 2`
as the minimum. Accept seat counts within the configured min/max up to
`api::MAX_SEATS = 32`. Add `format::multiplayer() -> FormatConfig` with id
`multiplayer`, 3–32 seats, free first mulligan and multiple defenders.
Existing constructed presets stay two-player. Existing concession and timeout
actions may now return a pending choice when more than one player remains.
Retain original seat IDs, including departed players, for views and replays.

Why: REQ-FMT-001, REQ-TURN-001/002, REQ-FMT-003, REQ-API-002 and REQ-SUB-003
require multiplayer configuration, first draw, priority and continued play
after a loss. Different seats may have different influence distances.

Consumers affected: Rust struct literals add `seat_ranges: Vec::new()`.
Bindings, clients, replay and setup use the same format JSON. Older strict
readers reject the optional member. Existing two-seat encodings are unchanged.

## CR-056 — SessionWire: replay nonterminal losses (#125)
Requested by: #125   Kind: additive   Status: open

Change: add `departures: Vec<(usize, usize, TerminalWire)>` to the private
session save envelope. Entries contain the preceding answer count, preceding
sandbox edit count and existing concession or timeout loss record, in execution
order. Default to empty and omit when empty. Keep final game-ending concessions
and timeout losses in the existing `terminal` field. Reject out-of-order,
duplicate and unknown-seat entries. Replay reconstructs departed player state.

Why: REQ-FMT-003 and REQ-API-002 require continuing after a seat leaves a
multiplayer session, including after restoring the pending decision.

Consumers affected: session serialization, load validation and fork roots.
Existing two-player saves retain identical bytes. Older strict readers reject
saves with nonterminal departures. No public replay action changes.

## CR-057 — PayState choices inside mana activation and payment methods (#334)
Requested by: #334   Kind: additive   Status: open

Change: add default `PayState::activate_mana_with_choices(&mut self, ctx:
&mut ChoiceContext<'_>, player: PlayerId, source: ObjectId, ability_id:
&str, output: usize) -> Result<Result<ManaActivation, PayError>, Interrupt>`
delegating to `activate_mana_ability_with_output`. Add default
`PayState::apply_payment_method_with_choices(&mut self, ctx: &mut
ChoiceContext<'_>, player: PlayerId, stack_object: ObjectId, offer:
&PaymentMethodOffer, objects: &[ObjectId], remaining: &ManaComponent)
-> Result<Result<ManaComponent, PayError>, Interrupt>` delegating to
`apply_payment_method`.

Why: REQ-CAST-001, REQ-EVENT-001, REQ-CORE-005. Replacement effects
on a mana ability or a payment method can require an affected player's
choice. Suspend at that choice once. Preserve its outcome when computing
durable dependencies and committing the activation in its nested checkpoint.

Consumers affected: casting, activation, live payment adapter. Existing
hosts retain deterministic defaults. Choice envelopes and saved answers
do not change.

## CR-058 — Commander deck designations and community rules (#127–129)
Requested by: #127, #128 and #129   Kind: additive   Status: open

Change: add DeckSubmission.command_zone (commandZone, Vec<String>, default
empty, omitted when empty). Each id selects one physical card already counted
in main. Use one or two commanders. Oathbreaker uses consecutive leader and
signature pairs. Add CommanderRules.non_cr (nonCR, bool, default and omitted
false). Add format::commander(), brawl(), community::oathbreaker() and preset
lookups commander, brawl and oathbreaker. Default CardCatalog::definition
returns None unless full CardDefinitionDSL is available. Add deck issue
codes INVALID_COMMANDER and COLOR_IDENTITY. Existing commanderDamageTaken
uses CARD_<n> physical card keys. Threshold zero disables that loss condition.

Why: REQ-FMT-002 and REQ-FMT-005 require explicit leadership, pregame identity
validation, persistent tax and damage accounting, and a marked community module.
The same main list can have multiple legal command-zone configurations.

Consumers affected: engine setup, format validation, replay and saves, clients,
test decks and bindings. Add empty command_zone to Rust literals and false
non_cr to existing commander settings. Older strict readers reject new fields.
Existing nonvariant decks and saves retain their serialized bytes.

## CR-060 — Advertise supported client modes (#132)
Requested by: #132   Kind: additive   Status: open

Change: add format::ALL_PRESET_IDS listing every playable preset, keeping
PRESET_IDS as the existing two-seat list. getFormats returns all supported
presets. Add optional commandZone string arrays to .NET and TypeScript Deck
models per CR-058. Add optional byFormat mappings to the local demo pack.
Each value is an array of named decks for the corresponding format. Clients
without a matching entry fall back to the original decks array.

Why: REQ-NFR-003 requires choosing multiplayer and Commander presets from
every client, with compatible decks and no change to default duel setup.

Consumers affected: shared bindings, .NET and TypeScript models, demo-db,
CLI, C, .NET and web clients. Existing JSON payloads remain valid. Old hosts
may ignore the new pack metadata. No engine rules are changed.

## CR-061 — Per-effect damage allocations and linked token creation (#334)
Requested by: #334   Kind: additive   Status: open

Change: add CastState::division_groups(&self, req: &CastRequest, proposal:
&Proposal) -> Vec<(Option<usize>, u64)> defaulting to the existing single
slot and total hooks. Add CopyState::division_slots(&self, id: ObjectId)
-> Vec<usize> defaulting to empty (legacy all-recipient behavior).
Proposal.division retains its existing type, concatenating the groups in
instruction order, one share per chosen target per occurrence. The slot
sizes delimit the groups. Each uses its own existing division prompt.
Add TokenHost::remember_tokens(&mut self, source: Option<ObjectId>, key:
&str, tokens: Vec<ObjectId>) -> Result<(), ChoiceError> defaulting to an
unsupported-operation error. Accept a nonempty string rememberAs in
CREATE_TOKEN modifiers and CREATE_COPY_TOKEN except to link resulting IDs.

Why: REQ-CAST-001, REQ-CAST-003 and REQ-DSL-010 require independent
allocations for overlapping effects and remembering actual created objects.

Consumers affected: casting, copy, trigger and token hosts and canonical
proposal hashing. Single-division answers and saves remain unchanged.

## CR-062 — Shared turns for Two-Headed Giant (#134)
Requested by: #134   Kind: additive   Status: open

Change: expose format::thg::preset() and preset id two-headed-giant.
Use existing players.teams = 2 and sharedTeamTurns = true with four
seats, paired in seat order. The first seat of each pair represents its
team on the turn clock and in combined combat declarations. Both players
receive priority prompts and have individual resources except shared
life (30 initially) and poison (15 loses). Store a reserved internal
twoHeadedGiant flag in player designations for replay and state hashing.
Share hands within each team only. Starting player selects the first team.

Why: REQ-TURN-002 and REQ-SBA-001 require team turns and team loss checks.

Consumers affected: format selection, player mutation, turn scheduler,
combat, redacted player views, match result and state-based actions.
Existing non-team formats and wire layouts are unchanged.

## CR-063 — Opponent queries in team formats (#134)
Requested by: #134   Kind: additive   Status: open

Change: add InterpEnv::opponents(&self, first: PlayerId, second: PlayerId)
returning bool. The default implementation compares player IDs for
inequality. Hosts with teams also exclude the player's teammates.

Why: REQ-DSL-003 and REQ-TURN-002 require opponent references and
history conditions to distinguish teammates from opponents.

Consumers affected: live interpreter, static queries, EachOpponent and
opponent damage checks. No serialized state or schema changes.

## CR-064 — Supplementary command decks (#135, #136)
Requested by: #135, #136   Kind: additive   Status: open

Change: register optional planechase and archenemy formats. Within these
presets only, commandZone on DeckSubmission lists supplemental card IDs
outside main, in deck order before shuffle. Planechase requires a planar
deck per player. Archenemy uses the first seat as the archenemy, with a
scheme deck. Other seats have no supplementary deck. Use ROLL_PLANAR_DIE
and the face-up plane ID for a roll. Register CHAOS_ENSUES, SCHEME_SET
and PHENOMENON_ENCOUNTERED as trigger events on the corresponding
command cards, and PLANESWALKED with prior-state matching on departure.

Why: REQ-OBJ-002, REQ-SBA-001 and REQ-EVENT-002 require supplementary
cards with separate hidden order, public command objects and live triggers.

Consumers affected: format validation, DSL event readers, game startup,
host actions, trigger dispatch, client deck packs and replay. Existing
presets and submission wire shapes stay unchanged. Older engines reject
the new format IDs and event names.

### CR-064 event encoding clarification
The supplementary events are values of the existing event filter
`variant`. CHAOS_ENSUES uses ROLLED_DIE, and SCHEME_SET and
PHENOMENON_ENCOUNTERED use DESIGNATION_GAINED for the face-up
designation. This preserves the closed EventKind set. Add Planeswalk to
SourcelessKind and SourcelessAbility for the inherent roll trigger.

## CR-059 — Announced sacrifice choices for Offering and Emerge (#329)
Requested by: #329   Kind: additive   Status: open

Change: add a default `CastState::choose_cost_objects(&mut self, ctx:
&mut ChoiceContext<'_>, req: &CastRequest, stack_object: ObjectId, costs:
&CostChoice) -> Result<(), Interrupt>` returning success without further
questions. Invoke after choosing costs and before selecting targets in
the announcement transaction. Use the existing object selection and
replay envelopes. Preserve selected identities for cost reduction and
the later payment, subject to rollback.

Why: REQ-DSL-014 and REQ-CAST-001 require the caster to choose the offered
or emerging sacrifice before locking the cost and to sacrifice exactly
that permanent during payment.

Consumers affected: casting announcement and live API host. Other
CastState implementations inherit the default. No wire schema change.

## CR-065 — Shared turns with asymmetric teams (#136)
Requested by: #136   Kind: additive   Status: open

Change: in the archenemy preset mark the first player with a reserved
archenemy flag and the other seats with an archenemyTeam flag. Each
active team takes one turn, with its first remaining seat representing
the active player in the turn clock and collective combat declarations.
Each seat keeps its individual life, counters and hand.

Why: REQ-TURN-002 and REQ-OBJ-002 require separate schemes and
shared turns without sharing a life total.

Consumers affected: format selection, game initialization, scenario host,
turn ordering, opponent predicates and combat. Existing designation
serialization already covers these flags and other formats are unchanged.

## CR-066 — Optional digital actions and format (#140, #141)
Requested by: #140, #141   Kind: additive   Status: open

Change: add preset "digital" to ALL_PRESET_IDS with digitalExtensions.enabled
and cardPolicy.allowDigitalOnly true. Register native.digital@1 under the
existing NativeEffectAST with params.kind one of CONJURE, DUPLICATE, SEEK,
PERPETUAL, DRAFT, SPECIALIZE, DOUBLE_TEAM, HEIST, INTENSITY or INCORPORATE.
Parameters select a definition, zone, predicate, object selector, pool, variants
or modifier per docs/EXT-DIGITAL.md. Boons use delayed triggers. Retain the
native invocation and existing choice protocol for replay. Include modified
physical definitions and intensity in state digests only when present.

Why: REQ-FMT-004 requires optional digital mechanics independent of CR.

Consumers affected: native registry, format discovery, deck validation, live
host, client demo generation and replay. No existing default changes.

## CR-067 — Optional Vanguard, Conspiracy and ante (#137, #138)
Requested by: #137 and #138   Kind: additive   Status: open

Change: expose vanguard, conspiracy and ante in preset discovery. The
first two read one VANGUARD or selected CONSPIRACY layouts from sideboard
using existing handModifier, lifeModifier and HIDDEN_AGENDA metadata.
A default no-op GameStartHost::before_shuffle(&mut self, choices:
&mut ChoiceContext<'_>) -> Result<(), Interrupt> allows private choices
before dealing. Use the existing TURN_CONSPIRACY_FACE_UP special action.
With FormatConfig.ante enabled, add zones.ante to redacted and omniscient
views, an array of AnteCardView { objectId, cardId, cardDefId, ownerId }
string records. Omit the array when empty. A separate public ante ledger
retains physical cards, independent of normal departures. Ante-only cards
use the ANTE_ONLY keyword marker and are refused outside ante.

Why: REQ-OBJ-002 and REQ-ZONE-001 require optional command layouts, private
agenda choices and an opt-in public ante zone without changing duel saves.

Consumers affected: setup and validation, all mode menus, view serialization
and live rules. No new response variants. Old strict readers reject the
optional ante view and unknown format ids.

## CR-069 — Optional Un-set layouts and actions (#139)
Requested by: #139   Kind: additive   Status: open

Change: register preset unset for ext.unset. DeckSubmission.commandZone
accepts supplementary Attractions and Contraptions, shuffled separately.
Resolve native.action.open_an_attraction, native.action.roll_to_visit_your_attractions,
and native.action.assemble_a_contraption at version 1 with empty parameters.
Event variants VISIT_1 through VISIT_6 on ROLLED_DIE encode lit-number
triggers. CRANK on DESIGNATION_GAINED denotes a selected crank.
Sector and sprocket choices use the existing option protocol. The existing
public permanent designation map carries text values under two optional
keys. `sector` is the chosen sector (`alpha`, `beta`, or `gamma`).
`sprocket` is the assigned sprocket (`1`, `2`, or `3`, each a string).
No public fields are added.

Why: REQ-OBJ-002 and REQ-SBA-001 require opt-in Attraction gameplay and
ordered sector designations. Existing formats keep their deck restrictions
and omit these keys.

Consumers affected: format discovery, clients, validation, native registry,
replay fingerprints, trigger projection and public views. Strict older
engines reject new format ids and native actions.

## CR-070 — Opt-in nested subgame sessions (#133)
Requested by: #133   Kind: additive   Status: open

Change: expose the `subgame` duel preset via preset lookup and ALL_PRESET_IDS.
Register `native.subgame.start@1` with no parameters and no declared layer or
rule changes. Permit it only in the opt-in format. Native resolution suspends
for child play. Child choices and concessions use the existing match request
sequence and departure log. Parent play resumes automatically after child
completion. Replay reconstructs the stack from those decisions.

Why: REQ-ZONE-002 requires independently playable nested games and completion
of the interrupted parent spell.

Consumers affected: native registry and frozen key tests, format discovery,
demo decks, session state and replay. No new choice or save wire variants.

## CR-068 — Companion selection and designation (#329)
Requested by: #329   Kind: additive   Status: open
Change: add optional `PlayerDesignationsView.companion: Option<String>` (revealed definition id)
and `companion_options: BTreeMap<String, String>` (owner-only pregame handle to definition id,
wire `companionOptions`). Omit absent and empty fields and accept missing fields. Use the
provided `GameStartHost::before_shuffle(&mut self, &mut ChoiceContext<'_>) -> Result<(), Interrupt>`
hook shared with CR-067. Reuse PREGAME_ACTION with bounds 0..1 and SPECIAL_ACTION COMPANION.
Why: REQ-NET-003 and CR 103.2b require an informed choice before shuffling while protecting
unrevealed sideboard identities. CR 702.139 makes the selected companion public.
Consumers affected: game-start hosts, state view builders, replay and client view consumers.

## CR-071 — Hand activation for augment (#139)
Requested by: #139   Kind: additive   Status: open

Change: register native.action.augment at version 1 with empty parameters.
An activated ability functioning in HAND with this effect reveals its
source on activation. Its sole target is a creature bearing the HOST
keyword marker. On resolution, join its source card underneath the
host as a component. Mark the resulting permanent augmented until it
changes zones. Restrict these cards and actions to preset unset.

Why: REQ-OBJ-002 requires opt-in layout handling. The execution convention
uses the external Unstable mechanics guide and the existing target,
payment and activation protocols.

Consumers affected: native registry, deck validation, live action
generation, target checks and combined permanent tracking. Engines
without this extension reject the new native id.

## CR-072 — Mandatory conspiracy card reveals (#137)
Requested by: #137   Kind: additive   Status: open

Change: add optional zones.agendaReveals to redacted and omniscient views.
Keys are wire player IDs. Each value is a list of public card definition
IDs in object order. Omit when empty. This contains the mandatory reveals
of still face-down cards on departure and game end, never linked names.

Why: CR 702.106e requires a public reveal even when the object immediately
leaves the game under CR 800.4a. The ordinary command zone can no longer
identify that card. REQ-OBJ-002 and REQ-CORE-004 apply.

Consumers affected: strict clients reading Conspiracy views should accept
the optional field. No new response variants or action schema changes.

## CR-073 — Keyword activation variants and contributor bindings (#329, #322)
Requested by: #329 FP-191 and #322   Kind: additive   Status: open

Change: Additive vocabulary within the existing
keyword, rule and event maps. No new fields on the enclosing DSL nodes,
choice or replay messages. CR-045 covers standalone typed cost forms.

* Extend the NINJUTSU keyword macro with optional boolean parameter
  `commander`. Absent or false keeps the hand-only expansion. True extends
  the generated activated ability's `functionsIn` to HAND and COMMAND and
  permits the source reveal from either zone (CR 702.49a–d). The permission
  is for activation alone. Existing keyword registries reject the unknown
  parameter, so omit it for ordinary instances. Reject nonboolean values.
* For PAYMENT_METHOD rules use `method` CREW or SADDLE and `action`
  FORBID or SUBSTITUTE. SUBSTITUTE requires `characteristic` TOUGHNESS.
  The optional `creatures` object selector limits the contributors affected
  within the rule's player scope. FORBID wins. Absent applicable rules,
  use current signed power (CR 107.1b, 702.122a–d, 702.171a,c).
  These conventions require a supporting runtime. Older engines that
  treat rule maps as opaque must not be sent definitions relying on them.
* Existing ACTIVATED and RESOLVED events for these abilities carry
  `keyword` (CREW or SADDLE), `contributors` (the object ids tapped for
  that activation in ascending order) and `totalPower` (the signed sum
  used to pay). Subject is the ability source. Countering the activation
  leaves payment intact and emits no RESOLVED event. No new event kind.

Why: REQ-DSL-014 and REQ-EVENT-002 require the command zone variant and
per-activation attribution of payments in generated keyword abilities.

Consumers affected: the macro registry, activation menu and cost payment,
trigger matching and binding, resolver and support tooling. Existing
definitions need no migration. Exercise both zones and variant rejection,
insufficient and substituted totals, two independent activations and a
countered activation with synthetic fixtures.

SRS §8.2 citation correction for the next edit. CR 400.7j concerns finding
an object moved to a public zone. Tapping does not move a creature.
Use CR 702.122b–e and 702.171c for contributors per activation, CR 608.2h
for current or last known information and CR 608.2i for historical queries.

## CR-074 — SessionWire shortcut cancellations at a departure (#219, #335, #125)
Requested by: #219   Kind: additive   Status: open

Change: extend CR-031 and CR-056 with an optional unsigned
`cancelledByDeparture` on each private match-session v1 `shortcuts` entry.
Write the zero-based index in `departures` only when that nonterminal
departure cancelled this proposal before its first response. Replay the
proposal immediately before that departure at the same answer and edit
boundary. Reject inconsistent indices, order or answer boundaries. When
absent, retain the previous order after departures and edits at that answer
boundary. A proposal that already received a response has its order fixed
by the answer history and needs no field.

Why: REQ-API-002 and REQ-LOOP-001 require the same pending decision,
request id and state version on restore. The answer count alone cannot
order proposal, cancellation and renewed proposal without an intervening
answer.

Consumers affected: private session save and restore. Other saves retain
their bytes. Older strict readers reject the new field. Older ambiguous
saves lack the information needed to infer cancellation and retain legacy
interpretation. No public API, replay log or state hash format changes.

## CR-075 — Trusted playable-state replay checkpoints (#219)
Requested by: #219   Kind: additive   Status: open

Change: retain the CR-021 component hash on both projections and in
`stateHashes`, including the existing final hash reported by bindings.
Never project the trusted match fingerprint into player or spectator
views. Add a trusted-only `IRulesEngine::replay_checkpoint(session)`
returning `Result<Option<String>, ApiError>` (default `Ok(None)` for
engines without this facility), implemented by RulesEngine and forwarded
by ReplayRecorder. Add `ReplayLog::match_hashes_v1: Vec<String>` encoded as
`matchHashesV1`. Empty means legacy absent and is omitted. Otherwise
require a digest at creation and after every accepted replay action, each
`0x` and 64 lowercase hex digits. Check both streams for every applied
checkpoint, rejecting a mismatch or an unavailable requested digest.
No trusted digest is interpreted as a client hash. Logs and databases
remain untrusted inputs. Legacy logs without this extension retain their
existing checks and cannot establish the stronger guarantee.

V1 uses SHA-256 over the fixed bytes `fineprint-match-v1` followed by
canonical encodings of the world's transactional digest (game, zones,
permanent records, events, and play including mana pools, stack entries
and active grants), memory table, last known information and the
ordered card-id to definition-hash mapping. Session handles, viewer,
transport counters, caches and journal data are excluded.
Extend the transactional play encoding after stack records only for
nonempty grants with literal bytes `play-grants`, canonical u64 count,
then for each grant in insertion order the canonical object, who,
also_as, source, granted_by and expiry. Expiry uses u8 tags 0 cleanup,
1 end of combat, 2 beginning of step (step string, player), 3 beginning
of next turn (player, after_turn), 4 predicate (canonical DSL JSON bytes
as a byte vector), 5 source leaves (object), 6 control ends (player,
object), 7 never. Inside combat records immediately after defender, encode single_defender only when present as literal bytes `SINGLE-DEFENDER` and canonical PlayerId. Grant-free transactional bytes without single_defender remain unchanged.
After the grants, only for nonempty permissions to cast exiled cards,
append literal bytes `exile-permissions` and the canonical map from
object to player, turn (u64) and kind (string).
Then, each only when nonempty and in this order, append literal bytes, a
canonical u64 count and the records in insertion order: `exile-returns`
(scheduled returns: object, owner, zone kind tag, source, face_down and
expiry), `exile-due` (returns whose event happened: event log position as
u64, then the same record without expiry) and `shield-expiry` (effect id
and expiry). Expiry uses the tags above.
In a permanent record, only while a component departure has cards bound
for the command zone, write after `melded` the escaped length u32::MAX,
u64::MAX - 1 (never emitted for a real length) and the canonical set of
those card ids; the component block is then present. When a permanent
entered on another turn than its controlled-since turn, write u8 255 and
the entry turn (u64) immediately after the controlled-since turn, before
the attachment's Option tag. Other records and
transactional bytes remain unchanged.

Why: REQ-NFR-006, REQ-CORE-006 and REQ-API-005 require deterministic
playback to detect divergences outside GameState, including a changed
mana pool or zone order, without introducing a hidden-information oracle
in client messages.
Consumers affected: the Rust replay codec and constructors, recording
engines and trusted replay verification. Previously produced files remain
readable. Older strict readers need updating for the additional field.

## CR-076 — Strict replay pins, transactions and sandbox transitions (#219)
Requested by: #219   Kind: additive   Status: open

Change: extend v1 replay recording and verification for REQ-API-005 and
REQ-API-003. Pin all submitted deck definitions, including sideboards and
command zones, all definitions instantiated through the recorded prefix,
and the entire name catalog in Conspiracy where it determines decisions.
Extra supplied definitions remain legal when unused. Reject a missing
required pin even when state hashes agree. Check the complete pin set
needed by each loaded prefix, without requiring a later object to have
already been instantiated. Previously incomplete logs must be regenerated.

Record optional top-level unsigned `sandboxLatchAt` (`sandbox_latch_at:
Option<usize>` in Rust), omitted when absent. Record the accepted action
count at which a rejected sandbox command first marked the match sandboxed.
This metadata adds neither an action nor a checkpoint. Restore the latch
at that boundary including on prefix loads ending there. Reject conflicting
markers, out-of-range indices and full replay sandbox status mismatches.
Existing logs with reproducible status and no marker retain their meaning.
Older strict readers reject the extra field when present.

Replay loading through both entry points commits registrations and the
new session only on success. The free loader delegates to the engine's
object-safe load method. Custom engines must implement transactional load
to support replay, otherwise fail closed. A replay recorder delegates
this operation and propagates inner export errors.

Why: rejected loads must not pollute the registry or leak sessions. A
matching component hash alone does not verify all required definitions,
a pending name choice or a sandbox flag.

Consumers affected: Rust engine and recorder, v1 replay constructors and
codec, bindings that consume replay errors. No new action variant.

## CR-078 — Teamwork power requirement (#219)
Requested by: #219   Kind: additive   Status: open

Change: add ValidatorRule::TotalPower { minimum: i64, powers: Vec<(ObjectId, i64)> }
(canonical tag 9 followed by fields in declaration order) for a
SelectObjectsFromZone request. Keep count bounds, candidate list and
SubmitObjectSelection unchanged. List each candidate and its signed power
exactly once in ascending ID order. Require distinct candidates within the
count bounds whose powers sum to at least minimum, using wide arithmetic.
In the chooser's JSON options.validator.rule use
`{"totalPower":{"minimum":3,"powers":[[21,3],[22,1]]}}` with numeric fields.

Why: CR 702.194a requires the Teamwork cost to tap creatures with sufficient
combined power. A chooser must be able to validate the cost before submitting.

Consumers affected: the engine, bot, bindings and web choice form. Existing
validator tags and encodings are unchanged. Exhaustive readers must support
the new rule for Teamwork. No response or saved answer format changes.

## CR-079 — Public face-down departure disclosures (#219, #125)
Requested by: #219   Kind: additive   Status: open

Change: extend CR-022 and CR-029 with a trusted
`OmniscientEvent::FaceDownRevealed { object: ObjectId, card_def_id: String }`
and projected `EngineDomainEvent::FaceDownRevealed { object_id: String,
card_def_id: String }` tagged `FaceDownRevealedEvent` with `objectId` and
`cardDefId`. Snapshot only compulsory public face-down battlefield and
stack reveals at player departure or game end. All viewers including
spectators see this last public object ID and definition even after the
object has left the game. Never carry an internal physical card ID.

Why: REQ-CORE-004 and REQ-NET-004 require revealing the departing
player's face-down permanents and spells. Existing CardRevealedEvent
redacts vanished objects and cannot carry a definition.

Consumers affected: exhaustive event matches and strict wire decoders.
Existing event variants, save and replay encodings are unchanged.

## CR-080 — Outstanding triggers from abandoned schemes (#219, #136)
Requested by: #219   Kind: additive   Status: open

Change: preserve a sorted set of abandoned scheme source object IDs
while they have waiting or stacked triggers. Append the bytes
`ABANDONED-SCHEMES` and the canonical set at the end of Supplements
encoding only for a nonempty set, including if the deck map is empty.
No public schema change. Empty-set hashes are unchanged.

Why: REQ-OBJ-002 and REQ-SBA-001 require delaying all non-ongoing
scheme returns until every pending scheme trigger clears (CR 704.6e).

Consumers affected: live world transaction hashes with pending triggers
from abandoned schemes. Derived state is reconstructed during replay.

## CR-081 — Typed mutation trigger (#219)
Requested by: #219   Kind: additive   Status: open

Change: append `EventKind::Mutated` with wire spelling `MUTATED` to
the closed DSL event vocabulary. Match the resulting merged permanent
as subject, with the event controller taken from that permanent. Emit
only after a successful mutating creature spell merge (CR 702.140d).
Existing event identifiers and spellings do not change.

Why: REQ-EVENT-002 and REQ-DSL-006 require mutation trigger detection
without an entry event or a card identity check.

Consumers affected: exhaustive event matches and version-pinned DSL
consumers reading definitions using the new event. Existing definitions
retain their wire encodings.

## CR-082 — Engine vocabulary, presets and data formats
Requested by: engine and client integration   Kind: breaking   Status: open

Change: DSL 2.0 and vocabulary version 2 define the shared type, subtype,
token, keyword, action and designation identifiers. The vocabulary includes
`Luminary`, `Venue`, `Device`, `TRAVEL`, `ARM_REINFORCEMENTS` and
`EMPOWER_ALLY`. Mana symbols use `LifePaid` and `HybridLifePaid`. Player views
expose `leaderDamageTaken`. Overrides use `sourceId` and `rulesTextHash`,
and normalized faces use `rulesText`.

The public preset IDs in menu order are `core-duel`, `frontier-duel`,
`open-duel`, `heritage-duel`, `archive-duel`, `digital`, `multiplayer`,
`leader`, `short-leader`, `spell-leader`, `paired-teams`, `carnival`,
`world-tour`, `subgame`, `raid-boss`, `persona`, `intrigue` and `ante`.

Why: align the engine, bindings, clients and tools on one versioned contract.

Consumers affected: native and browser hosts, importers, serializers, test
runners and saved data. Normalized records, cross-validation reports, FPDB,
sessions and replay logs use version 2. Standalone state uses version 3.
Earlier encodings are incompatible. Regenerate definitions and their hashes,
databases, fixtures and test vectors. Start new matches and generate fresh
replays with matching engine and binding builds.

## CR-083 — Entering attackers, life lost this way, optional attack costs (#329)
Requested by: #329   Kind: additive   Status: open

Change: accept `attacking` in CREATE_TOKEN modifiers and CREATE_COPY_TOKEN
except: `true` (the controller chooses what each token attacks), `false`, or
a `$variable` bound to one player (that player or a luminary they control).
Add TokenHost::enter_attacking(&mut self, choices: &mut ChoiceContext,
tokens: &[ObjectId], player: Option<PlayerId>) -> Result<(), Interrupt>,
defaulting to an unsupported-operation error. The choice uses the existing
CHOOSE_TARGETS payload with one slot and the reason `CR 508.4`.
CREATE_COPY_TOKEN except also accepts the booleans `exceptDefendingPlayer`
(no token when the bound player is the source's defending player) and
`rememberAppend` (`rememberAs` keeps the objects already remembered).
The value `{"MEMORY":"resolution.lifeLostThisWay"}` is the total life lost
to the latest LOSE_LIFE of the current resolution, after replacements. It
reads InterpEnv::life_lost_this_way(&self) -> i64 (default 0), which hosts
set through EffectHost::record_life_lost(&mut self, amount: i64) (default
no-op).
An ATTACK_COST rule with the parameter `optional: true` is offered to the
player while attackers are declared (reason `CR 508.1g`) and never gates an
attack. Add AttackState::offer_optional_cost(&mut self, ctx: &mut
ChoiceContext, entry: &RuleEntry, attacker: ObjectId, declaration:
&Declaration) -> Result<Vec<CostAST>, Interrupt> (default: decline).

Why: REQ-DSL-010 and REQ-DSL-014 require creatures put onto the battlefield
attacking (CR 508.4), linked life totals (CR 702.101a) and optional costs to
attack (CR 508.1g) for the keywords that use them.

Trigger events gain fields for filters and bindings: ATTACKS `defender` and
`defenderHasMostLife` (only when a player is attacked) and `opponentsAttacked`;
TAPPED `paidCost` and `paidFor` (only when an optional attack cost is paid).

Consumers affected: token, effect, interpreter and attack hosts. Existing
definitions, answers and saves keep their encodings.

## CR-084 — PayState: mana abilities that use up their source (#329)
Requested by: #329   Kind: additive   Status: open

Change: add PayState::mana_ability_uses_up_source(&self, player: PlayerId,
source: ObjectId, ability_id: &str) -> bool, defaulting to false.
preview_auto_tap_on uses no entry of the same source after an activation for
which it is true. A host that overrides it lists such an entry, in
PayState::mana_sources, after the entries of the source it can follow.
preview_auto_tap, ManaSource and the wire encodings are unchanged.

Why: REQ-CAST-001 and REQ-API-002. A source with a `{T}` ability and a
sacrifice ability without `{T}` can pay with both, in that order (CR 118.3,
605.3a). `uses_tap` alone states either that the two conflict or that two
sacrifices of one permanent do not.

Consumers affected: none need to change; hosts whose mana abilities can
sacrifice their source should override it.

## CR-085 — Pending effects in the trusted match checkpoint
Requested by: engine fixes   Kind: additive   Status: open

Change: extend the V1 transactional digest of CR-075. Each part below is
written only when it is nonempty, as literal bytes followed by its canonical
encoding, so the bytes of a state without any of them are unchanged. Counts
are canonical u64. DSL values use their canonical JSON bytes, tagged as in
the layer encoding.

At the end of the play encoding, after `shield-expiry`, in this order:
- `effect-expiry`: count, then per resolved effect in id order its effect id
  and expiry (the CR-075 tags) and, for tag 4 (predicate) only, the
  evaluation context: source, controller, x, that player, targets, chosen
  values, bindings and linked objects.
- `delayed-triggers`: the map from registration number to source, controller,
  ability (DSL value), captured fields, one-shot flag and limit counters
  (turn, this turn, this game).

After the play encoding, in this order:
- `replacements`: the replacement registry (effects by id with matcher,
  action and remaining shield).
- `battle-protectors`: the map from battle to protector.
- `extra-turns`: the players, in the order the turns were added.
- `turn-skips`, `phase-skips`, `step-skips`: the pending skips, oldest first
  (player, follow-up and creation number, then the phase or step).
- `skip-follow-ups`: the due follow-ups, the deferred follow-ups, a count and
  per follow-up its id, evaluation context and instructions (DSL value).

Tags: a referent is 0 object or 1 player; a chosen value 0 object, 1 player
or 2 number; an event field 0 object, 1 player, 2 value or 3 objects.

Why: REQ-NFR-006, REQ-CORE-006 and REQ-API-005. Two states that differ only
in one of these parts play out differently (CR 310.9, 500.7, 603.7, 611.2a,
614.10, 615.7), but had equal checkpoints.

Consumers affected: trusted replay verification. A `matchHashesV1` stream
recorded while one of these parts was nonempty no longer matches; record it
again. Client hashes and other streams are unchanged.

## CR-086 — `CAST_FROM.transformed` (#380)
Requested by: #380   Kind: additive   Status: open

Change: `CAST_FROM` (SRS §14.4.5, REQ-DSL-010) gains an optional boolean:
`CAST_FROM{objects, withoutPaying?, altCost?, transformed?}`. With `true` the
card is cast with its back face up, whether the text says "transformed" or
"converted" (CR 712.8a). Absent or `false` keeps the default of CR 712.8. It is
encoded and decoded like the `transformed` member of `MOVE`: omitted when
absent, and any value that is not a boolean is refused. In Rust,
`Instruction::CastFrom` has the new field `transformed: Option<bool>`.

Why: REQ-DSL-010, REQ-CAST-001. An instruction could not say that a card is
cast transformed, which the ability of CR 310.12b needs.

Consumers affected: Rust code that builds `Instruction::CastFrom` literally adds
`transformed: None`. No existing document changes: the canonical bytes and
digests of an instruction without the member are the same. No binding mirrors
the instruction.

## CR-089 — Double-faced copies in the object markers (#380)
Requested by: #380   Kind: additive   Status: open

Change: extend the V1 transactional digest of CR-075. At the end of the object
markers (after the copy map and the extended block of CR-033) comes, only when
nonempty, `double-faced-copies` as literal bytes, then the set of card ids that
stand for copies with both faces of a nonmodal double-faced object: a count and
the ids in ascending order. The loop position has a component of the same name
under the same condition, with the ranks of those objects.

Why: REQ-NFR-006, REQ-CORE-006. A copy whose back face is up has mana value 0,
and a double-faced token that is no copy has that of its front face (CR 202.3b).
Two states that differ only in this play out differently.

Consumers affected: trusted replay verification. A `matchHashesV1` stream
recorded after such a copy was created no longer matches; record it again.
The marker is in no client hash; a view shows only the mana value.

## CR-088 — Session save (REQ-API-002): optional `lateCards` member
Requested by: #379   Kind: additive   Status: open

Change: the session envelope (`SessionWire`) gains `lateCards`, after `edits`:
an array of two-element arrays `[editIndex, [cardDefId, ...]]`. `editIndex` is
the 0-based position in `edits` of a card spawn that added definitions to the
match; the ids are all the definitions it added, tokens included. Indexes and
ids are strictly ascending. The member is omitted when empty. `cards` stays the
union of all definitions and `formatVersion` stays 2. On restore the match
opens without the late definitions, and each entry is added just before its
edit is replayed. A malformed list is refused with `CorruptState`.

Why: a restore opened the match with every saved definition, so a dungeon first
added by a sandbox spawn got opening card ids it never had, and the save was
refused as a different game state.

Consumers affected: older engines refuse saves that carry the member (unknown
field). Saves without late cards keep identical bytes, and older saves restore
as before. Forks and restores record and read the member through the same
envelope.

## CR-087 — EventMatcher batchBy PLAYER (#381)
Requested by: #381   Kind: additive   Status: open

Change: EventMatcher (SRS §14.4.1, REQ-DSL-006) gains the optional member
`batchBy?: "PLAYER"`. It is valid only with `batch: "ONE_OR_MORE"`; any other
combination or value is rejected on decode and on write. The ability then
triggers once per affected player in the batch: the player whose cards were
milled or discarded, who sacrificed, or who was dealt the damage. An event that
affects no player does not trigger it. The fields that `bind` captures come
from that player's events only, and THAT_PLAYER is that player. In
fineprint-core, TriggerEvent::affected_player and the reserved binding name
triggers::BATCH_PLAYER are new. dslVersion stays "2.0": the member is omitted
when absent, so existing canonical bytes and definition hashes do not change.

Why: REQ-EVENT-002 (CR 603.2c, CR 700.1). An instruction to several players is
now one batch, so "whenever a player discards one or more cards" needs to tell
the players of one batch apart, and "whenever one or more cards are put into
graveyards" must not.

Consumers affected: Rust code that builds an EventMatcher literal adds
`batch_by: None`. There is no JSON schema, binding or TypeScript/.NET mirror of
EventMatcher. By the owner's decision this lands with #381, not in a separate
contract pull request.

## CR-091 — Resolved effects and the rest of the turn in the trusted match checkpoint
Requested by: #391   Kind: additive   Status: open

Change: extend the V1 transactional digest of CR-075 in the style of CR-085.
Each part below is written only when its condition holds, as literal bytes
followed by its canonical encoding, so the bytes of a state without any of them
are unchanged. The counts named below are canonical u64; sets, lists and maps
inside a value use their canonical encoding. DSL values use their canonical
JSON bytes, tagged as in the layer encoding.

At the end of the play encoding, after `delayed-triggers`, in this order, each
written when there is at least one entry:
- `player-effects`: count, then per resolved effect on players (CR 613.10) in
  id order its effect id, source, controller, timestamp, origin, affected
  players and modification (DSL value).
- `rule-effects`: count, then per resolved effect on the rules (CR 613.11) in
  id order its effect id, source, controller, timestamp, origin, players and
  modification (DSL value). The parameters that the engine stores while the
  effect resolves (`fixed:references`, `bound:*`, `boundPlayers:*`) are written
  as they are.
- `live-player-selectors`: count, then per effect in id order its effect id,
  the player selector it still reads (DSL value) and the evaluation context it
  resolved in, as in CR-085.
- `base-controllers`: count, then per permanent in id order the object and the
  player who controls it without the resolved control effects.
- `control-effects`: count, then per effect in id order its effect id and the
  object whose control it changes (CR 611.2a).
- `linked-names`: count of all names, then per object in id order and per name
  in ascending order the object, the name and the link id (CR 607.1).
- `trigger-x`: count, then per triggered ability on the stack, bottom first,
  whose X was determined as it was put there (CR 107.3f, 603.3d) and is not 0,
  the stack object and X (i64). An X of 0 is not written: an undetermined
  number is 0 as well, so the two play alike.

After the play encoding, after `skip-follow-ups`, in this order:
- `turn-plan`: written while a phase or step that an effect added to the
  current turn (CR 500.8, 500.9, 500.10) is still to come. A step of an added
  phase counts as added; the first-strike combat damage step does not. It holds
  the rest of the turn: the number of phases, then per phase in turn order the
  phase, whether it has begun, whether skips apply to it, the number of its
  steps still to come, and per step the step (none for a main phase) and
  whether skips apply to it. A step that has begun has left the plan.
- `first-draw-skip`: the value true, written when the skip of the first draw
  step (CR 103.8a) was used this turn and a draw step is still to come in it.

Tags: affected players are 0 for a fixed set or 1 for a selector; the origin
uses the tags of the layer encoding; the context uses the tags of CR-085.

Not added, because they follow from data already hashed (#391, decision 7): the
previous active player (the event log) and the set of players who passed (the
pass count, which the player with priority and the hashed traces of the last
action determine; the count itself is not a field of the digest). Not added,
because they live only within one resolution: the instruction count, the
resolving flag, the life lost this way and the position in the event log at
which the effect began.

Why: REQ-NFR-006, REQ-CORE-006 and REQ-API-005. Two states that differ only in
one of these parts play out differently, but had equal checkpoints: after "you
can't gain life" and "opponents can't gain life", for example, the later life
totals differ.

Consumers affected: trusted replay verification. A `matchHashesV1` stream
recorded while one of these parts was written no longer matches; record it
again. Client hashes, views and saves are unaffected. The golden corpus is
regenerated on every run, so no committed hash changes.

## CR-096 — Keyword choices, links and reveals in the trusted match checkpoint
Requested by: #382   Kind: additive   Status: open

Change: extend the V1 transactional digest of CR-075 in the style of CR-085 and
CR-091. Each part below is written only when it is not empty, as literal bytes
followed by its canonical encoding, so the bytes of a state without any of them
are unchanged. Maps, lists and strings use their canonical encoding.

At the end of the play encoding, after `trigger-x`, in this order:
- `awaken-chosen`: the map from spell on the stack to the id of the awaken
  ability whose cost it was cast for, only for a spell that has several
  (CR 118.9a, 702.113b).
- `craft-costs`: count (canonical u64), then per craft ability on the stack
  that names a link, in id order, the stack object, the link names and the
  cards exiled to pay for it (CR 702.167c).
- `craft-links`: the map from crafted permanent to link name to those cards.
- `haunt-links`: the map from haunting card in exile to link name to the
  object it haunts (CR 702.55b).

At the end of the knowledge encoding:
- `revealed-until`: count, then per card in a hand that stays revealed for a
  time, in id order, the card, its object in that hand, the number of reasons
  that still last and per reason its tag: 0 until the upkeep step ends
  (CR 702.57b), 1 until its triggered ability is put on the stack (CR 701.20a),
  or 2 and a stack object until that ability leaves the stack (CR 702.49b,
  702.94b).

`linked-names` of CR-091 is a different store: what an effect remembered with
`REMEMBER ... into LINKED`. Neither part repeats the other.

Why: REQ-NFR-006, REQ-CORE-006 and REQ-API-005. Two states that differ only in
one of these parts play out differently, or show players different cards.

Consumers affected: trusted replay verification. A `matchHashesV1` stream
recorded while one of these parts was written no longer matches; record it
again. Client hashes, views and saves are unaffected.

## CR-094 — Work limits in a live match: fault kind and typed error (#409)
Requested by: #409   Kind: additive   Status: open

Change: `EngineFaultEvent.kind` (SRS §15.4, REQ-NET-004) gains the value
`"WORK_LIMIT_EXCEEDED"` (`loops::WORK_LIMIT_EXCEEDED`). The match goes on after
it, unlike after `"STEP_BUDGET_EXCEEDED"`. `details` stays null for every
viewer. The schema does not change: `kind` is already free text.
`"STEP_BUDGET_EXCEEDED"` is now also raised by the cleanup-step guard and by the
state-based-action check of ending the turn or the combat phase, which returned
an error before.

In fineprint-core:
- `ChoiceError::WorkLimit(Box<WorkLimit>)` is new, with `choice::WorkLimit`
  (kind, instruction, effect, object, count, limit) and `choice::WorkLimitKind`.
- `BusError::DepthExceeded`, `RepeatLimit` and `WorkLimit` have members (the
  effect that crossed the limit, and the count and limit), and
  `BusError::CreationLimit` is new. All four become `ChoiceError::WorkLimit`,
  no longer `ChoiceError::Procedure`. `BusReport::left_out` lists the limits
  that made a live match leave out an effect.
- `replacement::bus_budget` and `MAX_CREATED_OBJECTS` are new. The budget of a
  bus call is `max(4096, 4 * submitted events)`.
- `PayStopReason::WorkLimit` and `ActivateStopReason::WorkLimit` are new.
- Provided trait methods: `EffectHost::reserve_objects`,
  `EffectHost::draw_could_be_replaced`, `FlowHost::work_exhausted` and
  `PayState::note_work_limit`.
- `ApiError` does not change.

Why: REQ-API-002, REQ-DSL-010, REQ-EVENT-001, REQ-LOOP-001. An error for a limit
refused every answer, so the match could not continue (docs/DECISIONS.md "#409 —
What a match does when a work limit is exceeded").

Consumers affected: Rust code that matches these enums exhaustively or builds a
`BusReport` literal. Clients that show engine faults can meet the new kind and
must not treat it as a pause. Saves and replays keep their format: no part of
the counts is stored.

## CR-101 — Replay load: definitions the engine derived, and `unconfirmedDefinitions` (#424)
Requested by: #424   Kind: additive   Status: open

Change: `ReplayLoadResult` (SRS §13.2, REQ-API-005) gains
`unconfirmed_definitions: Vec<String>`. In the binding result of
`loadReplayLog` it is `unconfirmedDefinitions`, an array of strings
(TypeScript: optional member of `ReplayResult`; C#: init property
`UnconfirmedDefinitions` of `ReplayResult`, empty by default; its constructor
does not change).

`loadReplayLog` no longer reports the definitions that the engine derived during
the match (inline tokens, predefined tokens, copies) as missing before playback.
An id is derived if it is `inline.` and 64 lowercase hex digits, the supplied
database does not have it, and no deck of the log names it. After playback its
pin is compared with the replayed match: another hash is `DefinitionChanged`;
one that was never made is `DefinitionMissing` after a full replay. After a
prefix, the ids not made yet are listed, ascending, in the new member. It is
empty after a full replay and on any drift.

The replay format and the drift entries do not change. The exported header
changes only for a match with perpetual edits (EXT-DIGITAL): it pins the
definition without the edit, where it could pin the edited hash under the same
id. Such a pin of a derived id in an older log is accepted if playback made a
definition with that id and hash. One of an ordinary card is `DefinitionChanged`
as before; record the match again.

Why: REQ-API-005, REQ-API-002. A host cannot supply derived definitions, so the
log of any match that created such a token was refused.

Consumers affected: Rust code that builds a `ReplayLoadResult` literal or
destructures it exhaustively must add the field. Binding clients that load a
prefix can read the new member; those that ignore it keep working. Existing logs
load.

## CR-104 — Definition errors in a live match: fault kind and typed error (#412)
Requested by: #412   Kind: additive   Status: open

Change: `EngineFaultEvent.kind` (SRS §15.4, REQ-NET-004) gains the value
`"DEFINITION_ERROR"` (`loops::DEFINITION_ERROR`). The match goes on after it, as
after `"WORK_LIMIT_EXCEEDED"`. `details` stays null for every viewer. The schema
does not change: `kind` is already free text. `"WORK_LIMIT_EXCEEDED"` is now also
reported when a life total, a number of counters or marked damage stays at the
end of the 64-bit range.

In fineprint-core:
- `ChoiceError::Definition(Box<DefinitionError>)` is new, with
  `choice::DefinitionError` (instruction, ability, object, effect, message) and
  `ChoiceError::explain` for the text the trusted host may see.
- `WorkLimitKind::Number`, `NoResolveReason::NotCarriedOut`,
  `RemovedReason::DefinitionError`, `StopReason::UnpayableCost`,
  `PayStopReason::DefinitionError` and `ActivateStopReason::DefinitionError` are
  new.
- Provided trait methods: `InterpEnv::reports_definition_errors`,
  `PayState::note_definition_error` and `CastState::cost_objects_missing`.
- A share of a prevention above the damage of its source is
  `ChoiceError::Invalid`, no longer `ChoiceError::Procedure`. A malformed
  target slot, set of modes or X range is `ChoiceError::Definition`, and
  `place_triggers` removes such a trigger instead of failing.
- `ApiError` does not change.

Why: REQ-API-002, REQ-CAST-002, REQ-NET-004. A definition that could not be
carried out refused every answer, so the match could not continue
(docs/DECISIONS.md "#412 — What a match does when a definition can't be carried
out").

Consumers affected: Rust code that matches these enums exhaustively. Clients that
show engine faults can meet the new kind and must not treat it as a pause. Saves
and replays keep their format.

## CR-098 — Triggers, open actions, subgames and other live state in the trusted match checkpoint
Requested by: #421   Kind: additive   Status: open

Change: extend the V1 transactional digest and the V1 match checkpoint of CR-075
in the style of CR-085, CR-091 and CR-096. Each part below is written only when
its condition holds, as literal bytes followed by its canonical encoding, so the
bytes of a state without any of them are unchanged. Counts are canonical u64;
sets, lists and maps use their canonical encoding. DSL values use their canonical
JSON bytes, tagged as in the layer encoding. An ability that may be absent is a
canonical bool, followed by the DSL value if it is true.

World state goes into the transactional digest, at the end of the play encoding,
after the parts of CR-096, in this order:
- `returned-children`: written while a child game has ended in a resolution that
  still asks something. Count, then per ended child in order the set of cards that
  don't return to their libraries (CR 730.5).
- `sandbox-injections`: a 32-byte digest, when a command injected an effect. For
  each such command in order, the SHA-256 of the digest before it (optional), the
  command (JSON bytes) and, for a rule or player effect, its entry in the registry
  (id and effect, in the layer encoding). The entry has the players and objects
  that the references named at the injection (CR 608.2h).
- `stack-triggers`: count, then per triggered ability on the stack, bottom first,
  the stack object, the origin, the ability id, the bindings, the stored ability
  (may be absent), the instructions chosen for it (DSL value) and its target slots
  (DSL value). The X that `trigger-x` holds is left out of the bindings.
- `stack-activated`: count, then per activated ability on the stack, bottom first,
  the stack object, its instructions (DSL value) and its target slots (DSL value).
  A copy of an ability is an entry of its own in one of these two parts.
- `waiting-triggers`: count, then per triggered ability that is not on the stack
  yet, those with an ability first and then the inherent ones, each in the order
  they triggered: origin, controller, source, ability id, all bindings,
  occurrences and ability (may be absent). It includes the triggers whose order,
  targets, modes or division are still being asked for.
- `player-control`: written when an effect that controls another player waits or
  applies. The waiting ones in creation order as pairs (controlled player,
  controller), then the one of this turn (optional: set of controlled players,
  controller) (CR 724.1a).

The match checkpoint alone gets the following parts, after the definition hashes
and in this order. The transactional digest doesn't have them, so rollbacks and
sandbox comparisons don't change.
- `open-action`: written while the match waits for an answer that is no ordinary
  decision, that is, one from which the match can't go on by itself. The answers
  since the last ordinary decision, with the one that opened the action (all
  answers of the run if it had none); the players who left the game after that
  decision, as pairs (questions since then, player); and the count of the sandbox
  edits that have not settled, then per edit whether it moves an object, that
  command (canonical JSON bytes, tagged as a DSL value) if it does, whether it
  settles, and the answers it interrupted.
- `subgame-parent`: written in a child game. The 32-byte match checkpoint of the
  game around it, as it was when the child began. That one contains its own parent.
- `shortcut`: written while a proposal is open or an action is excluded. The
  proposal (optional): proposer, items, turn order, current end and number of
  responses; then the excluded action (optional) (CR 733.2b, 733.2c).

No new tag: at a question between two turns (a choice between two effects that
skip the turn, CR 614.10) the turn parts of CR-085 and CR-091 are written now, as
they were before the next turn was selected.

Tags: the origin is 0 for an event, 1 state, 2 delayed, 3 reflexive, 4 sourceless
(the ability id tells those apart). An item of a proposal is 0 for a step (player,
choice), 1 for a repetition (count, items), 2 for a conditional action (text).

Determinized forks: their match checkpoint leaves out what the viewer isn't told of
the match (REQ-API-004), in these parts.
- `open-action-sample` in place of `open-action`, written under the same condition, in
  every unfinished action of the fork, wherever the fork was made.
  A map from each player who was asked to the number of answers of the match that
  aren't told, whether the question was open or hidden. Then the list of the told
  answers. Both include the answers that a sandbox edit interrupted, which come
  first. Then the departures as in `open-action`, and the count of the edits made
  in the fork, then per edit the command and whether it settles as in
  `open-action`, and the number of the interrupted answers. An edit made in the
  match isn't mentioned.
- `shortcut-sample` in place of `shortcut`, unless a shortcut was proposed in the fork
  itself. Written while a proposal of the match is open and the fork has answers: the
  list of the answers given in the fork. The proposal, the responses given in the
  match and an excluded action that follows from them aren't mentioned. After a
  proposal in the fork, `shortcut` is written in full.
- `subgame-parent` has a fixed value, the SHA-256 of the literal bytes
  `fineprint-sampled-parent`.
- `sandbox-injections` has only the commands given in the fork.
- `stack-modes-sample` in place of `stack-triggers`, `stack-activated` and
  `waiting-triggers`. Written when there is an entry: count, then per triggered
  ability on the stack, bottom first, the stack object and the chosen modes (list of
  indices), if each viewer decided them in the match or if they were chosen in the
  fork. Nothing else of these three parts is written.
The key of a determinized fork, and with it its save, has the same state digest as the
checkpoint, so it leaves out the same of the stack. It has the answers and the
commands as before. The digest that the engine compares internally is the full one.
The key also has, each after a tag, what else the checkpoint of the fork depends on:
- `sampled-for`: the set of the players for whom the fork was sampled, over all levels
  of a fork of a fork. Always written;
- `sampled-answers`: when the fork begins with answers of the match. Per sandbox edit
  that waits and then for the action, a list with an entry per answer: the player asked
  (optional), absent if the answer is told;
- `sampled-departures`: who left in the unfinished action, as pairs (question, player).
So forks with equal keys are for the same players and have equal checkpoints when
they are made. Two forks for the same players that differ only in what their
checkpoint doesn't tell of the stack have the same key, also if they go on
differently. Forks for other players never have the same key. The save of the
earlier one is then replayed on the later one, as before this change (#494). It
opens the later one; or, if the earlier one was edited, the later one with those
edits, a consistent game that is neither fork; or it is refused as corrupt, if the
recorded game state doesn't fit.
An answer of the match is told if every viewer of the fork decided it, for
themselves or for a player whom they controlled then (CR 724.5). There are several
viewers in a fork of a fork. The map names the player asked, not the one who
decided. Every answer given in the fork itself to a question of an action or to a
proposal that is still open is told. So two determinized forks
can have the same checkpoint and still go on differently, after an open or a hidden
choice, a sandbox command, a shortcut or a trigger on the stack: it is no key. In
`returned-children`, a determinized fork has only what its viewer may know. See docs/DECISIONS.md "#421".

Why: REQ-NFR-006, REQ-CORE-006 and REQ-API-005. Two matches that differed only in
one of these parts had equal checkpoints but went on differently: a triggered
ability with the mode "gain 1" or "gain 5" on the stack, for example.

Consumers affected: trusted replay verification. A `matchHashesV1` stream recorded
while one of these parts was written no longer matches; record it again. This
holds for most streams, because `open-action` is written at every question asked
inside an action, targets and payments included. Keys of determinized forks
change. Client hashes, views and the save format are unaffected. The golden corpus
is regenerated on every run, so no committed hash changes.

## CR-109 — A budget for a run of state-based-action checks (#436)
Requested by: #436   Kind: additive   Status: open

Change: `EngineFaultEvent` with kind `"STEP_BUDGET_EXCEEDED"` (SRS §15.4,
REQ-NET-004) is now also raised when consecutive checks of state-based actions
use up a budget of their own: 10,000 checks, or 500 that create objects. The
match pauses, as after `K_max`. `details` stays null for every viewer. The schema
does not change.

In fineprint-core:
- `loops::DEFAULT_RUN_CHECKS` (10,000) and `loops::DEFAULT_RUN_CREATING_CHECKS`
  (500) are new.
- `LoopConfig` holds both limits: `LoopConfig::with_run_limits`, `run_checks` and
  `run_creating_checks` are new. `LoopConfig::new` keeps its signature and uses
  the defaults. `LoopError::ZeroBudget` also reports a limit of 0.
- `HeartbeatHost::check_created_objects` is a new provided method: whether the
  last `sba_pass` created an object. Its default is `false`.
- A host with a loop detector gets the pause through `HeartbeatHost::loop_halt`.
  Without one, `settle_before_priority` still fails after
  `MAX_SETTLE_ITERATIONS` calls.

Why: REQ-LOOP-001 (SRS §12.1 item 5), REQ-TURN-001, REQ-TURN-003. A chain that is
no draw ran for 1,000,000 checks, and the match looked frozen
(docs/DECISIONS.md "#436 — A budget for a run of state-based-action checks").

Consumers affected: hosts that implement `HeartbeatHost` and create objects in a
check should override the new method. Clients see a pause earlier than before.
Saves and replays keep their format.

## CR-106 — Live hosts refuse `ModeAST.cost` on triggered abilities (#447)
Requested by: #447   Kind: additive   Status: open

Change: a note on CR-051, which added the optional `cost` to every mode. A live
host refuses it on a mode of a `TRIGGERED` ability: registration makes the
definition UNSUPPORTED, and an override with it is rejected. If the format's
policy lets such a card in, `CHOOSE_MODES` doesn't offer that mode and an
`EngineFaultEvent` of kind `"DEFINITION_ERROR"` is reported (CR-104). If too few
modes are left, the trigger is removed with `RemovedReason::DefinitionError`. The
schema does not change, and the parser still reads the member there.

Modes of spells and activated abilities are unchanged: a selected mode adds its
cost, and `CHOOSE_MODES.mode_costs` lists it. The modes of a `CHOOSE_MODE`
instruction have no `cost`, so they are not affected.

Why: REQ-ING-008, REQ-DSL-006, REQ-EVENT-002. No step of putting a triggered
ability on the stack determines or pays a cost (CR 603.3c, 603.3d), so the mode
happened for free (docs/DECISIONS.md "#447 — A cost on a mode of a triggered
ability is refused").

Consumers affected: authors and parsers write an optional payment in a trigger
with `MAY` or `UNLESS` in its effect. Saves and replays keep their format.

## CR-112 — Replay header pins dropped definitions, and `unpinnedDefinitions` (#437)
Requested by: #437   Kind: additive   Status: open

Change: `ReplayLoadResult` (SRS §13.2, REQ-API-005) gains
`unpinned_definitions: Vec<String>`. In the binding result of `loadReplayLog` it
is `unpinnedDefinitions`, an array of strings (TypeScript: optional member of
`ReplayResult`; C#: init property `UnpinnedDefinitions` of `ReplayResult`, empty
by default; its constructor does not change).

`definitionHashes` of an exported header now holds every definition instantiated
in the match, also those that the match no longer has: of a finished subgame, of a
card before it was specialized, and of a game before it was restarted. An id keeps
the first hash it was pinned with. So every prefix of an exported log loads.

`loadReplayLog` still refuses a log without a matching pin for a definition of the
replayed state, a rewound timeline, a deck list or the Intrigue name catalog. A
definition that the replayed match made and dropped, and that the log does not
pin, does not refuse the load: its id is listed, ascending, in the new member. A
pin with another hash is refused as before. The member is empty on any drift and
for logs of the new exporter.

The replay format and its version, the state hashes and the drift entries do not
change.

Why: REQ-API-005. The pins of a finished subgame were lost, so a prefix that ended
inside the subgame was refused.

Consumers affected: Rust code that builds a `ReplayLoadResult` literal or
destructures it exhaustively must add the field. Binding clients may ignore the
new member. Existing logs load as before; a prefix that was refused for a missing
pin stays refused, until the match is recorded again.

## CR-113 — Nested target slots, search options and payment branches
Requested by: Fine Print ingestion   Kind: additive wire fields   Status: open

Change: REQ-DSL-010 and REQ-ING-006. `CREATE_DELAYED_TRIGGER` and
`REFLEXIVE_TRIGGER` accept optional `targets`, a nonempty list following the
existing triggered ability slot rules. These slots belong to the new ability.
The controller chooses those targets when putting the ability on the stack.
`SEARCH_LIBRARY` accepts optional boolean `tapped` and `reveal` flags for
battlefield entry and revealing the found cards. Both default to false.
`UNLESS` accepts an optional nonempty `ifPaid` instruction list to run on
payment. The required `body` runs on nonpayment and may be empty only with
`ifPaid` present.

Why: These cases require separate target selection, destination handling or
payment outcomes. Combining them into the surrounding instructions changes
the timing of choices and the result of the effect.

Consumers affected: Rust instruction constructors and exhaustive matches
must account for the new fields. Existing JSON, canonical encodings and
dslVersion remain unchanged when they are absent. Older readers reject the
new members. The live host rejects extensions until their execution paths
are installed.

## CR-114 — Optional Amass creature subtype
Requested by: Fine Print ingestion   Kind: additive wire field   Status: open

REQ-DSL-010 and REQ-ING-006. `AMASS` accepts an optional `subtype` naming
a creature subtype from the rules vocabulary. It specifies the subtype
of the Army token to create and the subtype an existing Army gains
(CR 701.47a). Omission retains the Zombie default (CR 701.47d).

The field lets an instruction distinguish the printed type from the
default. Existing JSON and canonical bytes remain unchanged when omitted.
Rust constructors and exhaustive matches must supply the new field.
Older readers reject the extension.

## CR-115 — Turn history, token abilities and search visibility
Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-003, REQ-DSL-010, REQ-LOOP-001 and REQ-ING-006. The interpreter
needs to identify members of the active team, players who declared
attackers this turn and the highest number of spells any one player cast
last turn. Retain attacking players at declaration and reset them on turn
change. Track previous spell counts when definitions read them, including
matches without day or night. Include nonempty histories in canonical
state with distinct tags. Omit the additional bytes for matches without
these observations. Preserve the existing day and night encoding.

The interpreter gains defaulted player and turn queries. Condition
facts let hosts expose history, leadership, designations and opposing
players' permanent counts. Unavailable facts return None. A defaulted
trigger query tests damage from a particular source earlier this turn.
Effect hosts may publish a reveal during a search. Token hosts may register
compiled, copiable abilities from an inline token template. A host that
cannot register such abilities must reject that template before creation.
Existing implementations can continue using the default methods.

## CR-116 — Shared permanents for trial casts
Requested by Fine Print ingestion. Additive. Open.

REQ-ING-010, REQ-ING-010a, REQ-TEST-001. Expose the ordered list of
synthetic permanents used by a trial cast from the support plan. Each
entry supplies its label, sealed definition, seats, tapped and face-down
status, initial counters and initial attachment. Preserve the first-target accessors.
The existing scenario format represents the full setup. No trial-only
definition is included in a distributed card database.

The previous single target could not represent a required selection of
several distinct objects, two different controllers, or a permanent
that must start attached to something. Registration and exported tests
must make the same preparations and check targets normally.

## CR-117 — Through the end of the controller’s next turn
Requested by Fine Print ingestion. Additive wire tag. Open.

REQ-DSL-010, REQ-LOOP-001. Add the duration
`UNTIL_END_OF_YOUR_NEXT_TURN`, an expiry hook containing the player and
creation turn, and a cleanup observation with active players and turn
number. A grant must survive the creation turn and the following turn's
beginning. It expires at cleanup of that player's first subsequent
turn, including an extra or shared turn. The host emits the qualified
cleanup observation. Ordinary end-of-turn hooks accept both observations.

The additional hook uses canonical tag 8. Existing duration encodings,
hook tags and replay bytes are unchanged. Older readers reject the new
duration. Rust consumers matching the enums exhaustively must account
for these variants.

## CR-118 — Crime and mana expenditure occurrences
Requested by Fine Print ingestion. Additive DSL minor change. Open.

REQ-DSL-006, REQ-EVENT-002, REQ-CAST-002. Append `CrimeCommitted`
(`CRIME_COMMITTED`) and `ManaExpended` (`MANA_EXPENDED`) to the event
set. Both name the acting player. One announcement with any number
of qualifying targets commits one crime. Changing targets or copying
a spell on the stack does not announce a new cast. A spell cast from
a copy of a card follows the ordinary cast path.

For expenditure, the positive integer filter `threshold` selects
the occurrence where cumulative mana spent to cast spells this turn
first reaches that amount. A payment crossing multiple thresholds
can satisfy multiple matchers. Neither mana spent on other actions
nor nonmana payments contribute.

Existing wire names, ordering and canonical encodings are unchanged.
Older readers reject the new names. Exhaustive Rust consumers must
handle the two additional variants.

## CR-119 — Publish DSL version 2.1

Requested by Fine Print ingestion. Open.

REQ-DSL-001, REQ-DSL-006, REQ-API-002. Write 2.1 on newly generated
definitions and report that version through the engine API. The additional
trigger event kinds, optional instruction fields and duration in CR-113
through CR-118 expand the closed wire vocabulary. Existing 2.0 records
retain their version and hash. Continue to reject incompatible major
versions and unknown instructions. Older engines require an update to
read the new variants.

## CR-120 — Mandatory additional payment alternatives

Requested by Fine Print ingestion. Additive DSL minor change. Open.

REQ-DSL-008, REQ-CAST-001, REQ-CAST-002. An `ADDITIONAL_COST_REQUIRE`
on a spell may include a nonempty typed `fallbackCost` list, paired with
a nonempty `cost` list. The rule is the only effect of a static ability
functioning on the stack. It has `optional: false` and its keyword is
`ADDITIONAL.` followed by that ability's identifier.

The existing additional-payment selection represents the choice between
these lists. Selecting the slot pays `cost`. Otherwise the caster pays
`fallbackCost`. Exactly one list is locked before payment. The selection
does not use the spell's alternative-cost slot.

Absent fields leave existing encodings unchanged. Rust struct literals
must specify `fallback_cost`. Older readers may treat the field as opaque,
so a card using it requires the updated rules engine.

## CR-121 — Players associated with an object

Requested by Fine Print ingestion. Open. REQ-DSL-003, REQ-ARCH-002.

Add the references `CONTROLLER_OF` and `OWNER_OF` with one member `of`
naming an object reference. The object can be a source, target, attachment,
bound, chosen, linked or remembered object. The relation cannot be nested
or applied to an explicitly player-only reference. Retain the target slot
and variable binding inside the reference for ordinary linting. Use the
object's last known characteristics when it leaves during resolution.
An object without a controller, an unavailable target, or a player who
left yields no such recipient. Existing encodings are unchanged.

## CR-122 — Control follows the source of a continuous effect

Requested by Fine Print ingestion. Open. REQ-DSL-008, REQ-LAYER-002,
REQ-LAYER-005, REQ-CORE-006.

A characteristic modification with op `SET_SOURCE_CONTROLLER` and no
parameters belongs to layer 2 (CR 613.1b). For a static effect use the
controller of the source as evaluated at this step of layer 2. Read it
once for the entire affected set. Use that same rule when testing
dependency order (CR 613.8a). A change of the source's controller can
change what the effect does even when the affected set stays the same.
Use the stored controller for a resolved effect or if no source controller
is available.

Append `LayerModification::SetSourceController` with canonical tag 18
and no payload, add its state wire variant and expose
`SET_SOURCE_CONTROLLER` in API inspection. The existing
`SetController` still names a fixed player. Existing encodings stay
unchanged. Readers need the new variant for states that use this effect.

## CR-123 — Activation windows for upkeep and combat

Requested by Fine Print ingestion. Additive DSL minor change. Open.

REQ-DSL-007, REQ-DSL-013, REQ-CAST-001. Extend `ActivationTiming` with
`YOUR_UPKEEP`, `UPKEEP`, `OPPONENT_UPKEEP`, `YOUR_TURN_BEFORE_ATTACKERS`,
`DECLARE_ATTACKERS`, `DECLARE_BLOCKERS` and `END_OF_COMBAT`. These
windows require the specified step or the part of the controller's turn
before the declare attackers step. They do not require an empty stack.

Existing encodings retain their meaning. Old readers must reject the new
values. The action generator reports an unmet new timing as
`TimingRequirement::ActivationWindow` carrying the required timing.

## CR-124 — Targeting history by player

Requested by Fine Print ingestion. Additive. Open.

REQ-EVENT-002, REQ-CAST-002, REQ-LOOP-001, REQ-NFR-006. The boolean
`firstByController` filter on `BECAME_TARGET` observes the first time
each object becomes a target of a spell or ability controlled by that
player in the turn. Count actual target changes as well as announcements.
An object appearing in several slots of one announcement counts once.
Changing control does not reset a record. A new incarnation has a new id.

For matches with a reader, clear the history when a turn starts and
include it in loop comparisons. When nonempty, encode the literal bytes
`targeted-by-this-turn` after the attacking-player history and before
speed history, followed by a canonical map from player ids to sets of
object ids in ascending order. Empty maps add no bytes. This history is
private to the engine and does not appear in public choices.

## CR-125 — Attack counts and power at declaration

Requested by Fine Print ingestion. Additive. Open.

REQ-CORE-006, REQ-LAYER-003, REQ-LOOP-001, REQ-NFR-006. CR 508.1,
508.4, 608.2i. A declaration records each attacking incarnation, its
controller and the directly attacked player, if any. A creature attacking
a permanent has no direct player target. A creature put onto the battlefield
attacking did not attack. Count distinct attackers and attacked opponents
over the turn. Sum the declared power for each controller separately
each combat. Later control changes and zone changes do not revise these
facts. The engine tracks only facts read by the match.

Include both histories in loop comparisons. Before the attacking-player
history encode nonempty histories in order. Write the literal bytes
`attack-history` followed by the canonical sorted set of triples of object
id, player id and optional player id. Write `attack-power` followed by the
canonical map of player id to optional signed power. An indeterminate sum
is absent. Empty histories add no bytes.
Clear both at the next turn and the power map at end of combat.

## CR-126 — A single untap step for one or more permanents
Requested by Fine Print ingestion. Additive rule parameters. Open.

REQ-DSL-010, REQ-ING-006. A resolved UNTAP_RULE with untaps=false,
objects and nextUntap=OBJECT_CONTROLLER or CONTROLLER places a restriction
on each identified permanent. The former applies to that permanent's
controller, the latter to the effect's controller. The next applicable untap
step consumes it even if nothing untaps. The host stores the restriction
on each affected object, independently of the source, in the existing
designation store. PERMANENT denotes no additional calendar expiry. No
new duration variant, event, public field or encoding is required. Existing
untap rules and exertion continue to use their own timing.

## CR-127 — Power-up activation body

Requested by Fine Print ingestion. Additive keyword parameter. Open.

REQ-DSL-014, REQ-CAST-001, REQ-ING-006. `POWER_UP` can carry an optional
`ability` parameter containing a typed activated ability in addition to
the required `cost`. Its single mana cost agrees with the declared cost.
The ability must have a nonempty effect, no other source zone, no extra
limits and no loyalty or mana classification. The expansion supplies its
identifier and once-per-game limit. Target slots, conditions and timing
are preserved. The source's mana cost reduces only that activation during
the turn the permanent entered.

Cost-only instances remain readable. They still lack a playable effect,
so the host rejects them. Older readers reject the new parameter.

## CR-129 — Casting outside sorcery timing

Requested by Fine Print ingestion. Additive. Open.

REQ-CORE-006, REQ-CAST-001, REQ-LOOP-001, REQ-NFR-006. CR 307.5a,
514.3a, 603.7. Record only spells with a cleanup sacrifice clause
cast outside the sorcery window. On leaving the stack remove the
spell id. If the spell became a permanent, schedule its one-shot
trigger through the delayed trigger registry. A countered spell
and a spell copy that was never cast do not schedule a trigger.

Include this set in loop comparisons. Immediately before the optional
attack history, encode the literal bytes `cleanup-spells` followed by
the canonical ascending set of stack object ids. An empty set adds
no bytes. This field is private and has no effect on player choices.

## CR-130 — Pinned digital definitions in trial casts
Requested by Fine Print ingestion. Additive smoke planning API. Open.

REQ-ING-010, REQ-ING-010a, REQ-FMT-004. Share
`support::smoke::digital_dependencies(&CardDefinitionDSL)` between the
registrar and exported scenario generator. Return the distinct external
definition IDs required by named digital actions in any branch. A self
reference remains local. Reject malformed IDs and require a sealed
dependency, independent of the order of distinct definitions in the batch.
Only the referenced definitions belong in the trial catalog. No native
instruction wire format, database schema or game-state encoding changes.

## CR-131 — Triggered mana in payment previews

Requested by Fine Print ingestion. Additive output member. Open.

REQ-CAST-001, REQ-API-002, REQ-ING-009. Add `ManaOutput.triggered` as
an ordered vector of fully attributed mana units. The constructor supplies
an empty vector. Append these units after the activating source's output
when scoring and simulating automatic payment. Preserve the triggered
source, snow qualification, spending restrictions and riders separately.
The live host uses the same accounting for immediate mandatory mana
triggers (CR 605.1b, 605.4a). No new choice payload or wire field.

## CR-134 — Explicit game results during resolution

Requested by Fine Print gameplay. Additive native registry entry and API
reason. Open.

REQ-DSL-015, REQ-API-002. Register `native.game.result@1` with a strict
player selector and outcome WIN or LOSE. It declares no continuous
effects or layers. The live host checks prohibitions and resolves all
affected seats at once. Add GameOverReason::Effect after Draw to retain
the existing canonical ordinals. Simultaneous losses with no remaining
player use Draw. A nonterminal loss still follows the existing departure
procedure. Invalid parameters fail through the ordinary native error path.

## CR-128 — Battlefield entries this turn

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-003, REQ-CORE-006, REQ-EVENT-002, REQ-LOOP-001. CR 400.7,
603.4, 603.6a, 603.10. Add `PERMANENTS_ENTERED_THIS_TURN` to
`HISTORY`, with the same optional `where` predicate as
`CREATURES_DIED_THIS_TURN`. Count each actual entrant, including tokens.
Evaluate its characteristics and controller immediately after the event.
Changes of control, later departures and a new incarnation do not rewrite
earlier observations. All members of a simultaneous batch count before
checking intervening conditions.

The interpreter environment exposes these private views as a borrowed
slice, empty by default. Matches with a reader retain them until the next
turn and compare them for loops. In the checkpoint, directly before speed
history, a nonempty sequence adds the literal bytes
`permanents-entered-this-turn`, its canonical length and the views in
event order. Encode fields in ObjectView declaration order, omitting the
constant battlefield zone and using the LKI characteristic encoding.
The views are never sent to players. Empty history adds no bytes.

## CR-132 — Exile on a battlefield departure this turn

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-010, REQ-EVENT-001, REQ-ING-006. CR 400.7, 514.2, 611.2,
614.1, 616.1, 700.4. A resolved ZONE_RULE with action EXILE_IF_DIES,
objects and duration UNTIL_END_OF_TURN marks the selected permanent
incarnations with the designation exileIfDies. For each marked permanent
a proposed move from battlefield to graveyard has a replacement changing
the destination to exile. Use the ordinary replacement ordering, including
state-based actions. Changes of controller or abilities do not remove the
mark. The mark expires on departure or in cleanup, including for phased
out permanents. Existing canonical designation encoding applies.

## CR-136 — Per-mode limits for triggered abilities

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-005, REQ-DSL-008, REQ-EVENT-002, REQ-CORE-006, REQ-LOOP-001.
CR 400.7, 603.3b–d, 700.2. On a triggered ability, the optional mode
set member `oncePer` is `TURN` or `OBJECT`. Each mode can be chosen once
per turn or once for this instance of the source, respectively. Ordinary
spell and activated mode sets reject the field. Absence preserves existing
behavior. The placement environment reports prior choices, defaulting
to no history. Include earlier choices in the current placement. A mode
is used on announcement, even if the ability never resolves. A change
of control does not clear choices. A new incarnation starts fresh.

Include these records in loop comparisons. Before speed history encode
nonempty history as the literal bytes `trigger-modes-chosen` then a canonical
map keyed by (source object id, ability instance id, zero-based mode index)
whose boolean is true for TURN. Discard turn entries at the start of the
next turn. Empty history adds no bytes. Do not expose this internal map
through the public state or choice payloads.

## CR-138 — Choosing cards in a single graveyard

Requested by Fine Print ingestion. Additive wire extension. Open.

REQ-DSL-005, REQ-CAST-001, REQ-CAST-003, REQ-EVENT-002, REQ-NET-003.
A target slot with optional boolean singleGraveyard set to true requires
an exclusively GRAVEYARD selector. All selections for that slot must be
from one graveyard. Other slots are independent. Keep normal per-target
legality checks at resolution. Pending CHOOSE_TARGETS slots can carry
groups of legal targets. A nonempty list requires the entire selection
to be contained in one group. Retained targets for a copy may appear in
the groups. Groups contain only references already visible in legal or
current. The wire member groups is absent for unrestricted slots.

Keep the canonical bytes of all existing target slots. For grouped
slots, between max and legal, write the previously unused length escape
0xffffffff followed by u64 zero and the canonical vector of groups in
deterministic order. Normal lengths that use the escape have a following
u64 value of at least 0xffffffff.

## CR-137 — Counter placement restrictions

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-010, REQ-DSL-013, REQ-CORE-006, REQ-LAYER-003. CR 101.2,
118.3, 122.5, 122.6. Add the default EffectHost method
`can_put_counter(object, kind)` returning true. The MOVE_COUNTERS
instruction consults the destination before removing anything from the
source. A game host can restrict placement by object and kind, including
costs and counters placed as a permanent enters. The existing open
PROHIBITION rule uses action PUT_COUNTERS, an object or player selector
and an optional counterKind. Omission of counterKind covers all kinds.
No new state, wire encoding or exposed information.

## CR-140 — Spell origin predicates

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-003, REQ-ING-009, REQ-CAST-002, REQ-CORE-003. CR 400.7d,
601.2a, 601.2i, 707.10. The interpreter environment may return the
zone id from which a source was cast, defaulting to no known origin.
A permanent can use the move of the specific spell that became it.
Do not follow later changes of zone. A copy without a cast has no
origin. No private object identity is disclosed.

Reserve numeric MEMORY keys source.castFromGraveyard,
source.castFromOwnGraveyard, source.castFromExile, source.castFromHand,
source.castOutsideHand, source.castFromLibrary and source.castFromCommand.
They return one if the known origin matches and zero otherwise. The hand
and own graveyard tests refer to the evaluating controller's zones.
Unknown origin never satisfies the outside-hand test.

## CR-141 — Exerting a permanent

Requested by Fine Print ingestion. Additive DSL minor change. Open.

REQ-DSL-006, REQ-CORE-006, REQ-LAYER-003, REQ-EVENT-002. CR 508.1g,
607.2h, 701.43. Append `Exerted` (`EXERTED`) to the event set.
The occurrence identifies the permanent and the exerting player. For
an optional ATTACK_COST with keyword EXERT, a linkId and no separate
cost, the player can choose to exert the attacking source. The resulting
event carries paidCost equal to that linkId. Only the linked payment
can satisfy a trigger requiring that value. Exerting in another way
emits the general occurrence without paidCost. Declining emits nothing.

Existing encodings remain unchanged. Older readers reject the new event
name. Exhaustive Rust consumers must handle the appended variant.

## CR-144 — Optional payments that create a reflexive trigger

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-010, REQ-ING-009, REQ-EVENT-002. CR 118.12, 603.12, 603.3d.
REFLEXIVE_TRIGGER takes exactly one of the existing nonempty
ifActionTaken instruction array or a nonempty payment cost array.
For a payment, ask the controller whether to pay once during resolution.
Declining or being unable to pay creates no trigger. Successful payment
queues exactly one trigger independent of the events making up the cost.
Choose its targets at placement, never on the original spell or ability.
The action form and its occurrence counting are unchanged. Existing
documents serialize identically.

## CR-142 — Stack targets and counter destinations

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-005, REQ-DSL-010, REQ-CAST-001, REQ-CAST-002. CR 113.9,
115.5, 118.12a, 400.3, 405.4, 608.2b, 701.6a-b. TargetSlotAST
accepts optional stackKind SPELL, ACTIVATED, TRIGGERED, ABILITY, or
SPELL_OR_ABILITY on a stack-only selector. This includes ability
instances without associated zone cards. Recheck membership and
controller on resolution. Preserve the original cost and source.

COUNTER_SPELL adds optional abilities for explicit ability counters,
destination EXILE, HAND, LIBRARY_TOP or LIBRARY_BOTTOM for spells,
and genericUnless for a computed generic payment in place of unless.
The two payment forms are mutually exclusive. A direct destination
is not a second zone change after countering. The host can identify
and cancel stack abilities. Card-only effect hosts see none.

## CR-146 — Printed activation permission

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-007, REQ-ING-006, REQ-CAST-001. CR 602.2, 602.2a, 602.5.
An activated ability may specify `activators` as `ANY_PLAYER` or
`OPPONENTS`. Omission keeps the controller or owner rule. This form
is for ordinary battlefield activations with mana or life costs.
The source keeps its controller. The activator pays and controls
the ability on the stack. ActivationFacts.permitted_activators is
the optional list of players permitted by the printed clause.
An empty list permits nobody. Ordinary timing and usage limits apply.

## CR-149 — Trigger suppression and additional occurrences

Requested by Fine Print ingestion. Additive DSL minor change. Open.

REQ-DSL-008, REQ-DSL-013, REQ-EVENT-002. CR 603.2c–d, 603.10.
Append `TriggerRule` (`TRIGGER_RULE`) to the rule set. The trigger
procedure reads `action` (`SUPPRESS` or `ADDITIONAL`), optional event
`kinds`, optional `causes` selector and optional `objects` selector on
the permanent with the ability. Suppress matching events before grouping.
Each applicable additional rule contributes once to each resulting group,
never to an additional occurrence, a delayed trigger or a reflexive
trigger. Each occurrence respects the ability's own limits.

Existing encodings remain unchanged. Older readers reject the new rule
name. Exhaustive Rust consumers must handle the appended variant.

## CR-150 — Selectors for cards with a stated name

Requested by Fine Print ingestion. Open. REQ-DSL-003, REQ-ING-006,
REQ-ING-008. CR 201.2a, 701.23b, 702.124j. Add HAS_NAME with a value
of type WordRef to the existing predicate set. Test membership in
the object's current English names. An object with no names never
matches. The existing shape and bytes of other predicates do not
change. Named searches still use hidden-zone search rules, the
searching player chooses, and the library is shuffled after a search.

## CR-147 — Combat and turn declaration history

Requested by Fine Print ingestion. Additive. Open.

REQ-EVENT-002, REQ-ING-009, REQ-CORE-006. CR 508.1, 508.4, 509.1,
509.4, 603.4. Preserve the identities of declared attackers and
blockers for HAS_DESIGNATION conditions attackedThisCombat,
blockedThisCombat and blockedThisTurn. These complement attackedThisTurn.
Putting a creature into combat is not declaring it. Changing controllers
does not change the declaring object. Reentry produces a new identity.
The optional combat-declarations checkpoint section precedes lands,
encoding a sorted map of the requested facts to sorted object IDs.
Omit it when empty. Combat facts expire as combat ends and turn facts
expire on the next turn. No change to the ability wire format.

## CR-151 — Entering and becoming prepared

Requested by Fine Print ingestion. Open. REQ-DSL-009, REQ-DSL-010,
REQ-SBA-001, REQ-ING-006. CR 723.3a-c, 702.26b-c, 704.5e. Reuse
MODIFY_EVENT's entry map with a boolean prepared field set to true.
SET_DESIGNATION on SELF with kind prepared sets or clears the
designation. Preparing a permanent without a prepare spell or
preparing one twice has no effect. The prepared permanent's
controller creates exactly one linked copy in exile as the permanent
becomes prepared or phases in prepared. Other keywords and wire
documents are unchanged.

## CR-153 — Loss of card types in layer four

Requested by Fine Print ingestion. Additive engine change. Open.

REQ-ING-008, REQ-LAYER-001, REQ-LAYER-003, REQ-LAYER-005.
CR 205.1a, 205.3d, 613.1d. Append `RemoveCardTypes` with a sorted set of
card type names to `LayerModification` and its snapshot form. Layer four
applies the subtraction to the live card types. Retain other types and
supertypes, and retain subtypes still shared with a remaining type.
The static operation `REMOVE_CARD_TYPES` takes `cardTypes`.

Canonical tag 19 is new. Earlier assignments and previously representable
snapshots are unchanged. Exhaustive Rust consumers must handle the
appended variant. Old readers cannot consume a snapshot containing it.

## CR-148 — Blight and mill as costs

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-007, REQ-ING-006, REQ-CAST-001, REQ-CAST-002. CR 118.3,
601.2h, 602.2b, 605.1a, 701.17, 701.68. Add BLIGHT and MILL cost
nodes with a required amount expression. Blighting places that
many -1/-1 counters on one creature the payer controls and then
records the keyword action. Milling requires sufficient library
cards, is paid late in library order and disqualifies an activated
ability from being a mana ability. CostHost adapters without the
corresponding operation refuse payment.

## CR-152 — Printed leader eligibility and pregame markers

Requested by Fine Print ingestion. Open. REQ-FMT-002, REQ-ING-006.
CR 103.6a, 702.124j-m, 903.3a. The pregame host consumes the existing
BEGIN_ON_BATTLEFIELD marker. A printed permission to designate this
card as leader emits LEADER_ELIGIBLE and must set leaderEligibility.
The format reads that field before the game. CHOOSE_A_BACKGROUND,
DOCTORS_COMPANION and PARTNER_WITH use their existing format keys.
PARTNER_WITH has one required string parameter with. It also creates
a targeted optional library search on entry. No source tags alone
may confer eligibility or confer a search ability.

## CR-154 — Additive color changes

Requested by Fine Print ingestion. Open. REQ-DSL-008, REQ-LAYER-001.
CR 105.3, 205.1a-b, 611.2c, 613.1d-g, 613.4b. ADD_COLORS on layer
5 takes the same colors array as SET_COLORS and maps to the existing
AddColors modification. It preserves prior colors. An effect setting
only creature subtypes preserves unrelated subtypes. Previous wire
encodings are unchanged.

## CR-155 — Search, shuffle and put on top

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-010, REQ-ING-006, REQ-ING-010, REQ-CORE-006. CR 701.23,
701.24b, 401.4. Add optional boolean `shuffleFirst` to SEARCH_LIBRARY.
Absent or false preserves current behavior. True requires `LIBRARY` and
`TOP` without tapped entry. Search and reveal as requested, shuffle only
the remaining cards, and put the found cards on top in chosen order.
The searcher knows their positions. All players know them when revealed.
An empty selection still shuffles. The host hook
`EffectHost::shuffle_except_top` defaults to the existing shuffle for empty
selections and an explicit error for nonempty ones. Existing constructors
use `shuffle_first: None`, retaining their wire bytes.

## CR-156 — Proposal-dependent activation costs

Requested by Fine Print ingestion. Open. REQ-CAST-001, REQ-LAYER-003.
CR 601.2c, 601.2f, 602.2b, 702.6. ActivateState::refresh_activation_costs
receives the request and completed proposal within the reversible activation
transaction before the reduction order and total cost are fixed. Its default
does nothing. Hosts can retain only reductions or taxes applicable to the
announced targets. Existing wire data and independent cost stages are unchanged.

## CR-157 — Aura hosts outside the battlefield

Requested by Fine Print ingestion. Open. REQ-ZONE-001, REQ-CAST-002,
REQ-SBA-001. CR 303.4a-d, 400.7, 701.3d and 702.5a-c.
AttachTarget::Card(ObjectId) records a public graveyard object with canonical
tag 0x02. Existing permanent and player encodings are unchanged. The wire
view uses the existing public object reference. Only a card in a graveyard
can be selected for this variant. A zone change severs the attachment even
if the same physical card immediately returns. Enchant selectors can also
check the presence of another Aura and the leader designation.

## CR-158 — Selected counter costs

Requested by Fine Print ingestion. Additive. Open.

REQ-DSL-007, REQ-ING-006, REQ-CAST-001, REQ-CAST-002. CR 118.3,
122.1, 601.2h and 602.2b. Add REMOVE_SELECTED_COUNTERS with required
from selector, amount expression and among boolean, and optional nonempty
kind. With among false, choose a single object holding enough counters.
With among true, the payer may distribute the cost across matching
objects. Without kind, any combination of kinds pays the required total.
Resolve all choices before removing the counters simultaneously.
CostHost adapters without this operation refuse positive payments.

## CR-159 — Non-targeting selection at resolution

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-009, REQ-ING-010, REQ-CORE-006. CR 115.10,
608.2d, 608.2h, 609.3. Append `CHOOSE_FROM{choice,bind,body}` to the
instruction catalogue, preserving all 72 existing names and their order.
Require OBJECTS with SELECTOR candidates, a maximum and either minimum
or upTo, a valid bound variable, and a non-empty instruction body.
Evaluate the selector and bounds at resolution. The chooser selects
distinct available identities in one request before any body effects.
Run the body once with that immutable group bound locally, even for
an empty group. Each action on the group remains simultaneous.
A choice alone does not target the selected objects. Existing validation,
hidden-choice, interruption, work-limit and replay rules apply.

## CR-160 — Printed digital intensity and Chorus spells

Requested by Fine Print ingestion. Open. REQ-FMT-004, REQ-ING-006.
The opt-in ext.digital format adds STARTING_INTENSITY with one positive
integer parameter initial, the digital spell subtype Chorus, and
native.digital@1 INTENSIFY with group SELF, CHORUS or SAME_NAME.
A read of MEMORY intensity uses the individual physical card's current
edit, falling back to its own printed value. Group edits evaluate the
controller's owned cards together across zones. Existing INTENSITY calls
and their parameters are preserved. Ordinary type vocabulary validation
does not admit Chorus. These are digital extension semantics only.

## CR-163 — Aura token attachment on entry

Requested by Fine Print ingestion. Additive. Open.

REQ-SUB-001, REQ-DSL-010, REQ-ING-009, REQ-EVENT-001. CR 303.4f–g,
303.7, 701.7b. CREATE_TOKEN accepts an optional `modifiers.attachedTo`
object reference for Aura tokens. Fix one permanent as the host for
this creation and duplicates made by replacement. Enchant restrictions
and protection apply on entry. An absent or illegal host cannot be replaced
by another choice. Ordinary Aura entry remains separate. A new
`TokenHost::emit_attached_tokens` hook receives just the relevant batch
and its fixed host, and defaults to an unsupported error.

## CR-161 — Copying a selected object as a permanent enters

Requested by Fine Print ingestion. Open. REQ-DSL-009, REQ-ING-006,
REQ-EVENT-001, REQ-LAYER-001. CR 614.12, 616.1c, 707.2, 707.5, 707.9.
The additive COPY_ENTRY replacement operation is restricted to a single
COPY_ETB replacement on the entering object. Its unbounded selector uses
one public zone (battlefield or graveyard). The affected player may decline
an optional replacement. Apply the chosen object's layer-one copiable
values with optional characteristic exceptions in except and additional
permanent abilities in grants. The optional tapped flag modifies entry
only. Existing copyFrom operations and wire encodings remain unchanged.

## CR-162 — Damage prevention by source and by event

Requested by Fine Print ingestion. Open. REQ-DSL-010, REQ-EVENT-001.
CR 615.1a, 615.2, 615.7, 615.10 and 615.12.
PREVENT.source restricts the prevention shield to the resolved set of
object identities. The registry appends a tagged map of such restrictions
when nonempty and preserves existing encodings when absent. For printed
DAMAGE_DEALT prevention, combat and source predicate filters are checked
on the proposed damage. A printed amount applies per event, independently
of the shared remaining pool of a resolved shield.

## CR-167 — Copiable token exceptions

Requested by Fine Print ingestion. Additive. Open.

REQ-OBJ-002, REQ-DSL-010, REQ-ING-009, REQ-CORE-006. CR 707.9a–d.
Append `CopyException::RemoveSupertypes` (canonical tag 13) and
the corresponding checkpoint variant. The open copy exception map
accepts `removeSupertypes` to remove individual supertypes without
affecting the rest. A token copy can also gain copiable abilities
through `except.compiledAbilities`, in the same typed format as an
inline token. The abilities use the new token's scope.

## CR-165 — Aggregate a characteristic over selected objects

Requested by Fine Print ingestion. Open. REQ-DSL-003, REQ-ING-006,
REQ-CORE-001. CR 107.1b, 107.2, 608.2h. The additive value expression
`AGGREGATE` takes `op` (SUM, MAX, MIN), `attr` (POWER, TOUGHNESS,
MANA_VALUE) and an object `selector`. It reads each defined characteristic
with the same selection and last-known information rules as DISTINCT.
Preserve signed values, saturate the sum as for other arithmetic and
return zero when there are no defined values.

## CR-168 — Counted returns as a single payment

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-007, REQ-ING-006, REQ-CAST-001, REQ-CAST-002. CR 118.3,
118.9, 601.2h and 602.2b. Allow an optional count expression on
RETURN_TO_HAND. Without count the existing selector and one-object
payment remain unchanged. With count choose that many distinct eligible
permanents in a single selection. Apply one group movement to owners'
hands. If insufficient objects are eligible, no partial payment occurs.

## CR-170 — Simultaneous damage assignments

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-006, REQ-CORE-006. CR 120.2b, 120.4, 608.2h, 700.1.
Append DEAL_DAMAGE_GROUP to the instruction catalogue, keeping
all existing names in order. Its body requires two or more DEAL_DAMAGE
instructions, each without a division or choice. Fix all legal recipients,
sources and amounts before any damage is dealt. Sum amounts from the same
source to the same recipient and emit a single simultaneous event batch.

## CR-171 — Copying and doubling counters

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-009, REQ-EVENT-001, REQ-CORE-006. CR 122.8, 608.2h.
Append `COPY_COUNTERS{from?, objects, kind?}` to the operation
catalogue. Recipients use their own counter amounts when `from` is
absent. Otherwise only a single source object supplies amounts,
including its last known information on departure. With no such source
nothing is put on the recipients. Omit `kind` for all positive amounts
or supply one nonempty counter kind. Lock all amounts before additions
and submit a single simultaneous batch without removing counters.

## CR-173 — Exerting the source as an activation cost

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-007, REQ-ING-006, REQ-CAST-001, REQ-CAST-002. CR 118.3,
601.2h, 602.2b, 701.43. Append EXERT_SOURCE to the cost catalogue.
This node has no parameters. Exert the source for its payer. Tapping,
if required, is a separate part of the same activation payment.
An unsupported host or an absent source fails payment. A successful
payment uses the same exert event and untap restriction as combat.

## CR-172 — Search a library and a graveyard together

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-CORE-004, REQ-ING-009. CR 701.23a–e, 701.23i,
701.24b, 401.4. Add optional boolean `includeGraveyard` to
`SEARCH_LIBRARY`. Absent or false keeps the existing library-only behavior.
True includes matching cards in the same player's graveyard in one decision
with the same total bound. A public match counts toward the minimum unless
the effect allows fewer cards. Exclude this option from `shuffleFirst`,
which never moves its selected library cards into a new zone.
When searching the library and/or graveyard, the player chooses the zones
at resolution. Only searching the library calls the library search hooks
and performs the subsequent shuffle. No new fields are emitted by old
constructors.

## CR-175 — Counter distribution

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-009, REQ-CAST-001, REQ-EVENT-001. CR 601.2d,
603.3d, 608.2b, 608.2d. Add `divided?:bool` to `PUT_COUNTERS` with the
same division semantics as `DEAL_DAMAGE`. When absent or false, each
recipient receives the full count as before. When true, count is a
total and each selected recipient must receive at least one. Announce
targeted divisions with the targets. Illegal recipients lose their
shares without redistribution. Untargeted divisions are made during
resolution. Apply the resulting additions simultaneously.

## CR-177 — Optional simultaneous actions

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-API-002, REQ-ING-009. CR 101.4, 608.2d, 701.23i.
An optional `bind` on MAY lets each player in the selector decide in APNAP
order before a simultaneous action. Evaluate the body once with this
scoped player group bound to those who opted in. Skip the body if nobody
did. Absent `bind`, retain the existing single decision and serialization.

## CR-179 — Battlefield entry modifiers for moves

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-009, REQ-EVENT-001, REQ-CAST-002, REQ-CORE-006.
CR 122.6, 400.7, 508.4, 603.6, 614.12. Extend `MOVE` with optional
`entryCounters` (a nonempty map of nonempty counter kinds to value
expressions) and optional boolean `attacking`. Counter amounts are
evaluated once before moving. Positive amounts add to each specified
entrant's counters on entry. A true flag puts each eligible entrant
into combat attacking, without declaring an attacker. Both modifiers
apply only to the requested objects that actually enter the battlefield.
Reject non-battlefield destinations with entry counters or attacking
enabled. Omitted modifiers preserve existing serialized forms.

## CR-176 — A choice within the printed activation cost

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-007, REQ-ING-006, REQ-CAST-001, REQ-CAST-002. CR 118.3,
601.2b, 601.2f-h, 602.2b. Append PAY_ONE_OF with an options array of
two distinct costs. Each option is fixed mana, a positive fixed life
payment or a fixed positive discard or sacrifice. A nonmana,
nonloyalty activation can have one such node, at top level. The
caster's existing alternative-cost index selects exactly one option.
All other printed costs remain mandatory, and a missing or out-of-range
selection cannot pay the cost. The ability remains one activation
with one set of usage limits, targets and effects.

## CR-180 — Choosing a creature type on resolution

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-008, REQ-DSL-010, REQ-LAYER-003, REQ-ING-006/008. CR 205.1a-b,
205.3m, 608.2d, 611.2c, 613.1d. Reserve CHOOSE_CREATURE_TYPE within
the existing opaque modification map for a resolved layer 4 CHAR
effect. Its only parameter is the required boolean keep. Choose one
creature subtype from the rules vocabulary during resolution. Apply
ADD_TYPES if keep is true or SET_TYPES otherwise, setting only the
creature subtype group and preserving unrelated subtypes. The
affected objects and duration follow CREATE_CONTINUOUS_EFFECT. No
new instruction, choice-response type or persistent source key.

## CR-181 — Calculated base characteristics of a created token

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-DSL-011, REQ-ING-006. CR 107.3, 111.3, 608.2h, 701.7a.
The existing open CREATE_TOKEN inline map accepts a strict
ValueExpressionAST in power or toughness alongside the existing safe
integer form. Registration decodes both operands. Evaluate both in the
creating instruction's context before any token enters. Each resulting
token carries fixed, copiable numbers for these characteristics. No
new fields, choice type or token-definition encoding.

## CR-183 — Required resolution payments

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-009, REQ-CAST-002, REQ-CORE-006. CR 118.12, 608.2d.
Extend `UNLESS` with optional boolean `mandatory`. When true,
attempt the cost without a decline prompt and execute `ifPaid` on
success or `body` otherwise. Require a single sacrifice, discard, return
to hand, exile by count or counter removal of exactly one object or
counter. These unit costs avoid partial execution of multiple required
actions. Normal cost choices remain replayable. False and omission
retain the optional payment procedure, with omission preserving the
existing encoding.

## CR-184 — Doubling power and toughness on resolution

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-008, REQ-DSL-010, REQ-LAYER-003, REQ-ING-006. CR 608.2h,
611.2c, 701.10b-c. Reserve DOUBLE_POWER, DOUBLE_TOUGHNESS and
DOUBLE_PT in the open modification map of a resolved, non-CDA layer
7c CHAR effect with an explicit selector. They take no parameters.
Sample all affected creatures before registering the group. Each
receives its own signed change equal to the respective current value
of each doubled characteristic. Store ordinary fixed MODIFY_PT parts
with one shared timestamp and expiry. No new persistent operation.

## CR-185 — Playing or casting during a later turn

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-CAST-001, REQ-ING-006. CR 305.1, 400.7, 400.7j,
601.2a, 701.18b. Reserve three values of the existing optional
PLAY_PERMISSION_GRANT.alsoAs string. CAST_ONLY withholds permission
to play lands. PLAY_DURING_NEXT_TURN and CAST_DURING_NEXT_TURN
require UNTIL_END_OF_YOUR_NEXT_TURN and apply only once the granting
player's next turn has begun. The latter also withholds permission
to play lands. The object ID, timing restrictions, other independent
permissions, payment requirements and cleanup hook still apply.

## CR-182 — Beholding an object as a cost

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-007, REQ-ING-006, REQ-CAST-001, REQ-CAST-002. CR 118.3,
601.2h, 602.2b, 701.4. Append BEHOLD to the cost catalogue. Require
a selector testing the printed quality in HAND and BATTLEFIELD,
without a count or ordering, and a boolean exile. The payer chooses
exactly one matching card in their hand to reveal or one matching
permanent they control. If exile is true, move that same object to
exile as part of payment. CostAction::Behold carries this flag to the
host. Evaluate any test of the object's quality at payment time.

## CR-186 — Reveal or exile a library prefix until a condition is met

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-006, REQ-API-002. CR 400.7j, 608.2c,
608.2h, 609.3, 701.13a, 701.20a-b. Append LIBRARY_UNTIL with
required player, filter (PredicateAST) and nonempty body, optional
count (ValueExpressionAST, default one) and exile (boolean, default
false). Process the named player's library from the top through the
requested number of matches, or exhaustion. Reveal each card or
exile it face up and test the surviving exile object. Never inspect
the next card after the bound. The nested body runs once with local
object lists $libraryBatch, $libraryMatched and $libraryOther for
the processed cards, matches and nonmatches. An empty library binds
three empty lists. A nonpositive count processes no cards. Restore
any shadowed variables when leaving the body.

## CR-187 — Turn-scoped delayed triggers

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-009, REQ-EVENT-002, REQ-CORE-006. CR 603.7a–c,
400.7, 500.1, 514.3a. Extend `CREATE_DELAYED_TRIGGER` with optional
boolean `thisTurn`. True limits detection to the remainder of this turn,
including additional cleanup steps. Already queued instances survive.
`oneShot` independently controls whether the first match consumes the
registration. Captured objects retain their original identities. False
and omission retain unrestricted timing. Omission preserves the existing
wire representation and replay state.

## CR-189 — X-dependent target counts

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-005, REQ-CAST-001, REQ-EVENT-002, REQ-ING-009. CR 107.3a,
107.3f, 107.3j, 601.2b–c, 603.3d, 707.2. Target slots accept an
optional `xBound` enum when min is zero and max is 4294967295.
EXACT requires X distinct legal targets and UP_TO allows zero through
X. Bind X before choosing targets, including for copies and triggered
abilities. Use zero when X is absent. Apply existing division and
zone grouping restrictions after binding X. Fixed slots retain their
wire encoding when the field is absent.

## CR-190 — Restrict a colored reduction to its named colors

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-008,
REQ-ING-009, REQ-CAST-001/002. CR 101.1, 118.7b–d, 601.2f.

Reserve optional `coloredOnly: true` for COST_REDUCTION with a
nonempty list of fixed colored PAY_MANA symbols. Never substitute
generic mana for missing colored mana when the flag is present.
Otherwise apply the usual generic fallback independently for each
symbol. Preserve existing encodings when the field is absent.

## CR-188 — PREVENT and chosen sources of damage

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-010, REQ-EVENT-001,
REQ-ING-006, REQ-CORE-006. CR 609.7a–b, 615.2, 615.5, 615.12.

Add independent optional Boolean fields `chooseSource` and `nextTime` to
PREVENT. Preserve absent versus false. Choosing a source uses a public
object choice at resolution, retaining the selected identity and its optional
source filter for rechecking before damage. A one-use effect consumes only
on matching damage. EffectHost can report additional referenced damage
sources. Extend the replacement registry's canonical state only when a
chosen-source effect is present.

## CR-191 — Scoped coin flips and die rolls

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-ING-009, REQ-EVENT-002, REQ-CORE-006. CR 705,
706, 608.2d. Append `RANDOM_TRIAL{player,action,sides?,modifier?,body?}`.
`ROLL_DIE` generates one integer from 1 through `sides` (positive u32,
default 6) and adds the optional value expression. `FLIP_COIN` asks
for heads or tails before drawing one outcome and forbids die fields.
Each procedure uses the game PRNG. The optional nonempty continuation
receives the modified die result or win (1) or loss (0) as scoped
`MEMORY trial.result`. Event detection precedes the continuation.
No random result persists as an unscoped player or source fact.

## CR-192 — Choose a basic land type during resolution

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-008,
REQ-ING-006/009, REQ-LAYER-001/003. CR 205.1a–b, 305.6–7, 608.2d.

Allow `CHOOSE_BASIC_LAND_TYPE` only on a resolving layer 4 CHAR
modification without a CDA. Require boolean `keep` and optionally
`options` listing two to five distinct basic land types in printed
order. If omitted, offer Plains, Island, Swamp, Mountain and Forest
in that order. Ask the controller once and apply the chosen subtype
to the entire group with ADD_TYPES or SET_TYPES. Existing static
modifications do not ask a question. No new wire instruction.

## CR-193 — Values that depend on each recipient

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-003,
REQ-DSL-010, REQ-ING-009. CR 119.3, 120.2b, 121.2c, 608.2h.

In the amount of an undivided DEAL_DAMAGE (including each assignment
inside DEAL_DAMAGE_GROUP), GAIN_LIFE, LOSE_LIFE or SET_LIFE, and in the
count of DRAW, MILL or DISCARD, the local BOUND reference
`$effectRecipient` names the individual player or object receiving that
instruction. Evaluate all amounts before any choice or change of state.
Keep the existing event batching and player order. A divided amount
is one total chosen independently of its recipients. The binding never
escapes the expression. No new wire shape.

## CR-194 — Prevention groups that change before damage

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-010,
REQ-EVENT-001, REQ-ING-006. CR 611.2c, 615.1a, 615.2, 615.6.

PREVENT accepts optional Boolean fields `liveGroups` and
`includeController`. When liveGroups is true, reevaluate the predicates
of uncounted, unordered source or recipient filters before each damage
batch. Use the original resolving controller and the current damage
source (last known characteristics after departure). References remain
fixed. includeController additionally protects that player alongside a
live recipient group. Require at least one live filter and no chooseSource,
nextTime or damage amount. Existing instructions retain their semantics.
EffectHost::supports_live_prevention defaults to false to reject these
instructions on hosts without the dynamic damage check. Encode active
filters and their controller in the canonical state and relative loop key.

## CR-195 — First and second spells of a particular class

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-CAST-001,
REQ-ING-009. CR 601.2a, 601.2f, 601.2i, 708.2a.

A COST_INCREASE or COST_REDUCTION may limit an explicit stack
selector with integer `castOrdinal` 1 or 2. The current spell qualifies
when exactly one fewer matching spell has been cast by this player
this turn. Compare past spells using their cast-time characteristics.
Illegal, reversed or copied spells cannot consume the discount.
Unsupported ordinals do not grant a price change. Existing unqualified
spells-cast checks keep their old wire format.

## CR-196 — Per-object additional cost reductions

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-CAST-001,
REQ-ING-006. CR 118.8, 601.2b, 601.2f, 601.2h.

An optional ADDITIONAL_COST_REQUIRE of the spell itself can specify
a positive integer `perObjectReduction` in addition to its existing
`keyword` and `optional` parameters. Its single cost must sacrifice or
tap one object, or exile one card from hand or graveyard. Each chosen
additional slot contributes one object and reduces the generic price
by the stated amount. Count these slots before cost lock, independently
of X. Make one selection of distinct objects for the entire payment.
No fallback or other parameters may be combined with this option.

## CR-197 — Search for different names and distribute found cards

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-010,
REQ-ING-009. CR 201.2b, 608.2d, 609.3, 701.23a–e.

Extend SEARCH_LIBRARY with optional `differentNames`, `remainderZone`
and `splitChooser`. When differentNames is true, a searcher may stop
after any number of matching cards up to count. Each must have at
least one name and none in common with a previous pick. When there
is a remainderZone, one found card goes to toZone and all other found
cards to remainderZone. Choose the primary card after the search and
any explicit reveal. splitChooser defaults to the searcher. Naming
another chooser requires a reveal. No extra choice for zero or one
found card. Primary destinations may be HAND, GRAVEYARD, EXILE or
BATTLEFIELD. The distinct secondary destination may be HAND, GRAVEYARD
or EXILE. These extensions require a library-only search with no
shuffleFirst or random selection. Shuffle remains a separate action.

## CR-198 — Targets determined by a spell's kicker choice

Superseded by CR-200 before publication of DSL 2.1.

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-005,
REQ-CAST-002, REQ-ING-009. CR 601.2b–c, 702.33, 707.10.

Extend TargetSlotAST with the optional boolean `ifKicked`. A slot
without the field keeps its existing bounds. A spell slot marked true
is active only if a kicker cost was announced. A slot marked false
is active only if none was announced. An inactive slot has no candidates
and bounds 0 through 0. Preserve its index so the chosen branch and any
copies continue to refer to the same target groups. Selection occurs
before payment using the announced costs. Normal targeting, legality
and retargeting checks still apply to the active slots. Reject malformed
flags. Existing records omit the field and retain their encoding.

## CR-199 — Printed Venue lights at ingestion

Requested by Fine Print ingestion. Open, REQ-ING-002, REQ-ING-006,
REQ-ING-009, REQ-EVENT-002. CR 702.159, 718.

Preserve the optional printed die faces in NormalizedCardRecord as
`venueLights`, a sorted nonempty array of distinct integers from 1 to 6.
Omit the key when absent. Reject malformed arrays on single-face Venue
artifacts and ignore the field on unrelated cards. Keep rulesTextHash
based on the printed rules. A complete visit instruction on a Venue
compiles to a self-bound visit trigger for each printed light. Never infer
a light from the card name, use a default wheel or discard a failed body.

## CR-200 — Targets determined by additional payment

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-005,
REQ-CAST-002, REQ-ING-009. CR 601.2b–c, 702.33, 702.166, 702.174k–m,
707.10.

Replace the unpublished CR-198 boolean with optional TargetSlotAST
`ifCost`, one of KICKED, NOT_KICKED, GIFT, NOT_GIFT, BARGAINED or
NOT_BARGAINED. At most one cost keyword may control targets on a face.
Require the matching keyword on the spell. The positive condition
requires at least one announcement of that cost. Its negative requires
none. Inactive slots have zero bounds and no candidates. Their original
indices remain reserved through resolution and copying. Slots without
a condition keep their former encoding and behavior.

## CR-201 — Conditional mode choices on announcement

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-005,
REQ-CAST-002, REQ-ING-009. CR 601.2b, 700.2, 707.10.

Permit a spell ModeSetAST to provide optional `conditional` bounds
with a `when` predicate, `min` and `max`. Evaluate the predicate for
the caster during mode choice. If it holds, substitute the alternative
bounds. Both sets must satisfy 0 ≤ min ≤ max ≤ number of modes. A copy
keeps the original choices. Reject this field on activated and triggered
abilities and omit it when absent. Do not infer the result of a future
payment when offering modes.

## CR-202 — Private digital selections and physical keyword edits
Requested by Fine Print ingestion. Additive native.digital@1 parameters. Open.

REQ-FMT-004, REQ-ING-006, REQ-DSL-011. SEEK accepts optional
`putOntoBattlefield` (UNTAPPED or TAPPED). A matching object must complete
the move to hand before the next action. PERPETUAL keeps mandatory signed
`power` and `toughness` deltas, permits optional `choose` (ONE or RANDOM),
`keywords` (supported parameterless grants), `removeAbilities`, and
`basePower`. Unknown keywords or empty edits are not inferred. Apply choices
only among the matching physical cards. Keep the owner's hidden selections
private. Edit each face in order and regenerate its sealed characteristics,
preserving the unedited definition for duplicates and removal of edits.

## CR-203 — Damage redirection

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-EVENT-001,
REQ-ING-006. CR 614.5, 614.9, 616.1.

`Modification::SetDamageTarget(DamageTarget)` adds canonical tag 5,
followed by the target. It is valid only for damage. Preserve the source,
combat flag, amount and replacement lineage. Check both ends before each
application against live players and evaluated battlefield characteristics.
The registering host excludes players who have left the game.
Printed mandatory DAMAGE_DEALT replacements use MODIFY_EVENT with
`set.recipient` set to SELF, CONTROLLER, EQUIPPED or ENCHANTED.
Older encodings and existing operation tags remain unchanged.

## CR-204 — Optional offline draft pools
Requested by Fine Print ingestion. Additive CLI input. Open.

REQ-ING-001, REQ-ING-006, REQ-ING-010a, REQ-FMT-004. A build may
explicitly supply `--spellbooks <AtomicCards.json>`. Record the digest
of that exact input in the report. Link by source ID and resolve every
entry in each pool against the Scryfall catalog. Refuse missing,
ambiguous, conflicting, empty or duplicate entries. Only a full draft
instruction can reference a pool. Require sealed playable dependencies
before accepting the definition, including options absent from a trial.

## CR-205 — Facing a dilemma

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-005,
REQ-EVENT-002, REQ-ING-009. CR 700.17.

Add player event FACED_DILEMMA. Choosing one or more modes of one
spell or ability counts once for the choosing player. Read that
player's turn count with MEMORY controller.dilemmas. Copying existing
choices and making a nonmodal selection do not count.

## CR-206 — One target per opponent

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-CAST-001,
REQ-CAST-002, REQ-CAST-003, REQ-DSL-005, REQ-EVENT-002, REQ-NET-003.
CR 115.3, 115.7, 601.2c, 608.2b, 707.10.

A battlefield-only target slot may set `perOpponent` to true with
`max` 4294967295 and `min` 0 for up to one or 1 for exactly one per
opponent. The engine computes the number of opponents when offering
targets and excludes the controller and teammates. A required choice
must be possible for every opponent. One slot holds the chosen objects
for simultaneous effects. Preserve opponent assignments on the stack
to recheck legality at resolution, including retained targets of copies.

Extend pending CHOOSE_TARGETS and TargetSlotSpec with `distinctGroups`
(default false). When true, a selection must fit within the visible
groups and cannot contain two targets from the same group. Omit false
from wire data. Use the existing CR-138 length escape followed by u64
one for distinct groups. Legacy same-group choices still use u64 zero,
and unrestricted slots keep their original encoding. Include nonempty
target-controller bindings in the canonical stack checkpoint.

## CR-207 — Tap-symbol restrictions on activated abilities

Requested by Fine Print ingestion. Open. REQ-CORE-001,
REQ-ING-006. CR 107.5–6, 602.5, 605.3.

An ACTIVATE prohibition may specify `tapSymbolOnly: true` to restrict
the effect to costs with the tap symbol. A new defaulted
`ActionHost::activation_has_tap` identifies this subset. The existing
summoning sickness flag intentionally includes the untap symbol. Hosts
without access to the cost decline that filter. Unfiltered prohibitions
and the separate mana-ability exemption retain their existing meanings.

## CR-208 — Starting a vote and resolving chaos

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-010,
REQ-EVENT-002, REQ-ING-009. CR 701.38a–d, 311.7, 901.9b.

VOTE accepts optional boolean `controllerFirst`. When true, rotate
the turn order to the controller before filtering voters. For MODE
ballots store every option's count, including zeroes, under
`<store>.count.<zero-based index>`. Omitted and false retain the
existing active-player-first procedure and stored representation.

CHAOS_ENSUES is a fieldless instruction and a distinct event kind.
Explicit chaos affects the current plane without rolling. A planar die
roll that shows the chaos symbol emits both event kinds in one occurrence.

## CR-209 — Legal choices for casting a spell during resolution
Requested by Fine Print ingestion. Additive FlowHost hook. Open.

REQ-CAST-002, REQ-DSL-010, REQ-ING-009. For a CHOOSE_FROM whose
entire body casts its bound card, preflight the nested instruction in
each candidate's scope. A host with no integrated casting pipeline
cannot offer such a choice. The live host uses its ordinary announcement,
face, cost and targeting checks (CR 608.2d, 608.2g). Keep a hand
selection private. Do not limit unrelated choices.

## CR-210 — Assert membership within a shared destination
Requested by Fine Print ingestion. Additive scenario comparison mode. Open.

REQ-TEST-001, REQ-ING-010. Accept zone `order: "includes"` to check a
nonempty multiset of required object identities in a zone that can also
receive independent cards. Preserve exact and any-order equality. For
generated scenarios combine this with explicit subject movement events,
the expected empty stack, and evaluated characteristics. This keeps an
independent check on the subject even when other cards reach its zone.

## CR-211 — Intrinsic activation price

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-007,
REQ-ING-006, REQ-CAST-001. CR 601.2f, 602.2b, 605.3.

ACTIVATED accepts optional `activationPrice` with `op` INCREASE or
REDUCE, required value expression `amount`, and optional predicate
`condition`. Evaluate on the source for the activating player during
cost determination. This adjustment affects generic mana for this
activation only. Apply increases before reductions and lock the result
before paying any component. Omission preserves existing prices.

## CR-212 — Unpreventable damage on a resolving instruction

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-010,
REQ-EVENT-001, REQ-ING-006. CR 120.4, 615.12, 615.12a.

DEAL_DAMAGE accepts optional Boolean `unpreventable`. True applies only
to that instruction's batch. Simultaneous DEAL_DAMAGE_GROUP assignments
must agree on preventability. The defaulted `EffectHost::emit_unpreventable`
rejects unsupported hosts. The live host still applies prevention effects
and their additional instructions without reducing the amount or spending
the shield. False is distinct from absence on the wire.

## CR-213 — Timed casting without paying the mana cost

Requested by Fine Print ingestion. Additive in DSL 2.1. Open.

REQ-DSL-010, REQ-CAST-001, REQ-ING-009. CR 107.3b, 118.9, 305.1,
400.7j, 601.2a, 701.18b. Extend CR-185 with PLAY_WITHOUT_PAYING,
CAST_WITHOUT_PAYING, PLAY_FREE_DURING_NEXT_TURN and
CAST_FREE_DURING_NEXT_TURN in the optional PLAY_PERMISSION_GRANT.alsoAs
string. Each grants the WITHOUT_PAYING cast mode for the specified
player and object only. This mode uses an alternative cost of zero,
retaining additional costs, ordinary timing checks and expiry.
The two PLAY modes also permit normal land plays. The two DURING
modes require UNTIL_END_OF_YOUR_NEXT_TURN and begin on the granting
player's next turn. Independent permissions remain available at their
own prices. No new fields are needed in the wire format.

## CR-214 — Self-cast conditions and phase restrictions

Requested by Fine Print ingestion. Open, DSL 2.1. REQ-DSL-008,
REQ-CAST-001, REQ-ING-009. CR 101.2, 506.8a–f, 601.3.

A CAST prohibition on SELF can use `castOnly: CONDITION` and a
`castCondition` predicate evaluated on the object for the proposing
player. Missing or invalid predicates close the window. Additional
`castOnly` values are YOUR_COMBAT, YOUR_COMBAT_BEFORE_BLOCKERS,
YOUR_DECLARE_ATTACKERS, YOUR_END_STEP, YOUR_UPKEEP, OPPONENT_UPKEEP,
OPPONENT_AFTER_UPKEEP, OPPONENT_BEFORE_ATTACKERS,
PRECOMBAT_OR_BEFORE_BLOCKERS, BEFORE_ATTACKERS, BEFORE_BLOCKERS,
BEFORE_COMBAT_DAMAGE and AFTER_COMBAT. Unqualified before/after
restrictions refer to the first combat. Combat-qualified windows
repeat for each combat. All existing cast permissions and payment
options remain subject to the printed restriction.

## CR-215 — Shared characteristics

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-003, REQ-ING-006, REQ-CAST-002. CR 105.2, 201.2, 205.2,
205.3, 608.2b, 608.2h. Add the object predicate SHARES with a
required attr of NAME, COLOR, CARD_TYPE, PERMANENT_TYPE, CREATURE_TYPE
or LAND_TYPE and a required nested reference named with. It matches
when the candidate and one referenced object have a nonempty
intersection in that characteristic. The reference is evaluated
where the predicate is used, including target legality checks,
using the same last-known information as ATTR. Absent, ambiguous
or player references give no match. Do not count two colorless
objects as sharing a color or two unnamed objects as sharing a name.

## CR-216 — Multiple copies of the same token source

REQ-DSL-010, REQ-ING-009. `CREATE_COPY_TOKEN` may include `count`, a
ValueExpressionAST evaluated once at resolution. Absence means one per
distinct selected source and does not change existing encodings. All
copies enter in one batch with the same exceptions. A nonpositive count
creates nothing. The engine checks the total token count before allocating
any card ids, including when several sources are selected.

## CR-217 — Reversible characteristic changes

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-008, REQ-LAYER-001, REQ-ING-009, REQ-CAST-001. CR 116.2c,
303.4, 611.2c, 613.1f, 613.7b. Layer 6 REMOVE_ABILITY takes a nonempty
abilityId and optionally endCost, a fixed mana cost. The ability id
selects the ability removed by the effect. For a resolving ability
changing its own source, endCost lets the controller of the resolved
effect take END_EFFECT when they have priority. Select one payable
resolution, pay its price and remove its entire characteristic group
with the same timestamp. Attachment instructions remain separate.
The saved RemoveAbility modification stores ability_id and end_cost.
Canonical layer tag 20 appends the id and optional canonical mana string.
Existing state bytes and special action identifiers are unchanged.

## CR-218 — Choosing a player during resolution

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-010, REQ-DSL-011, REQ-ING-009. CR 115.10, 608.2d.
CHOOSE_FROM accepts PLAYER with PLAYERS candidates, literal minimum
and maximum of one and no true upTo flag. The selection uses the
existing player choice or the seeded PRNG for random selections.
Bind only the selected player during the nested instructions. With
no eligible players skip this choice and its body. One eligible
player is automatic. No new target slots or wire fields.

## CR-219 — Two-pile divisions

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-010, REQ-DSL-011, REQ-ING-009, REQ-CORE-004. CR 608.2d, 700.3.
CHOOSE_FROM may use pileChooser, a player selector, for a
nonrandom OBJECTS choice with literal minimum zero and no revealTo. The
first chooser partitions the available cards into the selected
subset and its complement. The pileChooser takes one of these two
piles and the body runs with that pile bound. Either may be empty.
Use PILE options with stable, distinct labels and public names only.
For a public split every active player must already be entitled
to identify every candidate before any prompt. With hidden true,
only the divider must already know every candidate. The selected
subset is revealed to all after the division and before the second
decision. The complement stays face down, with only its size shown.
Do not publish library positions, identifiers or hidden card names
in the labels. Existing choices omit the new field.

## CR-220 — Independent base power and base toughness

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-008, REQ-LAYER-001/003, REQ-ING-006. CR 613.4b–c.

Layer 7b accepts SET_BASE_POWER and SET_BASE_TOUGHNESS with a single
integer parameter `value`. Each assigns only its named component,
leaving the other component to independent effects. Neither operation
defines a characteristic in other zones. Both use the open modification
parameter map and existing optional fields of the engine's SetPt.
SET_BASE_PT and MODIFY_PT continue to require both fields. Existing
wire encodings and replay tags are unchanged.

## CR-221 — Attaching to newly created tokens

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-010, REQ-ING-010a, REQ-EVENT-001. CR 301.5c, 303.4d,
608.2d, 701.3. CREATE_TOKEN.modifiers.attachSource accepts REQUIRED
or OPTIONAL. Resolve token creation first. Only the objects produced
by that instruction after replacements can receive the attachment.
OPTIONAL asks the ability controller whether to attach. If multiple
legal recipients remain, the attachment's controller chooses one.
No recipient means no attachment. The field excludes attachedTo,
which sets the recipient of an entering Aura. ATTACH applies the same
controller choice when its destination reference denotes several
objects. For a destination filter the ability controller picks one
legal matching recipient during resolution (CR 608.2d).

## CR-224 — Prohibiting a keyword

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-008, REQ-LAYER-001/002/005, REQ-ING-006. CR 113.11, 122.1b,
613.1f, 613.8 and 702.11e.

Layer 6 FORBID_KEYWORD takes a recognized keyword and allInstances
true. It removes current instances including applicable variants and
prevents later grants and keyword counters from conferring the keyword
while the effect applies. REMOVE_KEYWORD still removes only existing
instances at its place in layer order. ForbidKeyword carries the keyword
on the state wire and uses canonical layer modification tag 21. Existing
tags and encodings are unchanged. No counter is removed by either effect.

## CR-223 — Scoped word selection

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-003, REQ-DSL-010, REQ-DSL-011, REQ-ING-009. CR 105.4,
201.4, 205.3, 608.2d. CHOOSE_FROM with just chooser and kind
accepts COLOR (the five colors), CREATURE_TYPE (the rules vocabulary)
and CARD_NAME (a registered name). Bind one public, validated word
to the nested instructions only. WordRef accepts {"chosen":"$word"}
where the value is a bound variable name. Resolve the whole choice
verbatim, including any commas, spaces and other punctuation. An
unbound choice is an error. A chosen word cannot resolve as an object
or player reference. Append Word at canonical ChosenValue tag 3 with
a string payload. Existing tags, wire shapes and encodings stand.

## CR-222 — Removal across counter kinds

REQ-DSL-010, REQ-ING-009. The new `REMOVE_SELECTED_COUNTERS` effect
takes `objects`, optional `kind`, optional `count` and optional `upTo`.
Omitting the kind includes every kind. Omitting the count includes
all available counters. The controller chooses the amount when allowed
and the distribution among kinds on each recipient. Removal uses one
event batch. The older `REMOVE_COUNTERS` form remains unchanged.

## CR-225 — Restricted resolving creature type

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-008, REQ-ING-009. CR 205.3m, 608.2d, 611.2c.
CHOOSE_CREATURE_TYPE may include except, the canonical name of a
single valid creature subtype. Exclude it before presenting the
resolution choice and validating the answer. The selection is shared
by the affected objects. Without except the existing domain applies.

## CR-226 — Ability grants ending on a cast

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-LAYER-003, REQ-ING-009, REQ-CAST-001. CR 400.7j, 601.2i, 611.2a.
A resolving layer 6 ADD_ABILITY may set the optional flag
untilSourceCastFromExile to true. Record the exiled source object
of this resolution, including a source moved by its activation cost.
Remove the grant only after a committed cast of that object. The
ability can supply mana to pay for that cast. Moving elsewhere and
later casting a different incarnation never ends the grant. Existing
PLAY_PERMISSION_GRANT uses CAST_ONLY on the same object. Preserve
the existing encoding unless the pending cast expiry map is nonempty.

## CR-227 — Following cards through a move

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-010, REQ-EVENT-001, REQ-ING-009, REQ-CORE-004. CR 400.7j,
608.2c, 701.17c. Append FOLLOW_MOVE to the existing catalogue, preserving
the order and encodings of all earlier instructions. Require a binding
name bind and a body of at least two instructions. Its first instruction
must be MILL, DISCARD, DESTROY, SACRIFICE or a face-up MOVE to EXILE.
Perform that instruction once, then run the rest of the body once with
the new identities of cards moved by that action to public destinations.
The set is fixed on completion of the move, even when it is empty.
Exclude hidden destinations and unrelated incidental events. Never
rebind a card that changes zones again or retain the binding on return.

## CR-228 — Counter totals on an aggregate selector

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-003, REQ-LAYER-005, REQ-ING-006. CR 122.1, 604.3, 608.2h.

AGGREGATE accepts attr COUNTERS. Each selected object's observation is
the number of counters on it. The optional nonempty string counterKind
restricts this to a single kind and is rejected on every other attr.
Zero counters contribute a numeric zero. SUM, MIN and MAX process these
observations in the same manner as mana values. The existing scope and
LKI rules apply. No prior serialized expression changes.

## CR-229 — Repeated modes with independent targets

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-005, REQ-CAST-001, REQ-ING-009. CR 601.2b, 700.2c–d, 700.2g.

A spell mode set may opt in with the boolean repeatsAllowed. Omission
preserves the old wire format and distinct-mode rule. When true, min
and max count selections, including repeated selections of a mode.
The host reuses the existing repeated-mode announcement protocol.
The order is printed order. Each occurrence has independent targets,
even if two occurrences choose the same object. Preserve the original
indices on the stack so copies reproduce the choices. The expansion is
bounded to 4096 occurrences per announcement, with disjoint slot ranges.
Reject incompatible oncePer and conditional bounds and malformed values.

## CR-230 — Power used for a particular contribution

REQ-ING-006, REQ-DSL-014, REQ-CORE-006. CR 609.4, 702.122a, 702.171a, 702.184c.

PAYMENT_METHOD for CREW or SADDLE and STATION_SUBSTITUTE accept action
ADD_POWER with a positive u32 amount, a creatures selector and a players
selector. Each applicable instruction increases the signed power used for
that contribution. It leaves actual power and any substituted toughness
unchanged. Station reads the value at resolution, using last known
characteristics when needed. Existing rule parameter encodings are unchanged.

## CR-232 — Remove a permanent from combat

REQ-DSL-010, REQ-CORE-001, REQ-ING-009. CR 506.4, 509.1h, 608.2c.

REMOVE_FROM_COMBAT takes a required objects selector. The affected permanents
leave combat, preserving marked damage and tapped status. An attacker stays
blocked after its last blocker leaves. A separate tap or untap instruction
may precede removal. Optional sequences share a single choice.

## CR-231 — Damage history by object

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-003, REQ-EVENT-002, REQ-ING-009. CR 120.1, 400.7, 608.2b, 614.6.
DAMAGE_THIS_TURN matches a positive executed damage event
in the current turn. The required role is DEALT, RECEIVED,
DEALT_TO_CONTROLLER, DEALT_TO_OPPONENT, DEALT_TO_PLAYER,
DEALT_TO_SOURCE or RECEIVED_FROM_SOURCE. Controller and source
are relative to the effect. Optional combat restricts to combat
(true) or noncombat (false) damage. Match each object by its
incarnation when the damage was dealt. Changing control or removing
damage marks retains history. Leaving and returning starts afresh.

## CR-233 — One target slot for both permanents in a control exchange

REQ-ING-009, REQ-DSL-010, REQ-CORE-001. CR 115.3, 608.2b, 701.12a–b.

When EXCHANGE_CONTROL uses the same TARGET slot for first and second,
the slot supplies both permanents. Exactly two distinct, legal permanents
with different controllers must remain for the exchange to take place.
Two separately named selectors still require one permanent each.

## CR-235 — Attachments entering on a specified permanent

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-010, REQ-ING-009, REQ-EVENT-002. CR 303.4f–i, 301.5, 301.6
and 701.3. Optional MOVE.attachedTo is an object selector
permitted only with toZone BATTLEFIELD. Resolve it once against
the pre-move world. It specifies a host only when it identifies
exactly one permanent. An Aura with no legal specified host stays
in its former zone. Equipment and Fortifications can enter
unattached if attachment fails. Never ask for an alternative host.
Omission preserves existing host selection and the old encoding.

## CR-234 — Exchange two life totals

REQ-DSL-010, REQ-ING-009, REQ-EVENT-001. CR 119.7–8, 701.12a,c.

EXCHANGE_LIFE requires player selectors first and second. One TARGET
slot appearing twice supplies both distinct players. Otherwise each
selector supplies exactly one. An unavailable participant or a prohibited
gain or loss stops the whole exchange. Equal totals need no events. Life
changes are simultaneous and remain subject to replacement effects.

## CR-236 — Token identity on a trial permanent

Requested by Fine Print ingestion. Open, additive.
REQ-ING-010, REQ-TEST-001.

TrialPermanent exposes a token boolean for the synthetic object used to
exercise a selector requiring a token. Registration assigns the transient
marker to the helper's card identity. Generated scenarios set up the
same marker using the existing SETUP directive. The helper remains a
local definition and the input card database does not acquire a token
entry. A nontoken selector or an unrelated helper gets no such marker.

## CR-237 — Untap during other players' untap steps

REQ-TURN-002, REQ-ING-006, REQ-CORE-006. CR 502.3, 805.4.

UNTAP_RULE with untaps true and during OTHER also untaps a matching
permanent controlled by the ability's controller in each other team's
untap step. Check the objects selector and current controller before the
simultaneous action. Multiple grants supply one untap. Durations, choices
and restrictions specific to the object's controller's own untap step
stay scoped to that step. Untaps still undergo ordinary replacement.

## CR-239 — Player groups and team membership

Requested by Fine Print ingestion. Open, additive.
REQ-DSL-003, REQ-ING-009. CR 101.4, 102.2–4.

PlayerGroup adds OTHER_PLAYERS for each player except the controller
and YOUR_TEAM for the controller and all their teammates. TEAMMATES
continues to exclude the controller. Resolve the groups in active player
order against the host's current opponent relation. In individual play
YOUR_TEAM includes the controller alone and TEAMMATES is empty. Targeted
groups use the existing target slot and cardinality fields so the same
player cannot be chosen twice within a slot.

## CR-238 — Redirect a finite amount of damage

REQ-DSL-010, REQ-EVENT-001, REQ-ING-009. CR 614.5, 614.9, 616.1.

REDIRECT_DAMAGE requires event subjects from and to and a duration. A
nonpositive optional amount does nothing. An omitted amount redirects
all matching damage. The recipients must each resolve to a single
damageable entity. The bus rechecks their eligibility before applying
the replacement. A SetDamageTarget replacement may use a damage pool.
An affected player allocates a limited amount across simultaneous sources.
The redirected and residual damage stay in one batch with their source,
combat flag and prior applied effects intact. Unpreventable damage may
still be redirected and consumes the pool.

## CR-240 — Create an emblem

Requested by Fine Print ingestion. Open, additive.
REQ-DSL-010, REQ-ING-009, REQ-OBJ-002. CR 109.4c, 114.1–5.

CREATE_EMBLEM takes a player selector and a nonempty list of distinct
typed static or triggered abilities that function in COMMAND. Each
recipient owns and controls a new independent command object. The
effect does not create a permanent, a card or a token. The abilities
continue to function after their original source leaves. Serialize
the abilities with the usual DSL checks and deterministic ordering.

## CR-241 — Graveyard destination on a spell cast during resolution

REQ-DSL-010, REQ-CAST-002, CR 608.2g, 614.1a, 616.1. The optional
boolean `CAST_FROM.exileOnGraveyard` replaces a stack-to-graveyard
move of the resulting spell with exile. Other destinations, copies,
and subsequent casts are unaffected. This applies on resolution or
countering and competes with other replacement effects. Absence and
false preserve existing behavior. Omit absent flags in serialized
instructions and retain the previous checkpoint for unaffected games.

## CR-242 — Life gained from prevented damage

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-010, REQ-EVENT-001, REQ-ING-006. CR 615.5, 615.7, 615.12.

PREVENT accepts optional boolean gainPreventedLife. When true, the
controller of the resolving effect gains life equal to the damage its
shield actually prevents. Freeze that player at resolution, even if the
source later changes controller or leaves. Apply the life event immediately
afterward, subject to life-gain restrictions and replacements. Unpreventable
damage and consumed or expired shields yield no gain. Absent and explicit
false keep the existing behavior and remain distinct on round-trip.
The optional canonical registry extension uses the tag gainPreventedLife
and a sorted effect-to-player map only while such shields remain.

## CR-244 — Explicit end points for delayed triggers

Requested by Fine Print ingestion. Open, additive.
REQ-DSL-010, REQ-EVENT-002, REQ-ING-009. CR 500.5a, 514.2, 603.7b–d.

CREATE_DELAYED_TRIGGER takes an optional duration using UNTIL_END_OF_TURN,
UNTIL_END_OF_COMBAT, UNTIL_YOUR_NEXT_TURN or UNTIL_END_OF_YOUR_NEXT_TURN.
An explicit duration cannot be combined with thisTurn true. Existing
definitions retain their encoding. Expiration removes future registrations
and leaves abilities already waiting for the stack in place. Track the
actual controller's next turn, including extra turns and shared turns.

## CR-245 — Cast-scoped mana spending permissions

REQ-CAST-001, REQ-CAST-002, REQ-DSL-010, CR 118.14, 609.4b.
`CAST_FROM.spendAs` optionally accepts `ANY_COLOR` or `ANY_TYPE`.
The former permits mana of any type to pay colored symbols. The latter
also covers colorless symbols. A timed `PLAY_PERMISSION_GRANT.alsoAs`
mode of `PLAY`, `CAST_ONLY`, `PLAY_DURING_NEXT_TURN` or
`CAST_DURING_NEXT_TURN` may append `:ANY_COLOR` or `:ANY_TYPE` to
grant the same spending permission for casts under that grant.
Only the spell being cast benefits. The locked cost, snow requirement,
restrictions, riders and history of mana actually spent remain unchanged.
Omit absent fields and preserve existing replays.

## CR-249 — Graveyard replacement carried by a timed play permission

REQ-DSL-010, REQ-CAST-002, CR 118.14, 601.3, 614.1a.
`PLAY_PERMISSION_GRANT.exileOnGraveyard` is an optional boolean.
On a spell cast using that grant, true replaces a move from the stack
to a graveyard with exile, even if the grant subsequently expires.
The controller chooses when both a qualifying and a plain cast route
are available. A spending permission belongs to its own route. Other
casts, lands, copies, and later incarnations are unaffected. False
or omitted leaves existing behavior and checkpoint encoding intact.

## CR-246 — Entry timing for a synthetic target

Requested by Fine Print ingestion. Open, additive.
REQ-ING-010, REQ-TEST-001. The trial permanent records whether it
entered on the current turn. Both registration and the exported scenario
run on turn one. Only a helper chosen for a positive ENTERED_THIS_TURN
selector starts with entry turn one. Older permanents keep turn zero.
The existing controlledSinceTurn field supplies that entry turn in
scenario setup. The generated helper never changed controllers.

## CR-250 — Crime and completed dungeon conditions

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-003, REQ-LAYER-005, REQ-NFR-006, REQ-ING-006. CR 309.7, 700.13.

The MEMORY keys controller.crimeThisTurn and controller.completedDungeon
are Boolean integers evaluated for the source's controller. Completion
uses the permanent player designation. Crime is recorded at a qualifying
announcement, independently of resolution. When a match reads the crime
condition, remember each qualifying player once until the next turn.
The nonempty canonical extension uses the tag crimes-this-turn followed by
the ordered player set. Empty or unrelated matches retain their encoding.

## CR-251 — Optional cast of a copy created during resolution

REQ-DSL-015, REQ-CAST-003, CR 707.12, 608.2d, 704.5e. The built-in
`native.copy.cast_copy_of_card@1` accepts an optional boolean parameter
`optional`. True creates the copy in the original zone, then offers
the controller a yes/no cast decision only for a legal, payable spell.
A copy not cast ceases to exist at the next state-based check. Absent
or false retains the existing cast procedure. Declining does not move
the original. The host rejects a non-boolean parameter.

## CR-243 — Target selections linked to an earlier target

REQ-DSL-005, REQ-CAST-001, REQ-CAST-003, REQ-EVENT-002, REQ-NET-003.
CR 115.3, 115.7e, 601.2c, 603.3d, 608.2b.

A target slot can specify `previous` as `DIFFERENT`, `OWNED_BY`, or
`CONTROLLED_BY`. The immediately preceding slot in the same list must
require exactly one target and have no dependency or conditional count.
The dependent slot must have fixed bounds and cannot also use grouping.
All selections remain one announcement. Ownership and control refer to
the selected player. The game tests each target separately on resolution
and retains the identity of an earlier target that became illegal.

The optional choice field uses the same enum. For ownership and control,
each group lists the player first, followed by that player's eligible
objects. The distinctness rule compares identities directly. The
canonical grouped encoding reserves tags 2, 3 and 4 respectively in
the order above. Encodings with no relation remain unchanged. Copies
and retargeting check the final pair and permit an unchanged original
selection under the existing permission to keep illegal targets.

## CR-247 — Full spellbook selection

Requested by Fine Print ingestion. Open, additive.
REQ-FMT-004, REQ-ING-006, REQ-ING-010. The version 1 native.digital
action CONJURE_FROM_BOOK takes a spellbook label, a complete nonempty
pool of distinct catalog keys, an explicit boolean random, and an
optional destination zone. False asks the controller privately for
one of all the entries. True samples the validated pool uniformly.
Both paths create one real card and use the same sealed dependency
checks as DRAFT. DRAFT retains its three-entry sample.

## CR-253 — Pre-move selection and former controllers

REQ-DSL-010, REQ-EVENT-002, CR 101.4, 400.7j, 608.2h. A
`FOLLOW_MOVE` with either optional member `before` (predicate)
or `controllerBind` (a variable distinct from `bind`) observes
battlefield departures caused by destruction, sacrifice or face-up
exile. Reject these members for discard and mill. Evaluate the
predicate and capture controllers before the action, then intersect
with completed departures. `MEMORY resolution.movedCount` counts
the qualifying permanents, including tokens. The existing object
binding still exposes only public non-token destination identities.
With `controllerBind`, run the remaining body once per former
controller in active-player order with that player's group and count.
Without it, run once for the whole group, even if empty. Absent
members preserve existing instruction behavior and serialization.

## CR-252 — Inspect the targets of a stack object

REQ-DSL-005, REQ-CAST-001, REQ-CAST-002, REQ-ING-009. A stack-only
target slot may have `stackTargets` with exactly one of `count` (unsigned
32-bit integer), `matches` (predicate), or `only` (predicate). CR 115.9a
counts selected occurrences, including repeats and departed targets.
CR 115.9b checks current information for a surviving target without
requiring that target to remain legal. CR 115.9c requires one distinct
target before applying the same current-information test. Neither
predicate reads last known information. Absent fields preserve the
existing wire representation. No change to the client choice protocol.

## CR-248 — Seek and conjure occurrences

Requested by Fine Print ingestion. Open, additive, DSL 2.1.
REQ-FMT-004, REQ-DSL-006, REQ-EVENT-002, REQ-ING-006.
SOUGHT and CONJURED carry a player and the resulting card. One batch
contains all successful results of one instruction. SEEK and CONJURE
accept an optional count expression. SEEK accepts a player selector,
defaulting to the controller. It samples independently from each initial
library without replacement, moves the results to hand together, and
only then applies the optional putOntoBattlefield or thenMoveTo
(GRAVEYARD or EXILE) to cards that reached those hands. The continuations
are mutually exclusive. No successful result means no occurrence.

## CR-254 — Regeneration prohibitions

REQ-EVENT-001, REQ-ING-006, REQ-ING-009. CR 701.19c and 704.5g–h.
A `PROHIBITION` with action `REGENERATE` and an `objects` selector
prevents regeneration shields from applying during destruction.
This includes state-based destruction. The engine still allows
regeneration shields to be created while the prohibition is active.
The existing `DESTROY.noRegeneration` option applies only to the
destruction specified by that instruction. No new wire fields.

## CR-260 — A single search across hidden and public zones

Requested by Fine Print ingestion. Open, additive, DSL 2.1.
REQ-DSL-010, REQ-ING-006, REQ-CORE-004. CR 400.2, 701.23a–e.
Optional boolean `includeHand` on `SEARCH_LIBRARY` includes the
specified player's hand in the same choice. It can accompany
`includeGraveyard`. The bound applies once across the selected zones.
A quality search may leave matches in either hidden zone. Matches in
a public zone count toward the required minimum. Explicit up-to searches
can decline all matches. Looking at a hand gives only the searcher the
additional knowledge. A combined search does not allow shuffleFirst,
split destinations or a distinct-names constraint.

## CR-258 — Bounded public number choices

REQ-DSL-010, REQ-DSL-011, REQ-ING-009. CR 107.1b–c, 608.2d.
`CHOOSE_FROM` also accepts a public nonrandom `NUMBER` with minimum
and maximum, or `upTo` and maximum. It has no candidates, pile chooser
or reveal recipients. Evaluate both bounds when the choice is reached.
A lone valid value is automatic. The body reads the chosen integer via
`MEMORY` key `resolution.number.$name` for `bind` equal to `$name`.
The binding lasts only for that body and never writes object memory.

## CR-259 — Placement ceilings

REQ-DSL-010, REQ-ING-009, REQ-EVENT-001. CR 101.2, 609.3, 614.6, 616.1f.
An undivided `PUT_COUNTERS` accepts an optional unsigned 32-bit
`maximumTotal`. For each recipient, limit this instruction's placement
to the room left below that total for that kind, including after
replacement effects. Never remove existing counters or constrain a
later placement. Omission retains the original wire encoding and behavior.

## CR-265 — Per-ability resolution ordinal

REQ-ING-009, REQ-CAST-002, REQ-CORE-006. CR 113.2c, 608.2a–c, 707.10b.
Direct IF comparisons in an activated or triggered ability may read
`MEMORY: ability.resolutionThisTurn.<abilityId>`. The first instruction
counts this resolution once for the source incarnation and printed ability,
including copies under another controller. Countered abilities and abilities
that fail the target or intervening condition recheck do not count. Clear
the ordered checkpoint map at turn start and omit it when empty.

## CR-270 — Granted alternative spell prices

REQ-CAST-001, REQ-CAST-002, REQ-ING-008. CR 118.9a, 118.9d,
601.2a–b, 601.2f. A live `ALT_COST_GRANT` for affected players
can use `keyword: ALTERNATIVE`, a `spells` stack filter and optional
`castOrigin` of HAND, GRAVEYARD or EXILE. A single fixed mana, life
or energy fee competes with printed alternatives in the same choice.
Match the announced face and original zone. This rule supplies no
permission, timing change or exemption from additional payments.

## CR-268 — Recipients for extra turns and skipped windows

Requested by Fine Print ingestion. Open, additive, DSL 2.1.
REQ-DSL-010, REQ-TURN-003, REQ-ING-009. CR 500.7, 608.2b, 614.10.
The live instruction host accepts a player selector in the existing
`player` parameter of `native.turn.extra_turn` and `native.turn.skip`.
The host resolves it in the current effect context before invoking the
turn procedure for each recipient in APNAP order. The procedure and replay
record still receive a numeric player ID. An empty set schedules nothing.
No change to fixed numeric calls or to the implicit controller for an extra turn.

## CR-271 — Counted reveal payments

REQ-DSL-007, REQ-CAST-001, REQ-CAST-002, REQ-ING-009.
CR 118.3, 601.2h, 701.20. A `REVEAL` cost optionally supplies
`count`, a value expression. Select exactly that many distinct eligible
cards in hand as one payment, then reveal them without moving them.
An empty hand can satisfy a cost of revealing the entire hand. Omission
retains the original single-card variant and wire representation.

## CR-266 — Perpetual ability grants

REQ-FMT-004, REQ-ING-009, REQ-DSL-011. In the opt-in digital format
`native.digital@1` PERPETUAL accepts an optional `abilities` array of typed,
independent activated, triggered, static or replacement abilities. Omission
keeps prior behavior. Reject linked pairs, spell effects and named ordinal
readers. Each face of a selected physical card gets distinct stable local
identities. Existing removeAbilities clears these grants as well. A hidden
choice or random sample exposes only the cards explicitly revealed.

## CR-269 — Digital library windows and group entry

Requested by Fine Print ingestion. Open, additive, EXT-DIGITAL 1.0.
REQ-FMT-004, REQ-CORE-004, REQ-EVENT-002. SEEK accepts optional
positive integer `top`, limiting its initial library candidates before
filtering. CONJURE, CONJURE_FROM_BOOK and DUPLICATE accept two more
destinations, `BATTLEFIELD_TAPPED` and `{"RANDOM_TOP":n}`. Insertion
uses the match RNG to sample distinct slots from the first n places of
the resulting library, keeping the order of all earlier cards. n must be
positive and no smaller than the number being inserted. A group enters
the battlefield simultaneously. The existing zone strings retain their
wire encoding and meaning.

## CR-261 — Replacement-aware tapped entry

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-EVENT-001, REQ-ING-006, REQ-SUB-001. CR 110.5b, 603.2e, 614.12, 616.1.

An ENTERS replacement may set the existing Boolean tapped field to
false to specify untapped entry. The last applicable orientation change
wins in the affected controller's chosen order. A new optional TokenHost
hook emit_tapped_tokens accepts the proposed events and optional
attachment host. Returning Some(report) indicates that tapped status
was part of entry before replacement and observation. The default
returns None and retains the separate tap batch for existing hosts.
No stored field, serialized default or replay opcode changes.

## CR-272 — Conditional distinct targets

REQ-DSL-005, REQ-CAST-002. CR 115.3, 601.2b–c, 608.2b.
A slot with `previous: DIFFERENT` may itself depend on `ifCost`.
Its immediately preceding slot must still be one unconditional target.
Check the relationship only for the payment branch that uses the
second slot. Inactive slots have zero bounds and no relationship
on the stack, including on a copy. Preserve original slot ordinals.

## CR-273 — Variable suspend payments

REQ-DSL-014, REQ-ING-008, REQ-CAST-001. CR 107.3, 116.2f and 702.62.
The optional `SUSPEND` flag `counterCountFromX` binds the initial
time counters to the announced X in a mana payment. When true, `n`
is the minimum permitted positive X and the expanded special action
uses `counterCount: "X"`. X must occur in the payment. With the flag
omitted or false the original fixed-counter expansion remains unchanged.

## CR-275 — Calculated perpetual changes

REQ-FMT-004, REQ-DSL-011, REQ-ING-009. The digital extension's
`native.digital@1` PERPETUAL accepts optional `powerChange` and
`toughnessChange` value expressions. A supplied expression requires
its corresponding fixed delta to be zero. Evaluate both signed 32-bit
deltas once on resolution before modifying any physical card. Omitting
the expressions preserves all existing encodings and fixed adjustments.

## CR-277 — Count active blockers on an object

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-003, REQ-CORE-006, REQ-ING-006. CR 506.4, 509.1g–i, 608.2h.

ATTR accepts BLOCKER_COUNT. This is the number of creatures currently
blocking the referenced object. A blocker that left combat no longer
contributes even if its attacker remains blocked. Assigning damage as
though unblocked does not change the count. InterpEnv::blocker_count
defaults to zero for hosts without combat. No new persisted state.

## CR-274 — Flashback prices from characteristics

REQ-DSL-014, REQ-CAST-001, CR 118.6, 601.2b/f, 611.2c, 702.34a.
Each FLASHBACK instance requires exactly one price, either its existing
nonempty `cost` or `costFromMana: true`. The latter uses the proposed spell
face's mana cost and cannot be paid if that face lacks a mana cost.
Optional `discountByGreatestManaValue` selects a set in the battlefield,
graveyard or command zone without count or ordering. Reduce generic mana
only for that instance by the greatest mana value among matching objects
when the total locks, using zero for an empty set. The original spelling
and expansion of a fixed FLASHBACK cost are unchanged.

## CR-276 — Follow the actual recipients of a damage action

REQ-DSL-010, REQ-ING-009, REQ-EVENT-002. CR 120.4, 120.8, 400.7, 614.6, 700.4.
Append `FOLLOW_DAMAGE {bind, body}` to the opcode list. Require one
direct damage action (deal damage, group, fight or bite) followed by at
least one instruction. In the latter instructions bind the distinct
permanent object IDs that received positive damage after replacements.
Exclude players, earlier damage and prevented damage. The default
`FlowHost::damage_recipients` reports an unavailable journal. Hosts that
support this action read the executed batch after their event mark.

A resolving `ZONE_RULE` with `action: EXILE_IF_CREATURE_DIES` records
a particular object until cleanup and tests its live creature type when
it would move to the graveyard. The existing `EXILE_IF_DIES` covers
unqualified permanents. Neither marking transfers to a new incarnation.

## CR-279 — Restrict an ability by the characteristics of its source

REQ-DSL-005, REQ-CAST-002, REQ-ING-009. CR 113.7a, 113.9, 608.2b, 608.2h.
Add a single-key `source` predicate arm to `stackTargets` for
ACTIVATED, TRIGGERED or ABILITY slots. Match the original source or
its last known characteristics. Test control against the stack entry.
The target remains the stack entry, including for copying or countering.

## CR-280 — Case conditions and solved designation

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-EVENT-002, REQ-LAYER-005. CR 603.4, 702.169, 720.3.

Use the existing solved permanent designation for a Case. Its end step
trigger checks both the printed condition and the unsolved source
incarnation at triggering and resolution. SET_DESIGNATION records the
flag on that object. The designation is a live input for a static
ability. A triggered ability checks it only when triggering and an
activated ability checks it at activation. No new fields are required.

## CR-282 — Effects of mana spent on spells

REQ-CAST-001, REQ-CORE-006, REQ-DSL-015, CR 106.6a, 400.7a, 601.2h–i.
The default `PayState::mana_spent_on_cast` hook preserves existing hosts.
It receives the payer, stack object and the actual units spent only after
the whole payment succeeds, before cast triggers. The v1 native mana
addition accepts one optional `spellBenefit` identifier per production.
All units and all branches share the same benefit. `uncounterable`,
`instant_or_sorcery_uncounterable`, `creature_haste` and
`creature_haste_turn` respectively protect a spell, protect an instant or
sorcery, grant a creature haste, or grant it haste until cleanup. The last
two may instead specify a creature subtype using `creature_haste:<subtype>`
or `creature_haste_turn:<subtype>` with a lowercase vocabulary subtype.
Spend restrictions remain independent. A resolved characteristic or
controller effect follows only the exact spell that becomes a permanent,
retaining its timestamp and original duration.

## CR-283 — Named restrictions and prices

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-EVENT-001, REQ-DSL-011, REQ-LAYER-003. CR 201.4, 607.2d.

An entry CHOOSE of CARD_NAME accepts the existing SELECTOR candidate
form NOT HAS_CARD_TYPE Land to constrain registered face names.
A COST_INCREASE, COST_REDUCTION or PROHIBITION may bind its objects
selector to the source's persistent card-name choice with
`ofChoice: "chosenName"`. It intersects the original filter with HAS_NAME.
An absent choice or a face-down provider confers no named rule.
No new wire fields or codes.

## CR-284 — Additional phases relative to the current phase

REQ-TURN-003, REQ-ING-009. CR 500.8, 500.10a, 505.1a, 603.4.
Extend the `after` parameter of `native.turn.extra_phase` with
`CURRENT`, `THIS_MAIN`, and `THIS_COMBAT`. Resolve these values only
against the current turn and phase. The restrictions are no-ops if the
named phase is not in progress. An impersonal additional phase applies
to the active turn. Existing concrete phase names retain their
controller restriction. Emit a following main phase before the combat
in insertion order so the scheduler plays combat first. The private
turn facts `turn.firstCombat` and `turn.controllerMain` read the phase
at each evaluation, including checks at trigger resolution.

## CR-281 — Placement in a library as a cost

REQ-DSL-007, REQ-CAST-001, REQ-CAST-002, CR 118.3, 400.3, 601.2h, 602.2b.
`PUT_IN_LIBRARY` requires a source `zone`, a `selector` and a
boolean `bottom`. The selector names SELF or filters exactly that zone
without ordering or count. A single controlled battlefield permanent
or a card in the payer's hand or graveyard moves to its owner's library
through the normal replacement-aware zone change. False places it on
top, true on the bottom. No shuffle or reveal is implicit. Other costs
and current payments keep their existing wire forms.

## CR-285 — Counter placement thresholds

REQ-ING-009, REQ-EVENT-002, CR 122.6, 603.2c, 603.10. The existing
integer event filter `threshold` for `MANA_EXPENDED` also applies to
`COUNTERS_PUT`. The counts before and after the actual placement refer
to one recipient and one counter kind. A positive threshold matches
once when the count goes from below it to at least it, including when
a single placement adds multiple counters. Removing counters permits
a later upward crossing to match again. This does not change existing
individual or grouped placement triggers, event wire types or saves.

## CR-286 — Current attack destination of an object

**REQ-DSL-003, REQ-ING-009.** CR 506.4, 508.1b, 508.5, 508.7a.
Add the reference `ATTACK_TARGET_OF` with one object reference `of`.
Resolve that object's current attack destination (a player or permanent).
When it is no longer attacking, or has no destination, the reference
resolves to nothing. Keep `DEFENDING_PLAYER` for the separate player
role. The default `InterpEnv::attack_target` reports no current attack.
Rules which omit battles need a player or luminary type restriction.

## CR-288 — Optional evidence payment history

REQ-CAST-001, REQ-CAST-002, REQ-ING-009. CR 118.8, 601.2b,
601.2h, 701.59. Accept the existing `costInstance` key with value
`collectEvidence` on a single optional `COLLECT_EVIDENCE` additional
cost, without fallback. The corresponding `costPaid.collectEvidence`
test reads only the same spell's announced and successfully paid cost.
It also works on an ability triggered as that permanent enters. Other
collections and unrelated spells cannot set this history. The existing
cost, spell history and replay encodings remain unchanged.

## CR-287 — Independent characteristic formulas

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-ING-010, REQ-LAYER-005. CR 604.3a, 613.4a, 613.5.

A layer 7a characteristic-defining SET_BASE_POWER or SET_BASE_TOUGHNESS
on SELF can supply a single `value` expression from the static formula
subset. Separate abilities evaluate against the same post-layer-6 view
in every zone. Each updates only its own characteristic. The importer
requires exactly one definition for each variable statistic. Existing
SET_BASE_PT and layer 7b single-stat literal semantics are unchanged.

## CR-289 — Neighboring players in seating order

REQ-DSL-003, CR 103.1. PlayerGroup adds PLAYER_ON_LEFT and
PLAYER_ON_RIGHT. Both name at most one other player, relative to the
controller. The left neighbor is the next seat clockwise. The right
neighbor is the previous seat clockwise. Ignore players who have left
the game. A missing controller or no other player yields an empty
selection. These selectors do not target a player.

## CR-290 — Restrict public choices by face type and color

REQ-ING-009, REQ-DSL-010, REQ-DSL-011. CR 105.4, 201.4, 608.2d.
For `CHOOSE_FROM`, the existing `CARD_NAME` selector may name a single
card type or its negation. Apply this filter to faces in the registered
catalogue, including the default answer and replay. `ChoiceSpec::card_name_type`
returns the type and required membership. `FlowHost::card_names_of_type`
supplies that domain without inspecting game zones. `COLOR` accepts an
enumeration of legal color symbols. Compound selectors and hidden word
decisions remain outside these public word choices.

## CR-293 — Mana source conditions at payment

REQ-CAST-001, REQ-CAST-002, REQ-ING-009, REQ-CORE-006. CR 106.3,
601.2h, 602.2b, 605.3b. The host uses the existing private mana
riders `manaFrom.treasure` and `manaFrom.creature` to carry the
relevant source qualities at production. One paid unit contributes
one occurrence of each matching quality to its own cost history.
`costPaid.manaFrom.<quality>` reads that spell's committed payment.
`activation.manaFrom.<quality>` reads the particular activation's
payment, independent of how the source permanent was cast. No
change to pool, history or projection schema. The host generates
the extra metadata only when an ability can read it.

## CR-292 — Group payments during resolution

REQ-DSL-010, REQ-DSL-011, CR 101.4, 118.12a, 608.2d. Optional
`UNLESS.unpaidBind` accepts a bound variable and requires a player
group or EACH_OPPONENT as payer. It cannot combine with a mandatory
payment or an ifPaid branch. Each player may pay separately in APNAP
order. The body runs once with the list of nonpayers bound to the
variable and is skipped if all pay. Other UNLESS operations retain
their original first-player behavior and wire format.

## CR-294 — Controller of a searched permanent

REQ-ING-009, REQ-DSL-010. CR 110.2a, 701.23.
Add optional `underControlOf` to `SEARCH_LIBRARY` with the same
player selector used by `MOVE`. Require a battlefield destination.
The controller applies to the entering permanent only. The chooser,
owner of the searched library and shuffling player are independent.

## CR-291 — Static activation grants outside the battlefield

Requested by Fine Print ingestion. Open, additive in DSL 2.1 and saved effects.
REQ-ING-006, REQ-LAYER-005, REQ-CORE-006. CR 113.6, 118.6, 611.3a, 702.29, 702.84, 702.97.

Layer 6 ADD_KEYWORD accepts a matching HAND selector for CYCLING and
GRAVEYARD selectors for UNEARTH and SCAVENGE. The no-parameter op
GRANT_SCAVENGE_AT_MANA_COST uses the recipient's current mana cost in
the graveyard. Explicit zero is payable and an absent cost cannot be
paid. The layer effect is serialized as GrantScavengeAtManaCost
(canonical variant 22). No existing tags move. Selection follows live
ownership, type and source changes. It does not reveal a hand.

## CR-296 — Explicit activation rights and personal costs

REQ-DSL-007, REQ-CAST-001, REQ-ING-006, CR 109.5, 504.2, 602.2,
602.2a, 602.5. Explicit nonmana battlefield activation permissions may
name OWNER or ENCHANTED_CONTROLLER. The first checks the permanent's
owner. The second checks the live controller of the creature it currently
enchants. YOUR_DRAW denotes the activating player's draw step.
Eligible personal costs now include energy and an exact positive number
of cards discarded from hand or permanents sacrificed on the battlefield.
The activating player chooses and pays using their own cards or controlled
permanents. These permissions do not transfer control of the source.

## CR-298 — Controller of a copied spell or ability

REQ-DSL-010, REQ-CAST-002, REQ-ING-009, REQ-CORE-006. CR 101.4,
608.2c, 707.10. COPY_SPELL_OR_ABILITY accepts optional player
selector `copier`. If omitted, the controller of the instruction
copies the object, retaining the original wire representation.
Otherwise the named players copy in APNAP order and each such
player makes choices for their own copy. A selector matching no
players creates no copies. The source and original targets remain
bound to the resolving effect when selecting the objects.

## CR-297 — Casting restrictions tied to public exiled names

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-ING-009, REQ-LAYER-003. CR 201.2, 607.2a, 607.3, 607.4.

A CAST PROHIBITION rule can specify ofLinkedName with one declared
link ID. Intersect its object filter with the names of the linked
face-up objects still in exile. An empty set restricts nothing. A
departure trigger can use the same link. A replacement that changed
the destination, or a later return to exile under a new identity,
does not contribute a name. No additional saved information is needed.

## CR-295 — Blocking assignments and blocked status

REQ-DSL-003, REQ-ING-009. CR 506.4, 509.1g, 509.1h.
Add `BLOCKS` and `BLOCKED_BY` with a flat object reference. They test
current blocking assignments in opposite directions. `BLOCKED` tests an
attacker's status separately, including after its last blocker leaves
combat. The interpreter's `blocks` and `blocked` queries default to false
for sources of information that do not model combat.

## CR-299 — Printed equip limits, prices and timing

REQ-DSL-007, REQ-DSL-014, REQ-ING-006, CR 602.5b, 602.5d, 702.6.
EQUIP accepts optional positive 32-bit perTurn and perGame counts.
Optional activationPrice uses the activated-ability price specification
through ParamKind::ActivationPrice. These apply to each keyword instance
and retain the equip marker. TIMING_PERMISSION with action EQUIP,
timing INSTANT and a player selector lifts the sorcery restriction only
for matching players' equip abilities. Existing equip instances retain
their costs, target restrictions, and default timing.

## CR-301 — Limited casting permissions

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-CAST-001, REQ-LAYER-003. CR 118.9a, 400.7, 401.5, 601.3.

A controller CAST_PERMISSION rule with onceOnYourTurn true grants
one cast during that controller's turn. The grant can specify GRAVEYARD
and optional exileOnGraveyard, or HAND or LIBRARY with onlyMode
WITHOUT_PAYING. The library permission concerns only the known top
card. The source incarnation and generating ability identify the use,
so options from two zones in one ability share the limit. A player
with multiple routes can choose the grant to use. An ordinary cast
need not spend a grant. Only committed payments use the grant and
apply its rider. The use is recorded in existing turn-scoped state
as turn.accepted.cast.<ability ID>.grant. No new wire fields.

## CR-300 — Target-dependent activation prices

REQ-DSL-007, REQ-CAST-001, REQ-ING-009. Under CR 602.2b and 601.2c/f,
optional boolean `activationPrice.onTarget` tests the condition on the sole
announced permanent and binds TARGET slot zero for the amount and test.
SELF remains the source. CONTROLLER remains the activating player.
True requires one mandatory singleton battlefield slot without modes.
Absence and false retain source evaluation and the original wire shape
remains valid. Affordability previews test each legal target separately,
including its other discounts and taxes. The actual target sets the price
once, before payment, including for equip instances.

## CR-305 — Opening reveals that schedule a first-step action

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-EVENT-002, REQ-CORE-006. CR 103.6b, 603.7b.

The keyword REVEAL_FROM_OPENING_HAND accepts an optional delayed
parameter containing one TRIGGERED ability. Its timing is the next
upkeep of any player, the revealing player's next upkeep or that
player's first precombat main phase. No targets, modes, linked
abilities, intervening conditions or additional limits are allowed.
A reveal installs it once through the delayed-trigger registry with
the revealing player as controller. The effect can still occur if
the source changes zones. The unparameterized marker keeps its prior
behavior. No additional state or event tags are introduced.

## CR-302 — Player and permanent targets of announcements

REQ-EVENT-002, REQ-ING-009, REQ-CAST-002. CR 115.9, 601.2c,
602.2b, 603.2. CAST and ACTIVATED accept predicate filters
`announcedTarget` (any targeted player or permanent) and `onlyTarget`
(the only distinct target, which must be a player or permanent).
Record at most one match per announcement, irrespective of how
many slots repeat or match. Existing `targets` object bindings on
CAST remain unchanged. ACTIVATED also exposes `boast` and `exhaust`
true for the corresponding ability words, never inferred solely
from use limits. Uses existing EventField, filter, and canonical
binding representations. No new projection or persistent fields.

## CR-303 — Unblocked attacking creatures

REQ-DSL-003, REQ-ZONE-001, REQ-CORE-006, REQ-ING-009. CR 508.4d, 509.1h.
Add `UNBLOCKED` and a default-false interpreter query. A new attacker is
neither blocked nor unblocked until the declaration is complete. Mark
entrants after declaration as unblocked. Encode the nonempty set of
unblocked attackers before the permanent records with the reserved
length escape and discriminator 1. Without such attackers, the canonical
encoding is unchanged.

## CR-308 — Played cards

REQ-EVENT-002, REQ-DSL-006, REQ-CAST-002. CR 601.2i, 305.2, 707.10.
CARD_PLAYED names the player and card in a successful
land play or spell cast. Aliases the original CAST or
SPECIAL_ACTION_TAKEN occurrence and retains its zone fields.
Does not include putting a permanent onto the battlefield, a
copied spell, or an activated ability. Appended to EventKind.
The CAST filter `hasAdventure` identifies a normal spell with
an Adventure. On ENTERS the immutable filters `castByYou`,
`castByYouFromHand`, `castByYouFromGraveyard` and
`castByYouFromExile` compare the caster of the entering spell
with the trigger controller and the original zone when specified.
False negates the entire test, including entry without a cast.

## CR-309 — Completion and proliferation events

REQ-EVENT-002, REQ-DSL-006, REQ-ING-009. CR 309, 701.34.
DUNGEON_COMPLETED and PROLIFERATED name the player who finishes
the corresponding action. One event per action, including later
dungeons and completed proliferations with zero recipients.
TOKEN_CREATED can filter by the creator (`player`) independently
of entry control. `firstCreationThisTurn` marks every token in
the first simultaneous batch for that creator this turn.
Appended to EventKind. No change to earlier names or indices.

## CR-306 — An effect makes an attacker blocked

REQ-DSL-010, REQ-ING-009. CR 509.1h, 509.3c-d, 702.22i.
`BECOME_BLOCKED` takes a required object selector. Each unblocked
attacker in the selected set and its attacking band becomes blocked.
This raises one event per changed attacker. The action declares no
blockers and cannot supply a blocker identity. Duplicate selections
or repeated resolutions do not re-emit events for blocked attackers.

## CR-307 — Spending triggers on mana units

REQ-DSL-015, REQ-CAST-001, REQ-EVENT-002. CR 106.6a, 603.7a/d/e.
The version 1 `native.mana.add` parameter `spellBenefit` additionally
accepts `trigger:<action>:<n>:<subject>`. Actions are `draw`, `gain`
(life), `scry`, and `surveil`. The count is positive decimal u32.
Subjects are atomic spell spending tags or `spell:mv-ge:<minimum>`
(nonnegative decimal u32). On production the unit retains the producing
controller and source. A successful matching spell payment by that
player queues one delayed trigger per spent unit. It waits for ordinary
trigger placement. Unspent units, rejected payments, other spending
purposes, and nonmatching spells create no trigger. Existing tags and
units without these triggers retain their encoding and behavior.

## CR-310 — Chosen-source filters on standing prevention

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-EVENT-001, REQ-LAYER-003. CR 607.2d, 608.2h, 615.1a.

On a printed DAMAGE_DEALT prevention matcher, ofChoice names
chosenColor or chosenName on the source of the replacement. The damage
source must match the stored choice and all other source filters.
If no matching choice exists the effect prevents nothing. This uses
the existing event matcher and persistent choices with no wire change.

## CR-311 — Current sticker designation

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-LAYER-005. CR 123.4, 613.7k.

HAS_DESIGNATION kind STICKERED tests whether the subject currently
carries at least one sticker. Use the existing timestamp ledger keyed
by object incarnation and sticker identity. Neither a prior sticker nor a
ticket counter satisfies this predicate. Changing control does not
change which object is stickered.

## CR-313 — Colors available to mana abilities

REQ-ING-008/009, REQ-CAST-001. CR 105.4, 106.7, 605.3b, 608.2d, 700.5.
For an activated tap output, `native.mana.add` v1 can qualify its
`chosenColor` with one of `colorAmong` or `eachColorAmong`. These take
a complete object filter on the battlefield or in a graveyard. All five
WUBRG modes must have the same scope in canonical order. The former
offers one choice among present colors. The latter adds one of each
present color without a choice. No colors means no mana. A separate
five-color form uses one REPEAT per mode with the corresponding devotion
of the controller. The menu uses the post-tap color set and actual
production re-evaluates the expression after payment. Illegal shapes,
hidden zones and inconsistent branches are rejected at registration.

## CR-315 — Binding an activated ability on the stack

REQ-EVENT-002, REQ-CAST-003, REQ-ING-009. CR 602.2a, 605.3b, 707.10.
ACTIVATED exposes the object field `stackAbility` for
activations placed on the stack. Its source and controller retain
their existing meanings. Immediate mana abilities have no such
field. A bound ability can be copied only while its exact stack
object remains present. Nonmana ACTIVATED has `lifePaid` and
`sacrificed` filters, with `amount` reporting the life paid for
the activation. These are local to the payment, including when
the source has left play. Nested mana activations do not count.
No new wire fields are required for events without a binding.

## CR-312 — Sticker sheets and setup

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-002, REQ-FMT-001, REQ-API-002, REQ-CORE-006, REQ-LAYER-005.
CR 103.2d, 123.1–123.9, 613.7k.

CardDefinitionDSL.stickerSheet, when present, marks a supplementary
entry. Its sole NORMAL face has cardTypes ["Stickers"] for indexing.
It cannot enter a main deck, sideboard or command zone. The face name
joins three names, each 1–128 UTF-8 bytes with single space separators.
artCount counts distinct markers (1–32). abilitySplit partitions the
face's ordered abilities into two nonempty groups (32 abilities total
at most). Spell instructions are not abilities granted by sheets.
abilityCosts gives the two ticket prices. stats gives two triples of
tickets, power and toughness. Ticket costs are in 1–32 and stats are
unsigned bytes. The canonical definition hash covers the metadata,
ability content and order. Each grant undergoes its own smoke test.

DeckSubmission.stickerSheets references registered, playable definition
ids only. The default empty list is omitted. Constructed pools contain
10–4096 sheets, unique by normalized name. The upper bound is an engine
resource limit. DeckRules.limited (default false and omitted) instead
accepts 0–3 selected sheets, permitting identical copies. The sealed
pool provenance check belongs to the tournament organizer.

Reveal in seat order before shuffling libraries. The match PRNG selects
three sheets from each sorted constructed pool. Use every submitted
limited sheet. PlayerView.stickerSheets and chosenSheets are public
sorted id lists, absent if empty. The state and loop hashes include both
lists only when sheets are used. Match and replay definition pins include
all submitted ids. Existing ordinary definitions, games and views keep
their encodings. No sheet is an object in a game zone.

## CR-314 — Temporary spell prices

REQ-CAST-001, REQ-ING-006/009. CR 601.2f, 601.2i, 608.2h, 611.2.
A resolved COST_INCREASE or COST_REDUCTION may specify `nextCast:true`
with a stack filter. Capture any `genericAmount` at resolution. Check
spell qualities on each proposed cast. Apply and consume all matching
single-use changes together on a completed cast, even if the price
would already have been zero. Merely inspecting a price, reversing an
announcement, activating an ability or copying a spell does not consume
a use. An explicit duration still expires unused changes. No new
opcode, encoding or state field is required.

## CR-316 — Players creating tokens together

REQ-DSL-010, REQ-ING-009, REQ-SUB-001. CR 111.2, 701.7a. For
`CREATE_TOKEN` with `modifiers.createdByController`, use the full
`controller` selector. For `CREATE_COPY_TOKEN`, optional
`except.creator` is the same player selector. Optional boolean
`includeController` in the corresponding map adds the instruction's
controller to the selected creators. It requires a creator selector.
Each distinct player owns and controls their share in one batch.
Evaluate counts, copy sources and players before creation. Check
the limit on the entire batch before allocating any token cards.
Existing single-creator instructions retain their behavior.

## CR-319 — Library operations and their actors

REQ-EVENT-002, REQ-ING-009. CR 701.23, 701.24, 603.2.
The existing SEARCHED_LIBRARY and SHUFFLED kinds identify the
player performing the action without exposing card identities.
The search owner field names the library owner, and `ownLibrary`
tests whether the searcher and owner coincide. The optional
EffectHost::searched_library hook fires after a completed search,
including a search that found no cards. A shuffle is distinct from
reordering a subset. Existing hosts default to no observer.
For DISCARDED, the optional `causedBy` event field names the
controller of the resolving discard instruction. A cost or
cleanup discard does not inherit this field (CR 701.9).
The DRAWN filter `exceptFirstDraw` excludes only the first
actual draw of the player in each of their draw steps. CAST's
`exceptFirstCast` counts all spells by that player each turn,
independently of any matching trigger source (CR 121.2, 504.1).

## CR-318 — Limited alternative payment grants

REQ-CAST-001, REQ-ING-009. CR 118.9a, 400.7, 601.2b, 601.2i.
A permanent granting an ALTERNATIVE price for matching spells may
specify `oncePerTurn` on ALT_COST_GRANT. EACH permits one selection
per turn. YOURS also requires the grant's controller to be active.
Only the selected source and ability are spent on a committed cast,
using the existing per-turn usage ledger. Printed alternatives come
first in the proposal. An alternative is never a zone permission.
Unrestricted grants retain their previous representation.
A grant with `useManaValue:true` must have exactly one PAY_LIFE X or
PAY_MANA {X} item. Replace that X with the prospective spell's mana
value before asking about payment, without assigning X on the spell.

## CR-320 — Offered spells during resolution

REQ-DSL-010, REQ-CAST-002, REQ-ING-009. CR 601.2, 608.2d, 608.2g.
CAST_FROM accepts optional `offer` ONE or ANY and `spellFilter`
predicate. Without an offer the existing ordered action remains.
ONE allows up to one legal spell. ANY lets the caster stop or
select a remaining spell after each cast. The initial object
identities are locked, then legal and payable faces are evaluated
again for each choice. The predicate applies to the prospective
spell, including its chosen face. Offers cannot disclose an object
unknown to the chooser. Omitted members retain their earlier
encoding. This action grants no later casting permission.

## CR-317 — Place a sticker and retain effects between public zones

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-DSL-006, REQ-DSL-010, REQ-ING-006, REQ-ING-008, REQ-EVENT-002,
REQ-LAYER-005, REQ-CORE-006. CR 123.1–9, 400.7, 613.1c, 613.1f, 613.7k.

PUT_STICKER has a required objects selector and optional kind (NAME,
ART, ABILITY or POWER_TOUGHNESS). The current controller chooses one
public-zone object they own from the selector, then one currently
available sticker on a selected sheet. No selection occurs if there is
no eligible placement. The object's controller chooses a name insertion
position. Pay ticket counters once on placement. STICKER_PLACED reports
the object, the placing player and the kind. Art is a marker only. Ability
grants are distinct. Name insertion belongs to layer 3 and keeps its word
offset even when the underlying name changes. Layer 6 and 7b handle
ability grants and base stats. None is copiable. The new insertion
modification has canonical tag 23. Placements use the existing sticker
timestamp ledger plus sparse host records. Hidden-zone transitions clear
the placement and free the sticker. Public-zone transitions preserve
order and do not charge or trigger again.

For ordinary four-row supplementary sticker sheets, import two ticketed
ability rows and two ticketed power/toughness rows, preserving the input
fingerprint. The three name stickers have unambiguous boundaries only
if there are three words. Otherwise the source must supply
stickerNameLengths, an array of three positive byte-sized integers
whose sum is the number of words in the name. Reject malformed hints.
The printed sheet format has three art stickers, per Wizards of the Coast,
[Unfinity Mechanics](https://magic.wizards.com/en/news/feature/unfinity-mechanics-2022-09-20).
No card identifiers or artwork are embedded in the implementation.

PlayerView.placedStickers is omitted when empty. Entries give the
zero-based sheetIndex and markerIndex in stable order. Markers 0–2 are
names, 3–4 abilities, 5–6 power/toughness and the remainder art.
Each visible object id is public. Omit object and insertion offset for
hidden characteristics. Merging or melding consolidates the physical
markers without firing placement again. When the merged object moves to
a public zone, its owner chooses one component for all markers.

## CR-322 — Spending on activated keywords and turning face up

REQ-ING-009, REQ-CAST-001. CR 106.6, 116.2b, 602, 702.37.
The `native.mana.add` v1 spendOnly parameter accepts the atomic tags
`ability:keyword:equip`, `ability:keyword:power_up`, `ability:keyword:crew`,
`special:face-up` and `special:creature-up`. The first three test the
keyword of the actual ability. The latter two require the special
action of turning a permanent face up. The creature qualification
reads the face-down characteristics. Normal restrictions and ordered
unions retain their previous representation.

## CR-324 — Spending permissions

REQ-ING-009, REQ-CAST-001. CR 106.6, 609.4.
A MANA_RULE with action `SPEND_AS` and `as` equal to `ANY_COLOR` or
`ANY_TYPE` applies to payments by the affected players. Optional
`purposes` uses one spending-purpose tag or a union of such tags.
Without a purpose filter this includes activations, special actions and
payments during resolution. Preserve each unit's actual type, snow
status, restrictions, history and source when assigning mana.

## CR-325 — Grouped library results and spell budgets

REQ-DSL-010, REQ-CAST-002, REQ-ING-009. CR 608.2d, 608.2g,
608.2h, 701.13a, 701.20a-b. Optional LIBRARY_UNTIL.combined
collects the selected players' complete library results in the
same three ordered bindings before executing the body once.
The stop count still applies to each library independently.
Absent or false preserves the previous per-player body.
CAST_FROM accepts optional maxSpells and maxManaValue expressions,
evaluated once when casting begins. Each completed cast counts
once, at its chosen face's mana value. Declines and uncastable
cards consume neither allowance. New fields are omitted when
unused and no casting permission survives the instruction.

## CR-323 — One attack requirement per declaration

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-TURN-002, REQ-CORE-001. CR 508.1c–d, 802.3a.

`ATTACK_REQUIREMENT` accepts the optional rule parameter `perDeclaration:true`.
The requirement scores once when at least one declared attacker matches
both the attacker and attack-target selectors of this entry. Each entry
counts independently. A malformed flag or combining this flag with
`goaded` makes the entry ineffective. Omitting the flag preserves the
existing per-creature semantics. Maximal compliance accounts for the
same declaration-wide condition, respects all restrictions and never
requires paying an attack cost.

## CR-327 — Declaration-only combat permissions

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-LAYER-003, REQ-TURN-002. CR 302.6, 508.1a, 509.1a–b,
609.4, 702.9b, 702.17.

`ATTACK_AS_THOUGH` accepts `ignore:SUMMONING_SICKNESS` to bypass the
continuous-control check for selected attackers only. This does not
enable tap costs, enlist, or attacks by tapped creatures or defenders.
`EVASION` accepts `asUntapped:true` for selected blockers, or
`asReach:true` with both `blockers` and `attackers` selectors. The
latter relaxes only the flying keyword's blocking condition. Other
requirements and restrictions remain effective. No permission grants
actual keywords or mutates permanent status.

## CR-328 — Position in an ordered zone

REQ-DSL-003, REQ-EVENT-002, REQ-ING-009. CR 101.4, 401.2,
404.2, 608.2e. Predicate ZONE_POSITION with cmp and value
compares the object's zero-based position in its own library
or graveyard, measured from the top, using the same indices
as the existing ordering key. False for other zones or player
subjects. This allows selecting the top N of each library in
one simultaneous action, without a per-player cutoff on the
combined result. It does not reveal the selected objects.

## CR-329 — Sacrifice history

REQ-DSL-003, REQ-ING-009, REQ-CAST-001. CR 701.21, 603.10a.
`HISTORY.PERMANENTS_SACRIFICED_THIS_TURN` takes an object with an
optional `where` predicate. Count each completed sacrifice once.
Its pre-event snapshot supplies the controller, token status and types.
The destination need not be a graveyard. Only matches reading this
query retain and encode these views, which expire on the next turn.

## CR-331 — Untap restriction for the targeted player’s next step

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-009, REQ-DSL-010, REQ-TURN-002. CR 115.10, 502.3, 611.2a.

For a permanent-duration `UNTAP_RULE` with `untaps:false`, `nextUntap`
may be a player reference `{"ref":"TARGET","slot":n}`. Resolve it and
the object selector once during the instruction. An empty target has
no effect and multiple players in a single slot are invalid. The rule
expires at that player's next untap step, including if an affected
permanent changes controllers. The existing string forms `CONTROLLER`
and `OBJECT_CONTROLLER` retain their former meanings.

## CR-330 — Attachment recipients

REQ-EVENT-002, REQ-ING-009. CR 701.3b–d. The ATTACHED event retains
the attachment as its subject and exposes the new host as a recipient
object or player for filters and binding. Only a permanent host sets
permanentHost to true. An unchanged attachment produces no occurrence.
UNATTACHED still reports the departing attachment independently. Existing
event kinds, fields, wire encoding and replay inputs remain unchanged.

## CR-334 — Match a particular basic landwalk ability

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-ING-009, REQ-LAYER-003, REQ-LAYER-005, REQ-TURN-002.
CR 609.4, 702.14a–d.

In `HAS_KEYWORD`, `REMOVE_KEYWORD` and `FORBID_KEYWORD` the selectors
`PLAINSWALK`, `ISLANDWALK`, `SWAMPWALK`, `MOUNTAINWALK` and `FORESTWALK`
refer only to `LANDWALK` instances whose sole qualifier is the corresponding
positive subtype. The existing `LANDWALK` selector still matches all
instances. The actual ability representation remains `LANDWALK` with
typed `types` operands. Supertype and card type qualifiers must be
satisfied by the same land as any subtype qualifier. An `EVASION` rule
with `ignoreLandwalk:"ALL"` permits blocks through any such instance,
including compound walks. Other evasion rules remain in force.

## CR-321 — Shared and distinct characteristics of selected targets

REQ-DSL-005, REQ-CAST-001, REQ-ING-009. CR 115.3, 601.2c, 603.3d,
608.2b, 707.10c. A target slot may carry one optional `group`
constraint on a set of battlefield or graveyard objects. The values
`SHARED_CARD_TYPE`, `SHARED_PERMANENT_TYPE`, `SHARED_CREATURE_TYPE`,
`SHARED_COLOR` and `SHARED_NAME` require a common characteristic.
`EQUAL_POWER`, `EQUAL_TOUGHNESS` and `EQUAL_MANA_VALUE` compare
numeric characteristics. `DIFFERENT_MANA_VALUES` allows at most one
card of each mana value. Grouped choices use the existing candidate
groups and distinctGroups channels. The group, previous-slot,
per-opponent and single-graveyard constraints are mutually exclusive.
Omission preserves the existing encoding.

## CR-335 — Hexproof from abilities

REQ-DSL-014, REQ-CAST-001, REQ-ING-006. CR 702.11d–h, 115.1.
The optional `HEXPROOF` parameter `abilitiesOnly` accepts only `true`
without `from`. Expand it to the opponent-scoped targeting prohibition
with `sourceKind: ABILITY`. It covers activated and triggered abilities
and does not restrict spells or effects that do not target. Hexproof
from each color uses five quality predicates via the existing `from`
list. Plain hexproof and previously serialized qualities are unchanged.

## CR-336 — Nonmana listeners for tapping a permanent for mana

REQ-CAST-002, REQ-EVENT-002, REQ-ING-009. CR 106.12, 605.1b, 605.4a.
The ACTIVATED event for an activated mana ability sets
tappedForMana when its activation cost included the tap symbol.
An ordinary triggered ability may match this field together with the
activator and source. Existing triggered mana abilities still resolve
immediately without using the stack. No other event or payment sets
this field. No wire shape, default or saved replay input changes.

## CR-338 — Identify the current attack recipient

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-ING-009, REQ-DSL-003, REQ-LAYER-005, REQ-TURN-002.
CR 508.1b, 508.1k, 508.4.

The object predicates `ATTACKING_PLAYER` and `ATTACKING_LUMINARY` require
a `player` selector. The former tests whether the current attack directly
targets a selected player. The latter tests whether it targets a Luminary
controlled by a selected player. A Battle being attacked satisfies neither.
An attacker with no remaining attack recipient also satisfies neither.

## CR-340 — Grouping attacks by declaring player

REQ-DSL-006, REQ-EVENT-002, REQ-CORE-006. CR 508.1, 508.3,
603.2c, 805.10. ATTACKS with batch ONE_OR_MORE admits the
additional batchBy value ATTACKING_PLAYER. Group by the attackingPlayer
event field, captured from the declared attacker at declaration. PLAYER
continues to group attacks by directly attacked player. Old matcher
encoding is unchanged. The firstAttack boolean matches an object's first
declaration as an attacker that turn, independent of changes of controller,
including earlier declarations before the ability became active. An object
entering attacking has no declaration. Turn history uses the existing
declarations checkpoint only when the match requires it.

## CR-337 — Upper limits for totals across a slot

REQ-DSL-005, REQ-CAST-001, REQ-ING-009, REQ-NET-003. CR 107.3,
115.3, 601.2c, 603.3d, 608.2b. Optional `total` on a zero-minimum
target slot is an object with `metric` (MANA_VALUE, POWER or TOUGHNESS)
and `max` (a nonnegative LITERAL or the value X). The slot selects
public battlefield objects or cards in graveyards. Group constraints,
X-bound cardinality and totals are mutually exclusive. Check the
aggregate at announcement and on resolution using current values.

A CHOOSE_TARGETS slot may carry `group` as in CR-321, or `total`
with `metric`, integer `max` and an ordered `values` array of
`{target,value}` for its candidates and retained targets. No hidden
candidate information is included. Preserve the existing canonical
encoding when neither property is present.

## CR-343 — Fixed mana payments during resolution

REQ-DSL-010, REQ-CAST-002, REQ-ING-009. CR 118.3c, 118.12, 605.3a.
UNLESS with mandatory true additionally accepts one PAY_MANA
cost made only of generic, colored, colorless and snow symbols. The
payer may activate mana abilities but need not do so. Payment cannot
be declined once the pool contains enough usable mana. An unsuccessful
payment consumes no partial amount. Mana abilities already activated
remain resolved. Existing optional costs and wire fields are unchanged.

## CR-341 — Public returns and paid cast alternatives

REQ-DSL-010, REQ-CAST-002, REQ-FMT-004. CR 118.9a, 400.7j, 601.2b.
`FOLLOW_MOVE` also accepts a face-up `MOVE` to the battlefield. Bind
only resulting public cards whose original identities were selected
and whose destination is the battlefield. Departure filters and former
controller bindings are invalid for this action. A `CAST` event can
filter `alternativeCost` by the lower-case paid cost keyword. An
ordinary cast via a permission does not inherit an earlier payment.
No new required fields or changes to existing encodings.

## CR-346 — Departure without dying

REQ-EVENT-002, REQ-ING-009. CR 603.6c, 603.10a, 700.4.
The boolean filter withoutDying on LEAVES_BATTLEFIELD requires an
actual move to a known destination outside the graveyard. An absent
destination cannot prove the condition. Match the departing object in
its pre-event state and test the final destination after replacements.
The event data and existing wire fields are unchanged.

## CR-347 — Match literal mana symbols and count colored mana symbols

Requested by Fine Print ingestion. Open, additive in DSL 2.1.
REQ-ING-006, REQ-ING-009, REQ-DSL-003, REQ-LAYER-003, REQ-LAYER-005.
CR 107.4, 202.1, 202.2, 700.5.

`HAS_MANA_SYMBOL` requires `symbol`, one canonical braced mana symbol.
An exact match for `{R}` excludes hybrid symbols. An exact match for
`{X}` examines the mana cost independently of the announced value of X.
`AGGREGATE` accepts the new attribute `MANA_SYMBOLS`, which requires
a `color` word reference. Each object contributes its number of mana
symbols of that color, including matching hybrid and life-paid symbols,
each counted once. Missing mana costs contribute zero. The count does
not include devotion modifiers. Other attributes still reject `color`.

CR-347 event binding. A `CAST` event supplies the announced value of X as
`castX` from spell history. Binding this amount to `$entryX` makes it
available to the triggered ability independently of the spell's later zone.

## CR-348 — Count creatures that convoked a spell

REQ-CAST-001, REQ-EVENT-001. CR 601.2h, 702.51, 614.12.
`MODIFY_EVENT.set.counterMultiplier` accepts `CREATURES_CONVOKED` on
entry. Count creatures used for convoke when paying for this spell,
excluding mana abilities and other payment methods. No casting history
means zero. This optional extension adds no required fields.

## CR-349 — Type of the sacrificed cost object

REQ-CAST-001, REQ-ING-009. CR 118.11, 601.2h, 608.2h.
`cost.object.sacrificed.type.<name>` reads a card type or subtype
in lower case. It yields one for that quality immediately before a
single paid sacrifice and zero for a different quality. It is unbound
outside the payment scope. An unrelated sacrifice or a replacement
that avoids the sacrifice does not satisfy the test.

## CR-351 — History in characteristic formulas

Requested by Fine Print ingestion. Open, additive default trait methods.
REQ-ING-006, REQ-LAYER-003, REQ-LAYER-005, REQ-CORE-006. CR 604.3, 613.4a.

`ObjectWorld::layer_history` optionally provides the executed event ledger.
`LayerEnvironment::layer_history` optionally provides the turn and ledger
for cache invalidation. Both default to `None`. A draw count, life total
change or unfiltered cast count in a characteristic can read only an
executed ledger total, never a recursive query over other objects. A
missing ledger leaves that formula unavailable. History stays internal
to evaluation. No private card identity enters the projection.

## CR-353 — Locally defined X for resolution payments

REQ-DSL-010, REQ-CAST-002, REQ-ING-009. CR 107.3, 118.12, 608.2h.
Optional UNLESS.costX holds a value expression for a single
PAY_MANA {X} or PAY_LIFE X cost without unpaidBind. Evaluate the
expression once in the enclosing context and use its nonnegative
result for the payment and either outcome. Discard the local X when
the instruction ends. Omission preserves existing payment behavior
and serialization. Targets still use the announcement context.

## CR-352 — Digital actions that refer to their results

Requested by Fine Print ingestion. Additive optional native fields.
REQ-ING-006, REQ-ING-009, REQ-FMT-004, REQ-API-004. EXT-DIGITAL 1.0.

A seek, conjure, duplicate or draft can carry `thenEdit`, with the
same perpetual change fields as a direct edit. It cannot supply a new
selector. Apply the change only to physical cards produced by this action.
Draft can also carry `twice`, `putOntoBattlefield` and `chooseOne` to deploy
one or both results after the last offer. Conjuring an entire linked
book uses `all` on CONJURE_FROM_BOOK. Existing fields keep their meaning.

## CR-355 — Counter prohibitions for spells cast by a player

REQ-CAST-001, REQ-ING-009. CR 601.2i, 701.6, 707.10.
A resolved `PROHIBITION` for action `COUNTER` can specify
`nextCast:true` to protect the next matching spell a selected player
successfully casts during the effect. `castThisTurn:true` instead
restricts the prohibition to matching spells that player cast this
turn. A copy is not a cast. Directly targeted prohibitions retain
the public target identity bound at resolution.

## CR-354 — One voluntary payer for a group

REQ-DSL-010, REQ-CAST-002, REQ-ING-009. CR 101.4, 118.12, 608.2e.
Optional UNLESS.firstPayer is a binding name on a group
offer. Ask each eligible player in APNAP order until one pays.
Run ifPaid once with the binding in scope, or body once if nobody
pays. Mutually exclusive with unpaidBind, mandatory payment and
costX. Omission preserves existing behavior and serialization.

## CR-356 — Simultaneous selections by multiple players

Requested by Fine Print ingestion. Additive optional CHOOSE_FROM fields.
REQ-DSL-010, REQ-DSL-011, REQ-ING-009. CR 101.4, 608.2d, 609.3, 701.21a.

`eachChooser` binds the current member of the chooser group while
evaluating the OBJECTS candidates and bounds. Eligible players choose in
APNAP order, or in turn order from the controller for `startWithController`.
`alsoChoose` lists additional object selectors for each player's choice,
with the same bounds. The same object can satisfy multiple selections.
The body runs once with the union of choices only after all players have
chosen. The per-player binding is local, and pile division is separate.
Existing single-selection instructions keep their behavior.

## CR-358 — Number of matching simultaneous events

REQ-EVENT-002, REQ-ING-009. CR 603.2c. ONE_OR_MORE events may
bind batchCount to a variable in the existing event bind map. Its
value is the number of matched events in this group after subject
and player restrictions. It does not sum amounts or count unrelated
events. Ingest uses $eventAmount to read this count as event.amount.
No effect on existing triggers without the binding.

## CR-357 — Granting object of an attachment ability

Requested by Fine Print ingestion. REQ-DSL-003, REQ-ING-006, REQ-LAYER-005.
CR 113.7a, 201.5, 400.7, 608.2h, 613.1f.

`{"ref":"GRANT_SOURCE"}` refers to the granting attachment in an activated or
triggered ability granted by its printed layer-six ADD_ABILITY. SELF continues
to name the recipient. The engine binds an unsigned `grantObject` on the
live ability, preserving that incarnation on the stack and in copies. Sealed
definitions, imports, overrides and registration reject bound references and
references outside that template. Leaving the battlefield does not redirect a
reference to a new incarnation. Control and ownership are read from the named
object, including last known information when applicable.

## CR-361 — Unattaching as a cost

Requested by Fine Print ingestion. REQ-DSL-007, REQ-CAST-001, REQ-ING-006.
CR 118.3, 602.2b, 701.3d.

`DETACH` requires exactly one `object` reference to SELF or GRANT_SOURCE.
The permanent must still be attached, and a granting attachment must
still be on the recipient. Payment emits an UnattachFrom event for that
attachment and host, preserving unrelated attachments and trigger detection.
Existing costs and default actions are unchanged.

## CR-360 — Exile an entering cohort on departure

REQ-DSL-010, REQ-EVENT-002, REQ-ING-009. CR 400.7, 611.2,
614.1, 702.84a. ZONE_RULE action EXILE_IF_LEAVES, with PERMANENT
duration and an objects selector, records the departure replacement
on the selected battlefield incarnations. The marker persists through
control changes and cleanup but does not follow the card to another
zone. An existing move to exile has the same destination. Existing
EXILE_IF_DIES and EXILE_IF_CREATURE_DIES remain turn-limited.

## CR-359 — Last known information of departing permanents

REQ-DSL-010, REQ-ING-009. CR 400.7, 608.2h, 701.21a.
An optional `previousBind` on `FOLLOW_MOVE` binds the original battlefield
identities of actual departures for the remaining instructions. Only
battlefield departure actions permit this field. The binding must differ
from `bind` and `controllerBind`. Its members retain last known information
even if a token disappears or the new card changes zones. The existing
`bind` still identifies only new public card objects. Without this field
the encoding and behavior are unchanged.

## CR-362 — Announced alternatives and specialization

Requested by Fine Print ingestion. REQ-DSL-006, REQ-DSL-007, REQ-CAST-001,
REQ-FMT-004, REQ-EVENT-002, REQ-ING-006. CR 601.2b, 602.2b. EXT-DIGITAL 1.0.

PAY_ONE_OF accepts two through 32 distinct fixed alternatives. The existing
choice index and stack payment history identify the committed branch.
The optional `paymentOrder` of SPECIALIZE maps that index to a variant.
An activation can only use its own committed payment. Omitting the mapping
retains the private selection. SPECIALIZED carries the actor and current
object after its new definition and abilities take effect.

## CR-363 — Locally defined X shared by several instructions

REQ-DSL-010, REQ-ING-009. CR 107.3c, 107.3i, 608.2h.
`REPEAT` accepts an optional `withX` value expression. The host evaluates
`times` in the caller's scope. If it will execute the body, the host also
evaluates `withX` there once, flooring the result at zero. That value is X
for the entire body across iterations. A nested definition restores the
outer value on return. A local X requires no player choice and does not
change the calling ability or its cost. Omitting this field preserves
existing behavior and encoding.

## CR-364 — Teamwork targets and mode selection

REQ-CAST-002, REQ-DSL-005, REQ-ING-009. CR 601.2b–c, 702.194.
Target slot `ifCost` also accepts `TEAMWORK` and `NOT_TEAMWORK`. Only
the announced branch chooses targets. A two-mode spell that requires both
modes instead of one when `costPaid.teamwork >= 1` uses the all-modes
announcement before selecting targets. Choosing both incurs the printed
teamwork cost once. The `CAST` filter `teamwork: true` matches a completed
cast using this additional cost. Existing encodings remain unchanged.
At cast detection, a typed spell ordinal can use `THAT_PLAYER` to count
only the caster's spells. Activation filters `sourcePermanent` and
`activatorControlsSource` test battlefield presence and control, using
last known information if the source moved during payment.

## CR-368 — Counters as part of an entry choice

REQ-DSL-009, REQ-EVENT-001, REQ-ING-006. CR 107.3, 122.6, 614.12,
616.1c, 707.9e. Optional `COPY_ENTRY.entryCounters` maps nonempty counter
kinds to positive literal amounts or `X`. X belongs to the entering spell
and defaults to zero when it was not cast. A nonempty map applies only
when a donor was chosen. Entry combines those counters with other entry
changes before counter replacements. Neither the extra counters nor the
tapped status change copiable values. Omitted means no additional counters.

## CR-369 — View and domain events (SRS 15.2, 15.4): what was announced on the stack
Requested by: public-state (#511)   Kind: additive   Status: open
Change:
- New wire type `Announcement` = `{abilityId: string | null, modes: string[], targets: [{slot:
  integer, target: HolderView}]}` (`HolderView` = `{kind: "OBJECT" | "PLAYER", id: string | null}`,
  unchanged). `abilityId` is `null` for a spell; `modes` has the ids of the chosen modes.
- An object entry of the view (`ObjectEntryView`) gets the optional member `announcement`. It is
  present only for an entry of the stack whose announcement the viewer may know, and omitted
  otherwise. The view reads the current targets, so changed targets are shown.
- `SpellCastEvent`, `AbilityActivatedEvent` and `TriggerPutOnStackEvent` get `announcement`
  (`null` when withheld). `AbilityActivatedEvent` also gets `stackObjectId` (`null` for a mana
  ability). Data without these members still decodes.
- Rust: new public `view::{Announcement, AnnouncementView, AnnouncedTargetView}`; the three
  `OmniscientEvent` variants get `announcement`, and `AbilityActivated` gets `stack_object`. Code
  that builds or matches these variants without `..` must add the fields.
Why: REQ-NET-004, REQ-CORE-004. The controller announces the modes as the ability is put on the
stack (CR 603.3c, 700.2b), and no view or event told the other players. Withheld (R12) from who
could not identify the source, and for what a sandbox command injected or put on the stack.
Consumers affected: `bindings/wasm-js` and `bindings/dotnet` types (updated; both keep unknown
members). `include/fineprint.h` passes JSON and doesn't change. The clients ignore the new members
until they use them.

## CR-370 — Token host hook (revises CR-261) and a native flip effect
Requested by: entry-moves (#403, #499)   Kind: hook replaced, native effect added   Status: open
Change:
- The trait hook `emit_tapped_tokens` is replaced by `emit_entering_tokens(choices, events,
  attachment, entry: &TokenEntry) -> Result<Option<BusReport>>`. `TokenEntry` = `{tapped: bool,
  counters: BTreeMap<String, i64>}` is exported from `effects`. The default returns `Ok(None)`: the
  tokens are then tapped and get their counters in separate batches, as before.
- New native effect `native.permanent.flip`, version 1, parameter `objects` (a selector). Cards
  that flip can use it; no wire type changes.

## CR-371 — Keys and ids of determinized forks (revises CR-098)
Requested by: forks (#438, #454, #456, #469, #476, #494)   Kind: behaviour; no schema change   Status: open
Change:
- `forkMatch` with `determinizeFor`: library and hand cards that the player cannot identify have
  other `OBJ_n` and `CARD_n` ids in the fork than in the match. The object ids start at 2^49. Ids
  of cards that the player identifies, and object ids that their open question lists, stay.
- All keys, saves and checkpoints of determinized forks change. A fork that goes on differently
  from an earlier one with the same key gets a key of its own.
- `revealTo` of an object choice: its players identify the picked cards afterwards, also in their
  views (`getPlayerView`).

## CR-372 — Conditional mode bounds on triggered abilities
Requested by: leftovers (REQ-DSL-005, REQ-ING-008)   Kind: additive   Status: open
Change:
- `modes.conditional` is accepted on a TRIGGERED ability. The bounds are settled once, when the
  ability is put onto the stack. It stays refused on ACTIVATED abilities.
- A SPELL whose conditional bounds compare `costPaid.printed` with at least 1 announces both modes
  if the printed additional cost is paid, as `costPaid.teamwork` already did. The label of the
  choice starts with "Additional cost (both modes)".
Why: abilities that choose one mode, or more if a condition holds.
Consumers affected: DSL decoder and encoder, live host, ingest, clients that show choice labels.

## CR-373 — Three rule actions: PRODUCE_INSTEAD, LOYALTY, ENTER_BATTLEFIELD
Requested by: leftovers (REQ-DSL-014, REQ-CAST-001, REQ-EVENT-001)   Kind: additive   Status: open
Change:
- `MANA_RULE` `{action: "PRODUCE_INSTEAD", objects, atLeast, mana}`: a matching permanent tapped for
  at least `atLeast` mana produces `mana` (coloured or colourless symbols, at most 16) instead.
- `TIMING_PERMISSION` `{action: "LOYALTY", timing: "INSTANT", objects}`: the player may activate
  loyalty abilities of these permanents whenever an instant could be cast.
- `PROHIBITION` `{action: "ENTER_BATTLEFIELD", objects}`: `objects` names cards in a graveyard, a
  library, a hand or exile; they can't be put onto the battlefield from there.
- Any other or missing parameter is a registration fault.
Why: these clauses had no form in the DSL.
Consumers affected: live host, registration, ingest. No wire type changes.

## CR-374 — Facts for cost reductions: ADVENTURE and `opponent.colorlessLands`
Requested by: leftovers (REQ-CAST-002)   Kind: additive   Status: open
Change:
- `HAS_DESIGNATION` `ADVENTURE` holds for a card with an adventurer layout outside the battlefield
  and the stack.
- The value `{MEMORY: "opponent.colorlessLands"}` counts the lands that opponents control and that
  could produce colourless mana.
Why: discounts that count these cards.
Consumers affected: live host, expression reader, ingest.

## CR-375 — `tapUnlessBehold` on an ENTERS replacement
Requested by: leftovers (REQ-EVENT-001)   Kind: additive   Status: open
Change:
- The replacement parameter `tapUnlessBehold` names what the player may behold: a matching permanent
  they control, or a matching card in their hand, which is revealed. Otherwise the permanent enters
  tapped.
Why: the existing reveal parameter offers only cards in the hand.
Consumers affected: live host, registration, ingest.

## CR-376 — Static conditions that read linked exile
Requested by: leftovers (REQ-DSL-014)   Kind: additive   Status: open
Change:
- The condition of a static ability may use COUNT and DISTINCT over a selector in EXILE with
  `SAME_AS {ref: "LINKED", linkId: "action.linked.exiled.…"}`. Other LINKED reads stay refused.
Why: bonuses that depend on the types among the cards exiled with the source.
Consumers affected: layer engine, registration, ingest.

## CR-377 — Native effect `native.permanent.become_copy`
Requested by: leftovers (REQ-DSL-015)   Kind: additive   Status: open
Change:
- Version 1, parameters `objects` and `of` (selectors) and `duration` (a DurationAST), all required.
  The permanents become copies of the one object `of`, with its copiable values at resolution.
  Unreadable or extra parameters are a registration fault.
Why: no instruction makes an existing permanent a copy of another object.
Consumers affected: native registry, live host, ingest allow-list.

## CR-378 — Proposals from the card wording work, part A
Requested by: parser-a   Kind: additive (proposals)   Status: open
None of these is needed by the merged code.

1. **Selectors:** allow characteristic predicates beside `stackKind`, so that a mixed stack target can name the kind of stack object in one typed field instead of `HAS_DESIGNATION kind:"TRIGGERED_ABILITY"`.
2. **Resolution payments:** allow `PAY_ENERGY` in `UNLESS.mandatory` and with `costX`, so that paying a chosen amount of energy is a payment instead of a counter removal.
3. **`COPY_ENTRY`:** allow one follow-up operation on the copied card, replacing `match.filters.exileCopied`.
4. **Documentation:** list the additive free-form names now read by the host: `MODIFY_EVENT.set.drawExtra`, `set.counterMultiplier:"SPELLS_CAST_THIS_TURN"` with `set.counterFilter`, `CHOOSE.store:"chosenLandType"`, `SET_TYPES.chosenLandType`, `ADD_ABILITY.ofChoice:"chosenName"`, rule parameters `amountFor:"CASTER"` and `exceptTiming:"SORCERY"`, `costInstance:"printed"`, and `MEMORY controller.turnsTaken`.
5. **Missing vocabulary seen in this batch:** a predicate for cards with a second spell face of the adventure kind; the types of mana a land could produce; a mana-production replacement for lands tapped for two or more mana; an entry field `tapUnlessBehold`.

## CR-379 — Proposals from the card wording work, part B
Requested by: parser-b   Kind: additive (proposals)   Status: open
None of these is needed by the merged code.

1. **Conditional mode bounds:** `ModeSetAST.conditional` is refused outside spells. Allow it for triggered abilities, evaluated as the ability is put onto the stack, for a header whose mode bounds grow when a condition holds.
2. **`FOLLOW_MOVE`:** accept `SEARCH_LIBRARY` and `MOVE` to a graveyard as its first instruction, replacing the remembered zone contents.
3. **Becoming a copy:** an instruction that makes a permanent a copy of an object, with a duration.
4. **Outside the game:** a selector zone for the cards a player owns outside the game.
5. **Extra turns:** let `native.turn.extra_turn` name the turn it follows, so that it can come after an opponent's controlled turn in a multiplayer game.
6. **Free casts with a budget:** a permission to cast any number of copied cards with a total mana value limit.
7. **Documentation:** list the additive free-form names now read by the host: `native.choice.store {choice, store}`, spending tags `spell:colorless:subtype:<x>` and `ability:colorless:subtype:<x>`, and `HAS_DESIGNATION Harnessed` as a static condition.

## CR-380 — Effect of a power-up ability
Requested by: rules-turn (#387)   Kind: additive keyword parameter   Status: open

REQ-DSL-014, REQ-CAST-001, REQ-ING-016. `POWER_UP` can carry an optional `effect` parameter, a
non-empty list of instructions, as `EXHAUST` does. The declared `cost` must then be one mana cost.
The expansion is the activated ability with that cost and effect, activated once per game, and the
same entry-turn reduction (CR 702.193a, 702.193b) as before. `effect` and the `ability` parameter of
CR-127 exclude each other: `ability` stays the form for targets, modes, conditions and timing.

A cost-only instance remains readable and is still reported as UNSUPPORTED. Older readers reject the
new parameter.

## CR-381 — `cost` of a `CAST_PERMISSION` rule for zone `LIBRARY`
Requested by: rules-turn (#389)   Kind: additive (meaning of an existing field)   Status: open
- No schema field is added. `cost` on a `CAST_PERMISSION` whose zone is `LIBRARY`, in mode
  `ALTERNATIVE`, now means the fixed price paid instead of the mana cost.
- A price the host cannot charge is refused at registration instead of being ignored.
- Reason: issue #389. Compatibility: definitions without `cost` behave as before.

## CR-382 — The round of opening hands in the match checkpoint
Requested by: session-tools (#452)   Kind: additive (a tagged part, written only while it is set)   Status: open
**Change:** the transactional digest ends with the tag `opening-round` and the opening cursor while the
players decide about their opening hands, also in a restarted game.
**Why:** two matches in which the first player kept or takes another hand had equal checkpoints and
different futures (REQ-NFR-006, REQ-CORE-006).
**Consumers affected:** trusted replay verification. Match checkpoints taken **during the opening
round** change, and so do the keys of forks made then; all others stay. Nearly every match has an opening
round, so a replay log recorded before this change **that has a `matchHashesV1` stream no longer
loads** (it diverges at the first question): record it again, as after CR-098. Logs without that
stream, the state hashes, views and the save format are unaffected. The golden corpus is made anew on
every run, so no committed hash changes.

## CR-383 — Shortcuts that end with the turn
Requested by: session-tools (the client work)   Kind: additive on the wire; a source change for Rust users   Status: open
**Change:**
- New `ShortcutUntil` (`END_OF_TURN`), non-exhaustive, and `IRulesEngine::propose_shortcut_until` with
  a default that refuses.
- `proposeShortcut` of the bindings takes an optional `until` in the proposal.
- The `SHORTCUT_RESPONSE` payload has an optional `until`. The save and the replay action have it too.
  All three leave it out when it isn't set, and text without it reads as before.
- The canonical encodings of the payload and of an open negotiation have a tagged part only when set.
- Rust: `ChoicePayload::ShortcutResponse` and `ReplayAction::ProposeShortcut` have the new field
  `until: Option<ShortcutUntil>`. Struct patterns need it or `..`.
**Why:** a client can't offer "pass until the end of the turn" safely with a plain sequence of passes,
which can run into the next turn (REQ-LOOP-001, REQ-API-002).
**Consumers affected:** clients may send and show `until`. An older engine can't read a save or log that
has it. Existing saves, logs and hashes stay valid.

## CR-384 — Die, coin and vote events
Requested by: engine-a   Kind: additive   Status: open
REQ-NET-004, REQ-CORE-004. CR 705, 706, 701.38. Additive. The SRS 15.4 stream gains
`DieRolledEvent{playerId, sides, natural, result}`, `CoinFlippedEvent{playerId, heads, won}` and
`VoteCastEvent{playerId, targetId, label}`. `won` is `null` for a flip that nobody wins or loses.
A vote has `targetId` (a player or an object) or `label` (a word; `yes` or `no`). Both are `null`
when the vote is secret from the viewer, and `targetId` also when the object is not visible.

## CR-385 — Cards from outside the game
Requested by: engine-a   Kind: additive   Status: open
REQ-ZONE-001, REQ-DSL-015, REQ-CORE-004. CR 400.11a, 601.2, 608.2d, 608.2g. Additive. Native ids
`native.outside.take@1` (`filter`, `count`, `exactly`, `mandatory`, `to`, `reveal`, `also`,
`differentNames`, `opponentChooses`, `restToLibrary`), `native.outside.cast@1` (`filter`) and
`native.outside.permit@1`. New `SpecialAction` kind `PLAY_FROM_OUTSIDE`: its object is the handle of
the permission, not a card. The card is asked for with `CHOOSE_OPTION_OR_VALUE` (option types
`Outside` and `Way`).

## CR-386 — Extra turns
Requested by: engine-a   Kind: additive   Status: open
REQ-TURN-003, REQ-DSL-014, REQ-DSL-015. CR 500.7, 614.10, 724.1, 701.23. Additive.
`native.turn.extra_turn@1` accepts `then`, `without` and `afterNextTurn`;
`native.turn.control_player@1` accepts a player selector (resolved to an id before it is recorded).
Rules: `SKIP` with `turn: "EXTRA"` and `players`; `PROHIBITION` with `action: "SEARCH_LIBRARY"` and
`players`. Conditions: `MEMORY` `turn.extra` and `controller.begunExtraTurn` (0 or 1).

## CR-387 — Melding exiled cards and a second loyalty activation
Requested by: engine-a   Kind: additive   Status: open
- New native `native.action.meld@1` params `{objects}`: MELD, entering tapped and attacking.
- New action value `LOYALTY_TWICE` of the rule `TIMING_PERMISSION` (params `objects`, `players`).
- Imported MELD definitions: the card that melds the pair now has a second face `MELD_RESULT` (ability ids `f1…`). Definition hashes of these cards change.
- `MELD` of cards outside the battlefield emits one ENTERS event instead of two.

## CR-388 — Actions before the game from an opening hand
Requested by: engine-a   Kind: additive   Status: open
- `BEGIN_ON_BATTLEFIELD` accepts params `counter` (kind), `exileFromHand` (bool), `notStarting` (bool).
- `REVEAL_FROM_OPENING_HAND` accepts `perOpponent: true` with a `delayed` trigger on `CAST` whose subject is `EACH_OPPONENT`.

## CR-389 — DSL additions for damage rules, entry choices, random trials, targets and copies (DSL JSON)
Requested by: engine-b   Kind: additive   Status: open

- `ReplacementOp` `CHANGE_AMOUNT{add: ValueExpression}`: adds a value, read as the event would happen, to the amount (damage).
- `RuleKind` `DAMAGE_RULE` (only inside `CREATE_CONTINUOUS_EFFECT`): `{ability: REPLACEMENT on DAMAGE_DEALT, uses?: 1, pool?: ValueExpression}`; `uses` and `pool` exclude each other. Refused on a printed STATIC ability.
- `replaceWith` of a damage ability: `[INSTEAD{instructions}]`, `[PREVENT{amount?}, INSTEAD{instructions}]`; the instructions read `{"MEMORY":"event.amount"}`, `$damageSource`, `$damageRecipient`.
- `MODIFY_EVENT.set.healEarlier: true` on `DAMAGE_DEALT`; `MODIFY_EVENT.set.recipient` also takes a `SAME_AS` predicate.
- Filters of `DAMAGE_DEALT`: `leaveHalf: "UP" | "DOWN"`, `ofChoice: "chosenType"`.
- `MODIFY_EVENT.set.lookAtHand: "AN_OPPONENT"` on `ENTERS` of the source itself.
- `ChoiceKind` `CARD_TYPE`; `CREATURE_TYPE` and `CARD_TYPE` take a closed list `candidates: {"ENUM": [...]}` as a permanent enters and in `CHOOSE_FROM`.
- `{"textToken": "chosenType" | "chosenColor" | "chosenName"}`: the word that the source of the ability keeps (CR 607.2d); an empty word if it has none.
- Public view: a kept choice can have the kind `CARD_TYPE`; `ChoiceValue::CardType` has the canonical tag 7.

### RANDOM_TRIAL: several dice or coins

New optional members: `count` (value), `untilLoss` (true, coins), `uncalled` (true, coins), `keep` (`HIGHEST`, `LOWEST`, `CHOSEN`; needs `count`, dice only). The body runs once after all throws. Memory keys it may read: `trial.result`, `trial.other` (the die not chosen), `trial.total`, `trial.distinct`, `trial.highest`, `trial.even`, `trial.odd`, `trial.wins`, `trial.losses`, `trial.heads`, `trial.tails`. Absent members keep the earlier meaning and the earlier wire form.

### REPLACEMENT on ROLLED_DIE

`MODIFY_EVENT{set:{"extraDice":n}}` (1 to 16) as the only operation, affected player as usual: the player rolls n more dice in each roll instruction and ignores the n lowest.

### Targets, copies of cards

- `TargetGroup` `DIFFERENT_CONTROLLERS`: no two chosen targets have the same controller (a distinct group, like `DIFFERENT_MANA_VALUES`).
- `native.copy.cast_copy_of_card@1`: optional `offer` (`ONE`, `ANY`) and `maxManaValue` (value; needs `offer`). With `offer`, all copies are made first and then offered together, as `CAST_FROM` offers cards. `optional` has no further effect then.
- A permanent spell that a copy of a card became now resolves to a token (CR 608.3f). Before, it stayed a card copy on the battlefield.

## CR-390 — Ids in determinized forks, once more (revises CR-371)
Requested by: engine-c (#494, #389)   Kind: behaviour; no schema change   Status: open
Change:
- `forkMatch` with `determinizeFor`: every `OBJ_n` and `CARD_n` that the player can't know differs from the match, wherever it stands: also the card ids of face-down public cards, and ids in triggers, permissions, memories and last-known information. Timestamps are renumbered. Ids that the player's view or open question shows stay.
- All keys, saves and checkpoints of determinized forks change again.
- A fork after a sandbox edit inside an unfinished action samples the game before the action.
- A library card that a rule showing the top card to everybody reveals again after an interruption has a new `OBJ_n`. The state hash of games with such a rule changes; that of other games does not.

## CR-391 — `xBound` of a target slot accepts a value
Requested by: card wording, modes (REQ-DSL-005)   Kind: additive   Status: open
Change:
- `xBound` may be `{"upTo": <ValueExpression>}` besides `"EXACT"` and `"UP_TO"`. As before, `min` must be 0 and `max` 4294967295. Existing definitions keep their meaning and encoding.
Reason: a number of targets that a sentence defines has to be known as they are chosen, without an announced X (CR 601.2c).

## CR-392 — the predicate `ATTACHED_TO`
Requested by: card wording, statics   Kind: additive   Status: open
Change:
REQ-DSL-003, REQ-ING-006. CR 301.5, 303.4. New object predicate
`{"pred":"ATTACHED_TO","to":<reference>}`: true for a permanent on the battlefield that is attached
right now to an object or player that `to` names. Existing encodings are unchanged. It is not
admitted in static abilities (`layers/statics.rs` refuses it), only where an instruction resolves.

## CR-393 — `CONTROLLER_OF` a player
Requested by: card wording, statics   Kind: additive   Status: open
Change:
REQ-DSL-003. CR 115.4. `CONTROLLER_OF` a reference that resolves to a player is that player. It
was unresolved before, so an instruction that used it did nothing. `OWNER_OF` is unchanged.

## CR-394 — `REMEMBER` keeps a measured result
Requested by: card wording, statics   Kind: additive   Status: open
Change:
REQ-DSL-009. CR 608.2h. In a `REPEAT` body, `REMEMBER{into: MEMORY, value: {MEMORY:
"resolution.action.*"}}` directly after an action reads the result of this action, like `DRAW` or
`GAIN_LIFE` in the same place. Later instructions can read the remembered number.

## CR-395 — Card database import in steps
Requested by: clients (REQ-API-002, REQ-ING-014)   Kind: additive   Status: open
Change:
- New: `beginCardDatabase(bytes)`, `configureCardDatabase({receipt?, threads?, omitAccepted?})`, `continueCardDatabase(budget)` and `cancelCardDatabase()`. The first three return `{step, done, total, steps, report, receipt}` with `step` one of `VERIFY`, `READ`, `CHECK`, `TRY`, `FINISH`, `DONE`. The JavaScript and .NET wrappers take the options in `beginCardDatabase`.
- `report` and `receipt` are null before `DONE`. With `omitAccepted`, `accepted` is empty and `acceptedCount` gives its length.
- `CardDatabaseArtifact` has the further form `Checked`, the result of a finished import. `registerCardDatabase` is unchanged.

## CR-396 — Unread lines in the support report
Requested by: clients (REQ-ING-016)   Kind: additive   Status: open
Change:
- Each `residue` entry of `getCardSupportReport` also has `line` (zero-based line of the face where the span starts) and `text` (the whole printed lines that the span touches, joined by line breaks, with the face's own name).
- The messages of `UNSUPPORTED_CARD` and `PARTIAL_CARD` in `validateDeck` name the first unread line. Codes, severities and what is allowed stay the same.

## CR-397 — Shapes that several one-of-a-kind cards share
Requested by: card definitions (REQ-DSL-015)   Kind: additive, except where stated   Status: open
Change:
- `CAST_FROM.lands` (boolean): "play" instead of "cast". A land card among the objects is offered too, as a land play of the turn (CR 305.2, 701.18).
- `MANIFEST.player` (player): who manifests; absent, the controller of the effect.
- Step `MAIN` of a `PHASE_STEP` trigger: either main phase, for "your next main phase".
- `MANA_RULE` `{action: "MULTIPLY_OUTPUT", objects, factor}` (2 to 16): a matching permanent tapped for mana produces that many times as much.
- `SBA_RULE` `{rule: "PROTECTION", player}`: nothing of any quality can enchant that player. `SBA_RULE` `{rule: "NO_LEGEND_RULE", objects}`: the legend rule doesn't apply to these permanents.
- REPLACEMENT on `LIFE_LOST` with `MODIFY_EVENT` `multiply`, `add` or `amount`. It applies to life lost through damage too; an event of lost life then states the changed amount.
- REPLACEMENT on `TOKEN_CREATED`: the filter `templateSubtype: true` with `replaceToken: true` matches a token that has one of the subtypes that the replacement creates. `INSTEAD` may then create several kinds, one of each.
- REPLACEMENT on `COUNTERS_PUT`: the filter `effect: true` leaves out counters put as a cost, by combat damage and by turn-based actions (CR 614.16).
- Triggers on `ACTIVATED`: `matchProducedType` works without `tappedForMana` (every mana ability of the subjects) and with a single product. New filter `onlyChosenColor`: only the option of the color chosen for the source. Such a trigger can also be a delayed one for a turn.
- `native.mana.add@1`: the same `spellBenefit` may stand on each of the five modes of "any color in your leader's color identity"; new spell tag `spell:creature-like-leader`. `colorAmong` may select cards in exile.
- MEMORY keys `controller.leaderColors` and `controller.leaderColor.W` (`U`, `B`, `R`, `G`).
- `{0}` as the whole cost of a mana ability is payable. A mana ability whose only cost is mana is never activated by automatic payment.
Behaviour of existing definitions that changes: `COUNTERS_PUT`, `LIFE_GAINED` and `LIFE_LOST` replacements whose affected player is `EACH_OPPONENT` now apply. They matched nobody before.

## CR-398 — Readings of unread lines
Requested by: clients (REQ-ING-007)   Kind: additive   Status: open
Change:
- `fineprint-ingest build --readings <file.json>`. The format of the database is unchanged; the definitions in it can't be told from parsed ones. See `docs/DEVELOPMENT.md` for the file.
- The parser reads a later line of an instant or sorcery together with the line before it where the later line names what the earlier one targets.

## CR-399 — `FOLLOW_MOVE` for every destination
Requested by: parser (REQ-DSL-010, REQ-ING-005)   Kind: additive   Status: open
Change:
- The first instruction of `FOLLOW_MOVE` may be a face-up `MOVE` to any zone. It may also be a `CHOOSE_FROM`, a `MAY` or an `IF` without `else` whose only instruction is such a movement. Before, only a public movement without anything around it was accepted.
- `resolution.movedCount` can be read in every body and counts tokens and cards in hidden zones too. `bind` still names only cards that can be seen. `before`, `controllerBind` and `previousBind` need a departure from the battlefield, as before.

## CR-400 — Shapes that skipped card lines share
Requested by: parser (REQ-ING-007, REQ-DSL-003, REQ-DSL-010, REQ-DSL-014)   Kind: additive   Status: open
Change:
- **Copies and reflexive triggers:**
  - `native.permanent.become_copy` takes optional `except` and `keepThisAbility`.
  - REFLEXIVE_TRIGGER captures every named binding and `resolution.*` number that it uses; no new member.
  - `except.addColors` in CREATE_COPY_TOKEN, COPY_ENTRY and become_copy.
  - New optional member `except` of COPY_SPELL_OR_ABILITY.
  - `except.attachedTo` in CREATE_COPY_TOKEN.
  - GRANT_CAST_TRIGGER accepts four more keywords, `params`, `castOrigin: NOT_HAND` and `castOrdinal`; the DEMONSTRATE macro lets the chosen opponent make the second copy.
  - `spellBenefit` verb `copy`, color and instant-or-sorcery qualities, joined with `+`.
- **What happened this turn:**
  - Added predicate PUT_INTO_ZONE_THIS_TURN (`from`|`notFrom`, `cause`).
  - Added history ZONE_CHANGES_THIS_TURN (`from`, `to`, `where`).
  - Added history DAMAGE_THIS_TURN; added role DEALT_TO_CREATURE; player subjects for received damage.
  - Added DEAL_DAMAGE `excessTo`, memory keys resolution.excessDamage[.creature], DAMAGE_DEALT filter and bind `excess`; event outcome ExcessDamage (canonical tag 5) replaces Applied for such damage.
  - Added predicate BLOCK_PAIR_THIS_TURN (`role`, `with`).
  - Added predicate CAST_FROM_ZONE (`zone`, `player`).
  - `counterFilter` with CREATURES_DIED; multiplier VALUE with `counterValue`.
- **Values, attachments, forms:**
  - SET_BASE_POWER and SET_BASE_TOUGHNESS accept a value expression in `value`.
  - New reference AFFECTED, valid only in the numbers of MODIFY_PT and SET_BASE_PT; new layer modification PtByObject (canonical tag 24).
  - ATTACHED_TO.to accepts an object selector; new predicate HAS_ATTACHED{selector}.
  - New ZONE_RULE action REMEMBER_AT_CAST{key,value}; new memory keys cast.fact.*.
  - New memory keys cost.object.tapped.*, cost.object.discarded.type.* and cost.object.<verb>.colorCount.
  - REGENERATE gains the optional member `then`; REGENERATE is allowed in INSTEAD of a DESTROYED replacement.
  - New replacement operation ENTER_AS{forms:[{id,except?,grants?}]}.
- **Exile links, permissions, replacements:**
  - SEARCH_LIBRARY gets the optional `linkId`; `linkIds` of an additional cost links the exiled cards to the permanent.
  - Ingest links all abilities of a face that exile to one "exiled with" link.
  - PLAY_PERMISSION_GRANT gets the optional `limit`; a permission with `objects` reaches any owner's cards in exile.
  - New memory keys `cost.object.revealed.{power,toughness,manaValue}`.
  - New object attribute ZONE_POSITION.
  - New DIES filter `notSacrificed`.
  - `onlyMode` MUTATE, mandatory COLLECT_EVIDENCE, ENCORE and graveyard activated abilities granted to graveyard cards, PROHIBITION parameter `castOnlyFrom`.
  - DRAW_RULE gets `ability` and `uses`, like DAMAGE_RULE.
  - New LIFE_RULE action DAMAGE_LEAVES_ONE.
  - A ZONE_CHANGE replacement may be MODIFY_EVENT `to` followed by INSTEAD; new variables `$replacedObject`, `$replacedBefore`.
  - New ZONE_RULE action DIES_TO_EXILE.
  - REPLACEMENT on PLAYER_LOST with INSTEAD is read.
  - TARGETING_RULE effect IGNORE_SHROUD; `target_player` takes a player selector; `objects` works in resolved effects.
  - `multiply` of LIFE_GAINED takes -1.
- **Costs, mana, restrictions:**
  - MANA_SPENT_TO_CAST has an optional `source`; entry counters have `counterManaSource`.
  - UNLESS has `manaCostOf`; costX takes PAY_ENERGY X.
  - New cost PLAYERS_GAIN_LIFE.
  - `activationOrdinal`, and `optional` COST_SET for activations.
  - Amount values and a tail in triggered mana abilities.
  - Two spending tags.
  - Player attr UNSPENT_MANA.
  - Chosen words are fixed when the effect is applied.
  - PROHIBITION `causes`.
  - `attachments` is read for players too.
  - `ifTargetMatches` on TIMING_PERMISSION.
  - `duringCombat` works for ACTIVATE.
  - `perAttacker` with `blockers`, obeyed once.
  - Param `exceptSpells`.
  - GrantKeyword takes fear.
  - BITE reads every source.
  - `splitCount`, `remainderTapped`, remainderZone BATTLEFIELD.
  - ADD_TYPES chosenSubtype off the battlefield.
  - Choice kind COUNTER_KIND and chosen counter kinds.
  - `sameAmount` on PRODUCE_INSTEAD.
- **Targets, grants, votes:**
  - Target slots have an optional `chooser`.
  - `nextCast` on GRANT_SPELL_METHOD and GRANT_CAST_TRIGGER.
  - Static modification GAIN_ACTIVATIONS.
  - BECAME_TARGET has a player as its subject too.
  - Memory link `cast.convokers`.
  - Target group SAME_CONTROLLER, xBound `exact`, spending tag ability:of-chosen-type.
  - `xBound` and `random` on mode sets.
  - VOTE has `voterBind`, a player predicate as candidates, and the keys above.
- **Events and counts:**
  - AFFECTED is allowed in the value of POWER and TOUGHNESS tests.
  - UNATTACHED has the field `host`.
  - Event PLOTTED, native.action.plot v1.
  - Token modifier `blocking`.
  - Reserved binding `$costSacrificed`.
  - COPY_COUNTERS has `each`.
  - `abilities` takes "ONLY" and a filter.
  - Event CLASHED with `won`.
  - Static conditions may filter SPELLS_CAST_THIS_TURN.
  - ZONE_RULE ENTER_TAPPED; computed `count` of ADDITIONAL_LAND_PLAY in effects.
  - DISTINCT attr CREATURE_TYPE.
- **Searches, suspend, payments:**
  - SEARCH_LIBRARY has `attachedTo`, `entryCounters`, `faceDown`; MOVE `attachedTo` takes a player.
  - SUSPEND has `countersOnly`.
  - SHARES has `withAny`.
  - UNLESS takes one PAY_ONE_OF.
  - Linked exile counts take a quality.
  - PLAY_PERMISSION_GRANT has `untilNextGrant` and `entersTapped`; CAST_PERMISSION has `entersTapped`.
  - CAST_FROM has `caster`.
  - New cost EXILE_TO_GRAVEYARD (28 costs).
- **Follow-ups:**
  - Native.permanent.become_copy reads last known information.
  - TextToken chosenColor, chosenType and chosenName work in static power and toughness values.
  - ZONE_CHANGES_THIS_TURN has `as`.
  - COPY_COUNTERS has `orRemove`.
  - CAST_PERMISSION has `oncePerTurn`.
  - PRODUCE_INSTEAD has mana CHOSEN and `onlyColored`; the order of several rules is a choice.
  - PLAY_LAND prohibitions read `objects`.
Behaviour of existing definitions that changes:
- `BITE` uses every object that its source selector picks; before, it used the first one.
- Damage to a permanent beyond what is lethal is recorded as `ExcessDamage` (canonical tag 5).
- A trigger on casting the object itself functions on the stack without `functionsIn`.
- A `PLAY_PERMISSION` or `CAST_PERMISSION` with `objects` reaches face-up cards of any owner in exile.
- A `TARGETING_RULE` with an unknown `effect`, and a `PLAY_LAND` prohibition whose `objects` name no zone that lands are played from, are refused.

## CR-401 — More shapes that single card lines need
Requested by: parser (REQ-ING-007, REQ-DSL-003, REQ-DSL-010, REQ-DSL-014)   Kind: additive   Status: open
Change:
- **Targets, copies, faces:**
  - Target slots of triggered abilities have `random`.
  - DISTINCT has `largest`.
  - COPY_SPELL_OR_ABILITY has `forEachTarget`.
  - Binding `$costExiled`.
  - COPY_ENTRY has `conditional`.
  - DIFFERENT can be chained.
  - Designation ACTIVATED_ABILITY.
  - MODIFY_EVENT controller CHOSEN_OPPONENT.
  - Static abilities read TRANSFORMED.
  - PerOpponent works for graveyards.
  - AFFECTED names the player that a COMPARE tests.
  - `faceDownAs` in MOVE and TURN_FACE_DOWN.
  - MOVE.attacking takes a player.
- **What happened before:**
  - Predicate CREWED_THIS_TURN.
  - RESOLVED has filter firstThisTurn.
  - Designation attackedLastTurn; DAMAGE_THIS_TURN has `turns`.
  - Predicate ATTACKED_LAST_TURN.
  - Predicate and history COUNTERS_PUT_THIS_TURN; COUNTERS_PUT has filter firstThisTurn.
  - DIES filter damagedBySourceThisTurn takes ATTACHED.
  - Predicate CONTROLLED_SINCE_TURN_BEGAN.
  - Memory key controller.landsPlayed.
  - Event VOTED.
  - History SCRIED_OR_SURVEILLED_THIS_TURN.
  - Event CONNIVED.
  - SCRY and SURVEIL have field amount.
  - COUNTER_SPELL has `rememberSources`.
  - Event matchers have `orKinds`.
  - Reference DESIGNATED_PLAYER.
  - Memory key source.mutations.
  - TAPPED has fields byPlayer and declaringAttack.
  - Designation GOADED.
  - PLAYER_LOST is published and has a player subject.
  - Designations dealtDamage, dealtCombatDamage.
  - BECAME_TARGET has filter firstThisTurn.
  - Both histories have `per`.
- **Costs, mana and permissions:**
  - New predicate HAS_ADVENTURE.
  - SpendOnly has five more tags.
  - MEMORY key game.playerCounters.
  - MEMORY key cost.object.countersRemoved.
  - Keys cost.object.sacrificed.color.*; `type.*` also has supertypes.
  - MEMORY key ability.activationThisTurn.<abilityId>.
  - Mana abilities take delayed triggers, and a color change in a mode.
  - SpellBenefit has creature_counter.
  - COST_REDUCTION has costKeyword.
  - PROHIBITION has xMin, xMax, xOnly.
  - ACTIVATED has the filter tapInCost.
  - A library permission can cost life equal to the mana value.
  - AlsoAs has CAST_PAYING_LIFE and PLAY_PAYING_LIFE.
  - AlsoAs has CAST_AS_ADVENTURE.
  - DELVE takes linkIds.
  - Resolved CAST_PERMISSION has limit 1.
  - ESCAPE has costFromMana.
  - TIMING_PERMISSION has nextCast.
  - OncePerTurn also for the zone LIBRARY.
  - GenericAmount can read $castSpell and LINKED.
  - Exile permissions have faceDown.
- **Movements, bans and replacements:**
  - FOLLOW_MOVE accepts COUNTER_SPELL and SEARCH_LIBRARY as its movement.
  - THAT_PLAYER is the drawing player in the INSTEAD of a DRAWN replacement.
  - REPLACEMENT on EXPLORE with INSTEAD.
  - Filter amountAtLeast on DAMAGE_DEALT.
  - ZONE_RULE actions ENTER_WITH_COUNTERS, GRAVEYARD_TO_EXILE and COUNTERS_PUT.
  - Filter discardCause on ZONE_CHANGE from HAND.
  - `kind` of REMOVE_COUNTERS and MOVE_COUNTERS can be a chosen kind.
  - INSTEAD in a replacement of the own ENTERS, multipliers entry.moved and entry.removed.
  - `set` and `delta` of MAX_HAND_SIZE take a value.
  - MaxSpellsPerTurn counts only the spells of `objects`.
  - PROHIBITION actions UNTAP, PHASE_IN and PHASE_OUT; SACRIFICE without causes.
  - Native.combat.reselect_attack v1.
  - ActivationKeyword in a PROHIBITION of ACTIVATE.
  - Duration UNTIL_END_OF_NEXT_TURN_OF.
  - PREVENT has `divided`.
  - REPLACEMENT on the own TURNED_FACE_UP with counters.
- **Characteristics and durations:**
  - Static ADD_KEYWORD works for RETRACE, JUMP_START, DREDGE, MIRACLE, for REBOUND, LIFELINK and DEATHTOUCH on the stack, and for PROWL and its kin beyond the hand.
  - Predicates and attributes BASE_POWER and BASE_TOUGHNESS.
  - Predicate NO_ABILITIES.
  - SET_TYPES creatureTypes [].
  - ADD_TYPES subtypes and cardTypes in one zone off the battlefield.
  - DISTINCT attr COUNTER_KIND.
  - PROHIBITION ACTIVATE activationKeyword.
  - FOR_AS_LONG_AS has to name its object.
  - SET_DESIGNATION prepared takes any object reference or selector.
  - Native.turn.extra_step afterPhase.
  - Memory key action.sticker.uniqueVowels.
Behaviour of existing definitions that changes:
- `FOR_EACH` runs for every player that its reference names, with any `bind`; before, a targeted player was passed over without an error.
- `AGGREGATE` over a reference reads an object that has left as it last was, as `ATTR` does.
- RETRACE offers its additional cost in play. Keywords given to a spell count for its damage.
- With several targets, each announced share of a divided effect goes to its own target only.
- A filter on an event that cannot have it is refused; before, it silently never held.

## CR-402 — Choices, blocks of lines and more single shapes
Requested by: parser (REQ-ING-007, REQ-DSL-003, REQ-DSL-010, REQ-DSL-014)   Kind: additive   Status: open
Change:
- **Choices as something enters, transforms or is turned over:**
  - CHOOSE kind PLAYER with store chosenPlayer; REMEMBERED chosenPlayer/chosenPlayer2 in static abilities and replacement subjects.
  - CHOOSE kind NUMBER with store chosenNumber; what follows a CHOOSE in the same ability reads it.
  - CHOOSE kind MODE with store chosenWord; TEXT_TOKEN_MATCH of chosen words in static conditions.
  - Memory value OBJECT (canonical tag 8, view kind "OBJECT").
  - CHOOSE with min=max=2 for COLOR and CREATURE_TYPE; chooser EACH_OPPONENT.
  - CHOOSE CARD_NAME among objects of named zones.
  - native.choice.reveal {store}.
  - native.choice.store for PLAYER, NUMBER, MODE, OBJECTS, two colors.
  - REPLACEMENT of TRANSFORMED, CONVERTED, ATTACHED for SELF.
- **Lines and links (reader):**
  - Bullets and result rows are part of the line above them.
  - Optional `covers` in the readings file.
  - modes.differentTargets.
  - Replacements can carry linkIds.
  - LINKED exile selectors in static values.
  - ZONE_RULE LOOK_AT_EXILED.
  - oncePerTurn EACH without onlyMode for EXILE.
  - rememberAppend in CREATE_TOKEN modifiers.
- **Costs, mana and permissions:**
  - UNLESS has costTimes, and cumulative upkeep costs its price per age counter.
  - Cost UNTAP_OBJECTS.
  - castFrom lists; costKeyword for more keywords.
  - COST_REDUCTION and COST_INCREASE have perTarget.
  - Cost changes have times.
  - MANA_RULE LOST_BECOMES.
  - CAST_PERMISSION has entryCounters and spendAs.
  - PROHIBITION causes COSTS.
  - PROHIBITION COPY.
  - cast_copy_of_card has altCost.
  - Costs read $castSpell.
  - onlyIf and controller.attackedWith.
  - SPEND_AS has sources.
  - costFromMana for given keywords.
  - costPaid.kicker for every reader.
  - XMin for mana abilities.
- **Combat, turns and events:**
  - Restrictions onlyAlone, minOthers, alongside.
  - onlyNearestOpponent; native.choice.store of a direction, also in activated abilities.
  - onlyAttackers, player, exceptAttackers.
  - MEMORY keys turn.firstUpkeep, turn.firstEnd, controller.ringTempts, controller.venuesVisitedThisTurn.
  - activationTiming values.
  - Target slot onlyAsChosen.
  - Event kinds EVIDENCE_COLLECTED, FORAGED, TRAINED, FOUGHT.
  - duringStep, duringUntapStep, $eventSubject.
  - CONTROL_CHANGED of SELF, filter gained.
  - SPECIAL_ACTION_TAKEN kinds.
  - CREWED_THIS_TURN counts creatures that have left, except with zones BATTLEFIELD.
  - PHASE_OUT until, tapOnPhaseIn.
  - REMOVE_FROM_COMBAT unblocks; BECOME_BLOCKED by.
  - ZONE_RULE EXTRA_VOTE.
  - native.action.claim_prize, PRIZE_CLAIMED, visited.
- **Characteristics and players:**
  - Predicate IS_DOUBLE_FACED.
  - Predicate HAS_ABILITY kind.
  - Predicate COULD_BE_TARGET_OF.
  - CARD_NAME candidates take a combination of card types and supertypes.
  - CHOOSE_FROM PLAYER candidates SELECTOR.
  - PROHIBITION players takes a predicate; objects can name AFFECTED.
  - Static selectors read the enchanted player.
  - Colors and MODIFY_PT in one zone off the battlefield; ADD_COLORS chosenColor.
  - BASE_POWER and BASE_TOUGHNESS in the counts of layer 7c.
  - Designation REVEALED_TOP.
  - Static conditions read turn.controllerEnd and its kin.
  - More conditions for effects of layers 4 and 5.
  - Inline tokens chosenColor, chosenSubtype.
  - MODIFY_EVENT basePower, baseToughness; tally entry.lifePaid.
  - Static abilities give entry replacements.
  - MIRACLE costFromMana, reduce.
- **Objects, tokens and copies:**
  - Inline tokens take `manaCost`.
  - `except.power` and `toughness` of CREATE_COPY_TOKEN are values.
  - CONNIVE takes `n`.
  - SET_NAME.
  - SET_TYPES takes `landTypes: []`.
  - Filter `card` of EXPLORE.
  - AMASS takes `rememberAs`.
  - CREATE_EMBLEM takes ACTIVATED abilities.
  - `previous: SAME_CONTROLLER`.
  - TURN_FACE_UP reaches exile.
  - ZONE_RULE EXILE_AS_RESOLVES.
  - COPY_SPELL_OR_ABILITY takes `grants`.
  - native.action.foretell.
  - MOVE takes `enterAs`.
  - `shuffled` and `tapped` of MANIFEST and CLOAK.
  - ADD_ABILITY works in exile.
  - GAIN_ACTIVATIONS reads exile and takes `oncePerTurn`.
  - FOR_EACH takes `includeGone`.
  - GRANT_CAST_TRIGGER for SELF.
- **Digital instructions:**
  - Intensity without a printed value starts at 0.
  - CREATE_DELAYED_TRIGGER boon, uses, player, interveningIf, notThisTurn; MEMORY controller.boons.
  - MEMORY intensity in static abilities; INTENSIFY amount.
  - native.digital CONJURE_RANDOM; player, entryCounters, count, filter.
  - PERPETUAL and thenEdit take types, colors, mana cost, base toughness, this ability and keywords with parameters.
  - FOLLOW_MOVE bindHidden and digital actions; CHOOSE_MODE hidden.
  - Designations STARTING_DECK and MARKED_DAMAGE; MEMORY controller.spellsCastNotFromStartingDeck.
  - DAMAGE_RULE action KEEP_DAMAGE.
  - ALT_COST_GRANT costFromManaValue.
  - oncePer LAST_COMBAT.
  - Target group DIFFERENT_NAMES.
  - SHARES mostCommon; CREATURE_TYPE choice with a SELECTOR.
  - MOVE to ANTE.
Behaviour of existing definitions that changes:
- Bullets and result rows are part of the line above them, so the numbers of later lines on the face shift. A written reading keeps its old number, except one for a header or a bullet alone.
- "You may do A and B" isn't read with B outside the offer any more, and "it" after "manifest dread" isn't read as the wrong object.
- CUMULATIVE_UPKEEP asks its price once per age counter in one payment.
- CONTROL_CHANGED of SELF belongs to the former controller; the filter `gained` gives it to the new one.
- The conditions of activated abilities with the timings BEFORE_ATTACKERS and its kin close after the first combat phase of the turn.
Corrections of these shapes:
- GAIN_ACTIVATIONS from exile, EXILE_AS_RESOLVES, PLAYER candidates of a SELECTOR, and AFFECTED in the MANA_VALUE `value` of a PROHIBITION of CAST can be registered.
- `costFromMana` fills in one cost or a list, as the keyword takes it. MIRACLE takes `reduce` or `reduceGeneric`, not both.
- FOLLOW_MOVE takes a face-down MOVE, only with `bindHidden`.
- `previous` OWNED_BY, CONTROLLED_BY and SAME_CONTROLLER allow `xBound` EXACT.
- SET_NAME in a static ability takes a condition that is settled before layer 4. `intensity` is one of those for the layers 3 to 5.
- `gainThisAbility` and `loseThisAbility` mean the ability that resolves, also under a spell cast meanwhile.
- CREATE_DELAYED_TRIGGER: `uses` stands in place of `oneShot`; both together are refused. An empty `cost` of ALT_COST_GRANT is valid only with `costFromManaValue`. `entryCounters` is also valid on ZONE_RULE EXILE_AS_RESOLVES.

## CR-403 — Single shapes for the remaining lines
Requested by: parser (REQ-ING-007, REQ-DSL-003, REQ-DSL-010, REQ-DSL-014)   Kind: additive   Status: open
Change:
- **Costs and mana, first part:**
  - HAS_ABILITY kind TAP_COST; predicate COULD_PRODUCE.
  - castFrom member ANY_GRAVEYARD.
  - exceptManaAbilities of GAIN_ACTIVATIONS and REMOVE_ALL_ABILITIES (new layer modification, canonical tag 26).
  - costKeyword FORETELL in COST_REDUCTION; TIMING_PERMISSION action FORETELL.
  - EXILE_FROM_ZONE with OWNED_BY ALL_PLAYERS takes cards of every graveyard.
  - TIMING_PERMISSION xMax.
  - HISTORY SEARCHED_LIBRARY_THIS_TURN.
  - native.mana.lose version 1; UNSPENT_MANA in static conditions.
  - MANA_SYMBOLS color name in braces.
  - castOrdinal beside ifAdditional KICKER counts kicked spells.
  - PROHIBITION manaOnlyFrom and manaOnlyColor.
  - binding $costTapped; cost.object.beheld.*.
  - CAST_PERMISSION additionalCost; canonical state gains the price of the permission in use.
  - ifTargetMatches tests players when it names IS_PLAYER.
  - BLIGHT player.
- **Costs, mana and permissions, second part:**
  - LOSE_LIFE, rad and experience counters and an untargeted REFLEXIVE_TRIGGER may follow the output of a mana ability.
  - memory keys cost.object.sacrificed.totalPower, totalToughness, totalManaValue, count.
  - memory keys cost.object.<verb>.designation.modified and .suspected.
  - SPEND_AS takes `mana`; SpendAs has COLORLESS_AS_ANY_COLOR.
  - MANA_RULE action NO_MANA.
  - costKeyword MORPH, FORETELL, TURN_FACE_UP; COST_INCREASE for UNLOCK and PLOT; `firstEachTurn`.
  - LIFE_LOST filter `paid`.
  - CAST_PERMISSION member `gains`.
  - PUT_COUNTERS cost on CONTROLLER.
  - UNLESS `reduceGeneric`; `costX` beside other mana.
  - `color` of MANA_SYMBOLS is optional.
  - designation FORETOLD.
  - onlyMode BESTOW.
  - perTarget with PAY_LIFE.
  - costFromMana for BEAM_ME_UP.
- **Numbers, predicates and static conditions:**
  - COUNT over players: A COUNT of players is a number of its own; it never lists objects.
  - MEMORY affected.startingLife: The starting life of the tested player.
  - MEMORY game.playersLost: One more number of the match.
  - MEMORY controller.unlockedDoors: One more number of the match.
  - MEMORY controller.diceRolledThisTurn: One more number of the match.
  - MEMORY controller.energyLostThisTurn: One more number of the match.
  - MEMORY opponent.minCreatures: One more number of the match.
  - Predicate TARGETS with matches: A spell is known by a target.
  - Timing NOT_DURING_COMBAT: Any player's turn, outside the combat phase.
  - REMOVE_ALL_ABILITIES with exceptManaAbilities: Mana abilities stay; canonical tag 26, old encodings unchanged.
  - Designations NAMELESS and TURNED_FACE_UP_THIS_TURN: Read from the names and from the turn's events.
  - AFFECTED inside a counted selector: The number is worked out for each object.
  - Power of cards in graveyards in static sizes: POWER and TOUGHNESS alone.
  - Layer 4 condition that counts by name: Names and controllers are settled before layer 4.
  - SET_CONTROLLER to the monarch: Only DESIGNATED_PLAYER is taken.
  - PROHIBITION BECOME_MONARCH: The designation stays where it is.
  - EVASION blockedByAll: A minimum of all creatures of the defending player.
  - NINJUTSU given to cards in hand: The zone in which the ability works.
  - Static conditions on counters put this turn: Counts objects that have left, too.
  - Static conditions on cards in exile: No layer changes those cards.
  - Turn and attack in static numbers: Factors for MATH MUL.
- **Turn history, early conditions and attack rules:**
  - Predicate ATTACKED_THIS_TURN with defender; attacks are recorded per declaration, only if a card asks.
  - Predicate COULD_BE_ENCHANTED_BY.
  - Bonuses by the attachments of the affected creature and by the bushido of each object.
  - MEMORY game.minLibrary in static conditions.
  - MEMORY controller.attackedWith.<Type> and controller.attackedWithLeader in static conditions.
  - MEMORY turn.blockersDeclared counts the declare blockers steps of the turn.
  - ROLLED_DIE filter turnOrdinal counts every die of that player this turn, only if a card asks.
  - HAS_DESIGNATION foughtThisTurn and loyaltyActivatedThisTurn.
  - Counts of cards in exile in static conditions and sizes.
  - Conditions of effects in layers 3 to 5 that count cards in graveyards or permanents; read from the board without the effect first, so an effect never holds itself up.
  - GAIN_ACTIVATIONS onlyLoyalty.
  - SET_TYPES chosenSubtype in layer 4, one zone for each effect.
  - ATTACK_REQUIREMENT ifAttacking.
  - Duration UNTIL_END_OF_NEXT_TURN_OF with fromTurnStart for attack rules; block rules stay refused.
  - CHANGE_TARGETS newTarget; with no allowed new target the old one stays.
  - CHOOSE_FROM COUNTER_KIND reads the counters of a player, too.
  - HISTORY CARDS_DISCARDED_THIS_TURN of a targeted player.
  - DAMAGE_RULE AS_WITHER for all sources.
  - ATTACK_REQUIREMENT and BLOCK_REQUIREMENT declaredBy; costs are still paid by the player whose creatures they are.
- **Events, replacements and compared targets:**
  - `previous` takes an object: power, toughness, manaValue, shares, attachedTo, sameController, different (canonical tag 7).
  - TAPPED has filter firstThisTurn.
  - event kinds EVOLVED, DISCOVERED, MANIFESTED_DREAD.
  - COUNTERED has field byPlayer.
  - CONTROL_CHANGED has field formerController.
  - ACTIVATED sets field keyword for all keywords with an activated ability.
  - REPLACEMENT reads PROLIFERATED, CONNIVED and SCRY.
  - REPLACEMENT reads MILLED (add) and FLIPPED_COIN (extraCoins).
  - these five memory keys.
- **Movements, counters, copies and links:**
  - optional `override` in the readings file.
  - conjure instructions no longer need digital_only.
  - ZONE_RULE KEEP_COUNTERS.
  - SBA_RULE COUNTER_LIMIT.
  - SBA_RULE NO_ZERO_LOYALTY.
  - COUNTERS "*".
  - native.counters.move.
  - MODIFY_EVENT counterKindsFrom.
  - copyFrom ATTACHED_TO.
  - COPY_ENTRY from EXILE.
  - colors in except of COPY_SPELL_OR_ABILITY.
  - linkId of EXILE_AS_RESOLVES.
  - SEARCH_LIBRARY shares.
  - native.zone.reorder_graveyard.
  - PROHIBITION COUNTER by.
- **Combat, turns and deck construction:**
  - Copy limit of a card in a deck: ZONE_RULE DECK_LIMIT.
  - ATTACK_AS_THOUGH against some targets: ATTACK_AS_THOUGH attackTarget.
  - Requirement set off by another attacker: ATTACK_REQUIREMENT ifAttacking.
  - Attack cost about each attacker: ATTACK_COST genericAmount can name AFFECTED.
  - Number of blockers in the whole combat: BLOCK_RESTRICTION maxBlockers.
  - Requirement with a number of blockers: BLOCK_REQUIREMENT minBlockers and maxBlockers.
  - Block capacity as a value: BLOCK_CAPACITY additional takes a value.
  - Skipped upkeep step: SKIP step UPKEEP.
  - Every phase of a kind in the next turn: native.turn.skip allOfNextTurn.
  - Can't be turned face up: PROHIBITION TURN_FACE_UP.
  - No longer goaded: GOAD ends.
  - Target changed to a stated object: CHANGE_TARGETS to.
  - Became the only target: BECAME_TARGET onlyTarget.
  - Numbers of the combat and the game: five memory keys.
  - It can't become night: PROHIBITION BECOME_NIGHT.
  - Goaded creatures in a block restriction: GOADED in BLOCK_RESTRICTION.
  - Base size of the tested object: AFFECTED BASE_POWER and BASE_TOUGHNESS in size tests.
  - Additional trigger for combat damage to a player: TRIGGER_RULE combat and toPlayer.
  - Permanents that entered last turn: PERMANENTS_ENTERED_THIS_TURN turns.
- **Single rules, effects and values:**
  - CRAFT parameter atLeast.
  - DAMAGE_ASSIGNMENT assignment AS_POSITIVE.
  - LIFE_RULE DAMAGE_LEAVES_ONE member floor.
  - PROHIBITION ACTIVATE member exceptKeyword.
  - PROHIBITION action SUSPECT.
  - native.game.result outcome DRAW.
  - new native effect native.action.door v1.
  - ActivationTiming BEFORE_COMBAT_DAMAGE.
  - spendOnly: joined tags and four new tags.
  - TIMING_PERMISSION action BOAST_TWICE.
  - CREW parameter perTurn.
  - MEMORY controller.startingDeckSize.
  - MEMORY controller.attackingOpponents.
  - PHASE_OUT until SOURCE_LEAVES_OR_UNTAPS.
  - ZONE_RULE action LOOK_AT_FACE_DOWN.
  - predicate ENTERED_SINCE_YOUR_LAST_TURN.
  - LIFE_GAINED event field cause.
  - ZONE_RULE action DECK_LIMIT.

## CR-404 — Further single shapes for the remaining lines
Requested by: parser (REQ-ING-007, REQ-DSL-003, REQ-DSL-010, REQ-DSL-014)   Kind: additive   Status: open
Change:
- **Costs, first part:**
  - alsoAs suffixes LESS_n, UNDAUNTED, AFFINITY_ARTIFACT.
  - alsoAs suffix IF_CREATURE.
  - ALT_COST_GRANT takes nextCast in a resolved effect.
  - CAST_PERMISSION with the cost of life equal to the mana value works for EXILE and GRAVEYARD.
  - PUT_INTO_ZONE_THIS_TURN cause SURVEIL.
  - HISTORY LANDS_TAPPED_FOR_MANA_THIS_TURN.
  - five new tags of spendOnly.
  - ACTIVATED filters minManaSpent and minLoyaltyRemoved.
  - cost.object.exiled has type and color keys.
  - memory keys cost.object.<verb>.manaSymbols.<color>.
  - DISTINCT attribute MANA_COST.
  - ifCost CLEAVED and NOT_CLEAVED.
  - ZONE_RULE action COMMAND_TAX_IN_LIFE.
  - EXILED filter craftCost.
  - designation castForWarp.
  - memory key discovered.manaValue.
- **Costs, second part:**
  - member `group` on costs.
  - TAP_OBJECTS `minTotalPower`.
  - BEHOLD `count`.
  - memory cost.object.returned.*.
  - memory cost.object.discarded.totalManaValue.
  - bindings $costSacrificedBefore, $costExiledBefore.
  - $costExiled for EXILE_TO_GRAVEYARD.
  - SEARCH_LIBRARY `maxTotalManaValue`.
  - timing YOUR_TURN_BEFORE_END.
  - memory activation.colorsSpent.
  - filters forCost, sourceZone, costHasX.
  - REPEAT by LIFE in mana abilities.
  - costFromMana for EMERGE.
  - exileOnGraveyard without a limit, anyGraveyard, topOnly.
  - exceptManaAbilities.
  - activationPrice `mana`.
  - spellBenefit creature_riot.
- **Predicates and facts:**
  - predicate PROTECTED_BY.
  - predicate CONTROLLER_MATCHES.
  - predicate HAS_MOST.
  - predicate ENCHANTS.
  - predicate BANDED_WITH.
  - predicate EXPLOITED_BY.
  - predicate DRAWN_THIS_TURN.
  - predicate CONTROLLED_SINCE_YOUR_TURN_BEGAN.
  - PLAYER_ATTR COMMAND_CASTS.
  - PLAYER_ATTR LIFE_AT_TURN_START.
  - INCREASE_SPEED takes negative amounts.
  - MILLED multiply.
  - COUNTERS_PUT divide.
  - CLOAK player.
  - FOLLOW_DAMAGE players.
  - TRIGGER_RULE eventPlayers.
  - EXILED byPlayer.
  - SHUFFLED ownEffect.
  - EXILED championedWith.
  - SACRIFICED unpaidUpkeep.
  - memory keys that end in a variable.
- **Turn facts and rules of combat:**
  - HAS_DESIGNATION kind DRAWN_THIS_TURN.
  - HAS_DESIGNATION kind CAST_BY_YOU_THIS_TURN.
  - HAS_DESIGNATION kind DIED_DAMAGED_BY_SOURCE_THIS_TURN.
  - HAS_DESIGNATION kind DAMAGED_BY_SOURCE_THIS_GAME.
  - HAS_DESIGNATION kind ATTACKS_SAME_AS_SOURCE.
  - HAS_DESIGNATION kind BANDED_WITH_SOURCE.
  - HAS_DESIGNATION kind enlistedThisCombat.
  - HAS_DESIGNATION kind ATTACKED_OR_BLOCKED_SINCE_YOUR_LAST_UPKEEP.
  - HAS_DESIGNATION kind PREPARED_SPELL.
  - ObjectAttr ATTACKS_THIS_TURN, also for AFFECTED.
  - memory keys controller.handAtTurnStart and activePlayer.untappedLandsAtTurnStart.
  - memory keys controller.rolledThisTurn.<n>.
  - memory key controller.graveyardAbilitiesThisTurn.
  - activationOrdinal without activationKeyword.
  - HISTORY PERMANENTS_ENTERED_THIS_TURN in static numbers.
  - SHARES withAny LINKED in static counts.
  - native.turn.control_player param controller.
  - native.combat.reselect_attack param to.
  - native.copy.cast_copy_of_card param caster.
  - AMASS member player.
  - TIMING_PERMISSION action LOYALTY_MORE.
  - DAMAGE_RULE action AS_INFECT.
  - replacements about the player that the Aura enchants.
  - LIFE_GAINED replacement filter byController.
  - DRAW_RULE action OPPONENTS_DRAW_STEP.
  - ZONE_RULE action REVEAL_DRAWS.
  - ZONE_RULE action CHOOSE_VOTES.
  - READ_AHEAD given by a static ability.
  - UNTIL_END_OF_NEXT_TURN_OF member endsWithCombat.
- **Events and trigger rules:**
  - CAST has fields targetCount, hasTargets, modeCount, modal, kickCount, putIntoHandThisTurn, earlierInstantsAndSorceries, ownEarlierInstantsAndSorceries.
  - RESOLVED and TRIGGERED have filter finalChapter.
  - RESOLVED has fields keyword and target for triggered keyword abilities.
  - BECAME_TARGET has fields bySource and byKeyword.
  - DAMAGE_DEALT has filters equalsToughness and onlyTargetOfSource.
  - ENTERS has filter landPlayed.
  - zone changes have field causedBy; EXILED has filter yours.
  - CARD_PLAYED and CAST have filters exiledWith and playedCard.
  - TRIGGER_RULE has members keyword WARD, rooms and recipients, and reaches spells.
  - six new MEMORY keys.
  - TIMING_PERMISSION EXHAUST_AGAIN.
  - ZONE_RULE ENTER_TO_EXILE; ENTER_WITH_COUNTERS has member once; ZONE_CHANGE replacements have filter cast.
  - LIFE_GAINED replacements take INSTEAD.
  - DAMAGE_DEALT replacements set half and raiseTo.
  - ZONE_CHANGE replacements take damagedBySourceThisTurn CONTROLLED.
  - given EVOKE keeps its sacrifice trigger.
- **Copies, links and searches:**
  - COPY_ENTRY copyCounters, OWN sizes, gainsThisTurn and thisTurn.
  - copy exceptions startingLoyalty, withoutKeywords, withoutThisAbility.
  - native.link.give.
  - SEARCH_LIBRARY shares NO_POWER and ALL_OR_NONE, differentNames with a graveyard, a split into the library.
  - ZONE_RULE CONTROL_SEARCHES.
  - COUNTER_SPELL destination BATTLEFIELD, <rememberSources>.count.
  - random for native.zone.reorder_graveyard.
  - CONJURE attachedTo, BATTLEFIELD_ATTACKING, DUPLICATE linkId.
  - MODIFY_EVENT counterIfRevealOrControl.
  - enterAs flipped and countersIfCreature.
  - REMOVE_KEYWORD PROTECTION with from.
- **Combat, modes and further rules:**
  - SBA_RULE LETHAL_BY_POWER.
  - SBA_RULE LETHAL_SINGLE_SOURCE.
  - ATTACK_AS_THOUGH ignore TAPPING.
  - ATTACK_RESTRICTION players takes a predicate.
  - memory affected.declaredAttackers.
  - EVASION ignoreLandwalk with blockers.
  - COST_INCREASE and COST_REDUCTION of a spell on the stack.
  - spellBenefit qualities multicolored and non-<type>.
  - native.turn.skip allOfThisTurn.
  - ZONE_RULE SURVEIL_EXTRA.
  - TIMING_PERMISSION POWER_UP_AGAIN.
  - ADD_POWER amount takes a value.
  - PUT_INTO_ZONE_THIS_TURN thisCombat.
  - designations attackingBattle, attackedBattleThisTurn, startedTurnUntapped, hadToAttack.
  - memory source.attacksThisGame.
  - memory unattackedOpponents, controller.attackedThisStep.
  - ATTACKS bind defenders.
  - DESTROYED byPlayer.
  - previous shares NO_CREATURE_TYPE.
  - activators ATTACKED_PLAYER, reselect_attack onlyPlayers.
  - oncePer on activated abilities.
  - DEVOUR timesDevoured.
- **Single rules and values:**
  - CHOOSE_MODE random; mode member condition.
  - TargetSlot previous DIFFERENT after an optional slot.
  - reference LEFT_OPPONENT.
  - SHARES mostCommon with COLOR.
  - LIFE_RULE DAMAGE_COSTS_NO_LIFE.
  - static WITHER, INFECT on the STACK.
  - COST_REDUCTION castOrdinal/activationOrdinal with ifTargetMatches.
  - REMEMBER_AT_CAST reads cast.convoked.
  - FLIPPED_COIN MODIFY_EVENT firstComeUpHeads.
  - PROHIBITION VENTURE; controller.venturesThisTurn.
  - MEMORY controller.wasMonarchAtTurnStart.
  - native.action.phase.
  - native.game.reverse_turn_order.
  - native.spell.double_x.
  - ALT_COST_GRANT timing INSTANT.
  - PROTECTION parameter keepAttached.
  - PROHIBITION CAST moreSpells.
  - DAMAGE_RULE LEAVE_ONE_LOYALTY.

## CR-405 — Shapes for lines that need one feature each
Requested by: parser (REQ-ING-007, REQ-DSL-003, REQ-DSL-010, REQ-DSL-014)   Kind: additive   Status: open
Change:
- **Costs and payments:**
  - spellBenefit creature_counter_hexproof.
  - spellBenefit leader_counters.
  - MANA_SPENT_TO_CAST source snowOfItsColors.
  - ACTIVATED filter manaFrom.
  - SACRIFICED filter emergeCost.
  - linkIds on ESCAPE.
  - ZONE_RULE DECK_IDENTITY.
  - costInstance repeatable.<name>.
  - BEHOLD zone EXILE.
  - memory controller.greatestLeaderManaValue.
  - designation LUMINARY_LOYALTY_ABILITY.
  - GRANT_CAST_TRIGGER OFFSPRING.
  - memory announced.x.
  - alsoAs MORE_n.
  - PRODUCE_INSTEAD CHOSEN with atLeast.
  - PRODUCE_INSTEAD from.
  - triggered mana ability with nextUntap.
  - triggered mana ability optional, spendOnly.
  - anyGraveyard with onceOnYourTurn.
  - designation lastCardDrawnThisTurn.
- **Costs and permissions:**
  - cost group EXACT_TOTAL.
  - cost group CARD_TYPES.
  - cost groups *_SYMBOLS.
  - bindings $costExiledAll, $costTappedAll.
  - bindings $costTapped1, $costTapped2.
  - cost group UP_TO.
  - memory cost.object.sacrificed.cardTypes.
  - memory cost.object.revealed.count.
  - MANA_SPENT_TO_CAST source "this".
  - native.mana.add made AS_UNSPENT.
  - native.mana.add made SACRIFICED_LAND.
  - native.mana.add recipient.
  - native.mana.add amountIfCounter.
  - RANDOM_TRIAL after mana.
  - INTENSIFY after triggered mana.
  - mana abilities of emblems; CREATE_EMBLEM untilEndOfTurn.
  - native.mana.lose activateLands, giveTo, countAs.
  - event ECHO_PAID.
  - memory cost.object.milled.*.
  - CONTROLLER_OF AFFECTED in a MANA_VALUE test.
  - total with xBound UP_TO.
- **Statics, text and copies:**
  - native.text.change; layer modification RewriteText (canonical tag 27).
  - static ADD_KEYWORD PROTECTION takes chosen words of its source.
  - GAIN_ACTIVATIONS reads chosenObject; andTriggered of GAIN_ACTIVATIONS and GAIN_LINKED_ACTIVATIONS.
  - TargetSlot member perPlayer.
- **Statics and combat:**
  - native.choice.each.
  - native.choice.bid.
  - ZONE_RULE DEVOTION_PLUS.
  - COUNTERS_PUT set amount, with INSTEAD.
  - extra_phase atBeginning.
  - MEMORY affected.turnsTaken and last own turn.
  - ZONE_RULE REVEAL_FIRST_DRAW; DRAWN filter revealed.
  - mana amount controller.attackedOpponents.
  - HAS_DESIGNATION defending.
  - GAIN_ACTIVATIONS from a reference.
  - SET_NAME chosenName.
  - bind of a word field.
  - DAMAGE_ASSIGNMENT MAY_DIVIDE_AMONG_DEFENDERS.
  - BLOCK_REQUIREMENT declaredBy ACTIVE_PLAYER.
  - control_player phase.
- **Events and memory:**
  - RANDOM_TRIAL ROLL_DIE offers trial.count.N.
  - event kinds GIFT_GIVEN, CUMULATIVE_UPKEEP_PAID, EARTHBEND, FIREBEND, AIRBEND; memory key controller.bendsThisTurn.
  - event kind DAMAGE_PREVENTED with field amount.
  - REPLACEMENT of DAMAGE_DEALT with PREVENT takes optional.
  - memory key source.regeneratedThisTurn.
  - TARGETS has only.
  - UNTAP_RULE nextUntap has steps.
  - perTarget of a cost change takes a filter.
  - PROHIBITION COUNTER has abilities.
  - mode sets of triggered abilities have maxValue.
  - DRAWN replacement has filter firstThisTurn beside exceptFirstDraw.
  - MODIFY_EVENT of ENTERS sets attacking.
  - DEAL_DAMAGE takes a filter as source.
  - CREATE_COPY_TOKEN except.counters takes value expressions.
  - TRIGGER_RULE ADDITIONAL has emblems.
  - ZONE_CHANGES_THIS_TURN has per POWER.
  - LIFE_RULE action RADIATION_GIVES_LIFE.
  - REFLEXIVE_TRIGGER and CREATE_DELAYED_TRIGGER take a random target slot.
- **Moves, tokens and links:**
  - each on CHOOSE_FROM.
  - kinds binding of COUNTERS_PUT.
  - upTo of PUT_COUNTERS.
  - total of a choice.
  - exceptIf.
  - DRAW_FROM_BOTTOM.
  - TAKE_TOKENS.
  - CASCADE_LAND.
  - entry.movedKeyword.
  - entry changes.
  - count as a value.
  - oncePerTurn.
  - CDA off the battlefield.
  - genericPerCommandCast.
  - sharingCardType, cost group SHARES_CARD_TYPE.
  - keepInExile.
  - owned links.
  - verb token=.
- **Combat and other values:**
  - player group DEFENDING_PLAYERS.
  - reference DEFENDING_PLAYER_OF.
  - BLOCK_PAIR_THIS_TURN thisCombat.
  - predicate ATTACKED_BY.
  - predicates WAS_ATTACHED_TO and HAD_ATTACHED.
  - predicate DAMAGED_THIS_GAME.
  - predicate HAS_ABILITY_ID.
  - history SPELLS_CAST_SINCE_YOUR_LAST_TURN.
  - memory source.turnsSinceForetold.
  - AURA_PROTECTION cardType.
  - batchBy DEFENDING_PLAYER.
  - attackTarget attackedPlayer.
  - previous blockedByIt.
  - previous shares ARTIFACT_OR_CREATURE.
  - cost group SHARED_CREATURE_TYPE.
  - duration orThisTurn.
  - REDIRECT_DAMAGE liveGroup.
  - BUSHIDO value.
  - chosenName2 and chosenName3 in native.choice.store.
  - ENCHANT onlyAsChosen.
  - ZONE_RULE ENTER_UNDER_YOUR_CONTROL.
  - DAMAGE_ASSIGNMENT MAY_TO_CREATURE.
- **Other single rules:**
  - native.combat.become_attacking.
  - native.spell.set_x.
  - native.counters.each_kind.
  - bind totalPower, totalToughness, hurtPlayers.
  - DIES filter foughtAlone.
  - SCRY field toBottom.
  - ROLLED_DIE filter lastOfRoll, bind highestResult.
  - MEMORY devour.devoured.type.*.
  - entry tallies entry.sacrificedPower, entry.sacrificedToughness.
  - automatic keys action.blighted, action.proliferated, action.cast.
  - MEMORY damage.excessMoved.
  - automatic key entry.copied.
  - ENTER_AS random.
  - predicate PAIRED_WITH.
  - duration UNTIL afterThisTurn; canonical tag 10 of the expiry hook.
  - EXILE_AS_RESOLVES to HAND.
  - MEMORY controller.cyclesThisGame.*.
  - CONTROLLER_MATCHES reads the owner of a card without a controller.
  - faceDownAs without a size.
  - previous shares ARTIFACT_CREATURE_OR_LAND.
  - ZONE_RULE DECK_IDENTITY takes subtypes.

## CR-406 — Shapes for lines that need a procedure or an event of their own
Requested by: parser (REQ-ING-007, REQ-DSL-003, REQ-DSL-010, REQ-DSL-014)   Kind: additive   Status: open
Change:
- **Costs and mana:**
  - native.mana.add `made`, native.mana.note_spent.
  - COST_INCREASE manaAbilitiesOnly, perOwnSymbol.
  - MANA_RULE TAP_OTHERS_FOR_SPELLS, LOST_COSTS_LIFE, PAY_LIFE_FOR_COLOR; SPEND_AS borrowedOnly.
  - event ACTIVATED amount.
  - matchProducedType with a counted amount.
  - native.mana.add notGeneric.
  - xOnly EACH_COLOR_ONCE, xMin with ifAdditional.
  - additional costs COLLECT_EVIDENCE of a value that reads targets, perObjectReduction with REMOVE_SELECTED_COUNTERS, exactlyOneOf, SACRIFICE of mana value X, cost group SHARED_COLOR, additionalTimes.
  - native.mana.add_cost_of.
  - ZONE_RULE PAY_TO_IGNORE, memory source.ignoredThisTurn.*.
  - native.action.sacrifice_unless_paid.
  - event CUMULATIVE_UPKEEP_PAID mana by color.
- **Permissions, statics and entries:**
  - anyGraveyard with a limit, `asYours`, `addSubtypes`.
  - use limits of PLAY_PERMISSION.
  - spendAs SNOW_AS_ANY_COLOR.
  - predicate EXILED_BY.
  - activationPrice `manaCostOf`.
  - ZONE_RULE PLOT_FROM_TOP.
  - alsoAs CAST_WATERBENDING.
  - EQUIP `costFromManaValue`.
  - CAST_FROM `altCostKeyword`.
  - memory cost.object.tapped.count.
  - memory activation.manaSpent.<type>.
  - manaOnlyFrom with castMode ALTERNATIVE.
  - GRANT_CAST_TRIGGER `manaFrom`.
  - ZONE_RULE ECHO_COST.
  - `countersPerPayment`.
  - COST_INCREASE of a SACRIFICE with `times`, and for mana abilities.
  - DAMAGE_THIS_TURN in static conditions.
  - PRODUCE_INSTEAD `anyAbility`.
  - CREATE_EMBLEM `linkedToSource`.
  - spellBenefit spell-or-ability, exile-as-resolves, spell:mv-le:N.
  - link of exile costs from the battlefield.
- **Durations, copies and the end of the game:**
  - native.choice.note_type.
  - native.combat.block_piles.
  - native.copy.each_other_opponent.
  - native.counters.remove_all.
  - native.library.name_top.
  - native.library.search_split; SEARCH_LIBRARY with BATTLEFIELD for both parts if `underControlOf` is given.
  - native.text.exchange, layer change SetTextBox.
  - GAIN_KEYWORDS.
  - SET_SIZE_OF_LINKED, SET_CREATURE_TYPES_OF_LINKED.
  - BECOME_COPY.
  - HAS_FULL_TEXT.
  - MODIFY_PT leastToughness.
  - sharesColorWithTopCard.
  - duration UNTIL_EVENT.
  - REGENERATE then, $player.
  - UNTAP_RULE chosenCardType.
  - ZONE_RULE EXTRA_VILLAINOUS_CHOICE.
  - PROHIBITION ignoreCost.
  - native.play.open_zone.
  - topCard.
  - functionsIn LIBRARY for rules.
  - entry choice chosenName2, chooser of chosenName.
  - UNTIL_END_OF_NEXT_TURN, sourceKind SPELL_OR_ACTIVATED_ABILITY.
  - native.subgame.start store.
- **Triggers, events and replacements:**
  - CREATE_DELAYED_TRIGGER orTriggers.
  - ENTERS host, putByThisAbility; DIES attachments; CONTROL_CHANGED lost; COUNTERS_PUT kindNumbers.
  - event kinds ENTERED_ATTACKING, INVESTIGATED.
  - TRIGGERED condition.
  - modes orNone.
  - per PAIR; countersRemovedThisTurn; causesOfPilesAndGuessesThisTurn; SHARES_COLOR_WITH_LAST_SPELL_THIS_TURN.
  - native.copy.abilities, native.stack.choose_new_targets, native.zone.sacrifice_and_return, native.zone.return_in_untap_step, native.choice.divided.
  - DESTROYED $replacedObject; ENTER_TO_LIBRARY; TOKEN_CREATED; PLAYER_LOST uses; damage from COMMAND; entry.rolled.
  - ZONE_RULE SEARCH_TOP.
- **Permissions and searches:**
  - DESTROYED replacements run any instructions; ZONE_RULE DESTROYED_INSTEAD.
  - member `then` of DIES_TO_EXILE.
  - DAMAGED_THIS_GAME member thisTurn, by SAME_AS.
  - SKIP members optional, then, turn ANY.
  - event kinds EMPOWERED_ALLY, LEARNED.
  - DRAWN filter amountAtLeast.
  - two damage filters.
  - DAMAGE_RULE FIRM_DAMAGE.
  - PROHIBITION REMOVE_COUNTERS, EXILE, causes OWN_TRIGGERS.
  - ZONE_RULE EXILE_FOUND_CARDS.
  - ROLLED_DIE field rollTotal.
  - FOLLOW_MOVE members arrivedIn, everyPlayer.
  - SEARCH_LIBRARY oneOfEach, namedAsEach, auraFor.
  - entry store entry.revealed.
  - UNTAPPED replacement.
  - duration UNTIL_BECOMES_MONARCH.
  - delayed step triggers keep event.amount.
  - spellBenefit amount casts:leader.
  - orKinds group LEAVES_BATTLEFIELD, UNTAPPED.
  - copies of a target that left the stack.
  - limit member group.
  - memory keys turn.greatest.*.
  - memory keys resolution.countersPut.*.
  - onceOnYourTurn for lands and for free casts from exile.
- **Procedures of several steps:**
  - native.choice.guess: secret number not chosen before, and an opponent's guess.
  - native.choice.offer.
  - native.zone.split_piles.
  - native.combat.exchange_blocks.
  - native.attach.return_auras.
  - native.control.spell.
  - native.zone.exile_noted, native.zone.return_noted.
  - extra_phase attackOthers.
  - `then` of a limited permission; PLAY_PERMISSION onceOnYourTurn.
  - DAMAGE_ASSIGNMENT BY_DEFENDER.
  - SEARCH_LIBRARY shares ONE_PER_NAMESAKE.
  - bid start ANY.
  - source.attackedForYouThisTurn.
  - CONJURE_RANDOM token, DUPLICATE_OUTSIDE.
- **Spells, dice and shares:**
  - native.spell.gain_control, native.spell.exchange_control.
  - native.spell.random_targets, soleTarget.
  - native.spell.give_ability.
  - native.ability.uncopyable, native.ability.resolves_anyway.
  - native.ability.share.
  - native.zone.chosen_pile, native.action.sacrifice_each.
  - native.choice.word.
  - native.damage.last_source, native.combat.destroy_blocked.
  - MAY_PAY, native.trigger.unless_paid.
  - ZONE_RULE REROLL_DICE, CHANGE_ROLL.
  - random for ACTIVATED, REQUIRE, xBound.
  - activators GRANTER.
  - insteadRemoveCounters.
  - COUNTS_AS_NAMED.
  - choice between permissions.
  - BEHOLD group.
  - ifTargetMatches.
- **Numbers and dice:**
  - designations SECTOR_ALPHA, SECTOR_BETA, SECTOR_GAMMA.
  - static values read MEMORY `stored.*` of the source.
  - xOnly takes two colors.
  - kept COLOR choice takes a SELECTOR.
  - native.note.creature_type v1, ObjectAttr NOTED_TYPES, text token notedType.
  - native.card.change_owner v1.
  - replaceToken with CREATE_COPY_TOKEN, filter firstThisTurn.
  - MODIFY_EVENT exchangeResult.
  - none (ingest).
  - none.
  - PERPETUAL has protectionOf.
- **Untap step:**
  - SKIP of the step UNTAP.

## CR-407 — Shapes for the last lines
Requested by: parser (REQ-ING-007, REQ-DSL-003, REQ-DSL-010, REQ-DSL-014)   Kind: additive   Status: open
Change:
- **Repairs and what they opened:**
  - prevention with "you may" asks the controller of the ability.
  - CONTROLLER_OF takes AFFECTED.
  - static layer-6 selectors of LIBRARY read ZONE_POSITION.
  - EXILE_FOUND_CARDS member permission.
  - ZONE_RULE NOTE_EXILED; static values read `turn.greatest.*`.
- **Specialized cards:**
  - Specialized legends and their versions are read and played; a specialized card can turn back.
- **Causes, copies and choices:**
  - event TRIGGERED, filter causedBy.
  - native.counters.ignore_to_adapt.
  - event kind CHANCE_DECIDED.
  - ZONE_RULE NEXT_ROLL_IGNORES_ONE.
  - ZONE_RULE COPY_SPELLS_ONCE_MORE.
  - chosenName in the quality of TARGETING_RULE.
  - cost REVEAL_CHOICE; TARGETS with `of`.
  - DETACH with a filter.
  - binding $costSacrificedAttachments.
  - ENTER_AS_COPY as a resolved rule.
  - EXILE_UNTIL member whileOnBattlefield.
  - AFFECTED as recipient in DAMAGE_THIS_TURN.
  - REFLEXIVE_TRIGGER member modes.
  - PLAY_PERMISSION_GRANT alsoAs TO_LIBRARY_BOTTOM, MORE_n_UNLESS_OWN_CREATURE_TARGET.
  - bind colorNumbers.
  - ENTERS filter formerObject.
  - previous.opponentControls.
  - mode set member onceGroup.
  - native.choice.each param andPlayers.
  - FIRM_DAMAGE member fromSelf.
- **Casting, stack and bans:**
  - entry CHOOSE CREATURE_TYPE reads the player chosen before it.
  - designation WARPED; BEHOLD without HAND.
  - permission `then` with oncePerTurn EACH and zone EXILE.
  - bind greatestManaValue.
  - MAY_PAY members then, again. (`Offer` has new fields, `payment_made` a new signature; feat_67_tests.rs is adapted.).
  - reference $costSacrificedAll.
  - CAST_FROM additionalCost; FOLLOW_MOVE over CAST_FROM.
  - cost REVEAL of a stored choice.
  - REMOVE_KEYWORD param bandsWithOther.
  - predicate TARGETED_BY.
  - TARGETING_RULE onlyTargets.
  - BEHOLD SHARED_CREATURE_TYPE stores chosenType.
  - PHASE_OUT untilVisitRoll.
  - own entry replaced by exile also for tokens.
  - designation artifactManaSpent.
- **Mana, grants and offers:**
  - MANA_RULE of own mana takes players.
  - GRANT_SOURCE in every static ADD_ABILITY.
  - activators on mana abilities.
  - ZONE_RULE CANT_BE_BEAMED_UP.
  - designation ableToAttackThisTurn.
  - ATTACKS filters minAttackPower, firstMinAttackPower.
  - PLAYER_LOST filter attackedThisTurnBy.
  - native.choice.word of CARD_NAME.
  - limit 1 on PLAY_PERMISSION.
  - MANA_RULE SPEND_ONLY_AS_COLORLESS.
  - native.mana.unless_paid v1.
  - kept CARD_TYPE takes a SELECTOR.
  - ALT_COST_GRANT asKeyword.
  - linkIds with COLLECT_EVIDENCE; native.spell.to_library_instead v1.
  - ZONE_RULE EXILE_INSTEAD_OF_COUNTERING.
  - alsoAs WHILE_ON_TOP, memory turn.number.
- **Links and named cards:**
  - links kept for each player.
  - X fixed by an opponent.
  - COLORLESS_SOURCES.
  - native.choice.cast_spell.
  - namedCards; digital_dependencies also lists them.
  - less, optional.
  - CHOOSE_AT_CAST.
  - nextCast.
  - a filter in `of`.
  - `then` with oncePerTurn EACH.
  - n X, except.
  - both fields.
  - both.
- **Protection, searching and batches:**
  - grammar accepts native.turn.restart_game v1.
  - GAIN_KEYWORDS `cards` in GRAVEYARD.
  - GAIN_LINKED_ACTIVATIONS `onlyTriggered`.
  - GRANT_SOURCE in params of a static ADD_KEYWORD PROTECTION.
  - batchBy SOURCE.
  - orKinds group DISCOVERED, INVESTIGATED, SCRY, SURVEIL, SOUGHT.
  - native.choice.each `open`; memory keys `<store>.chose.<word>.player.<id>` and `.$affected`.
  - ENTERS CHOOSE store `attachedTo`.
  - CHANGE_ROLL `eachRoll`.
  - REDIRECT_DAMAGE `optional`.
  - STATE trigger `each` with `bind`.
  - PROHIBITION GAIN_CONTROL.
  - ENTERS `thenIf`.
  - COPY_ENTRY after INSTEAD; `$copied`.
- **Reveals, owners and mulligans:**
  - cost ROLL_DIE.
  - REVEAL_FIRST_DRAW may.
  - daybound turns run TRANSFORMED replacements.
  - LIFE_RULE PAY_FROM_LIBRARY.
  - PLAY_PERMISSION PLAY_OUTSIDE.
  - GAIN_KEYWORDS cardType, cards in EXILE.
  - ENTER_AS flipCoin.
  - devour.devoured in static conditions.
  - PUT_IN_LIBRARY count, group SAME_GRAVEYARD.
  - tokenType.
  - EXILE_FROM_GRAVEYARD, paymentCount X, counterForEachPaid.
  - REVEAL_HAND objects; UNTIL_YOUR_NEXT_TURN player; canonical reveal reason 3.
  - cost.tappedThisTurn.
  - $costBeheld.
  - libraryOf.
  - GIFT TOKEN.
  - EXILE_HAND_TO_REDRAW.

## CR-408 — Card catalog for deck builders
Requested by: bindings (REQ-BND-001, REQ-FMT-001)   Kind: additive   Status: open
Change:
- **Engine API:** `getCardCatalog()` lists the printed cards of the loaded database. `formats` names the formats, and `cards` gives each card id one letter for each of them and one for how much of the card is read.
- **Reason:** a client can hide cards that a format does not allow, and can mark cards with unread lines, before it starts a match. Nothing else changes: deck validation and the ban list that a client may supply stay as they are.

## CR-409 — Shapes for the last single cards
Requested by: ingest and api host (REQ-DSL-003, REQ-DSL-007, REQ-FMT-002)   Kind: additive   Status: open
Change:
- **Events:** TRIGGERED `causedByEntry`; TARGETS_CHOSEN with `changedBy`; DRAWN `cyclingOf`; CAST `assisted` with `helper`; PLAYER_LOST `controlled`; LIFE_LOST `reducesToZero` with `lifeBecomes`; MODIFY_EVENT `exchangeText`; a static ability can give an ENTERS replacement about other objects.
- **Costs and mana:** WATERBEND `creaturesOnly`; `manaCostOf` `$costExiled`; `$declared` in costs to attack or block; PAY_LIFE_FOR_COLOR for mana abilities and increases; SPEND_AS `oneSpell`; payment method `assist`.
- **Rules:** ZONE_RULE OUTLASTS_SOURCE, DECK_SIZE, LEADER_COLOR, COLOR_WORDS; DECK_IDENTITY `oneColor`; CHOOSE_AT_CAST `OPPONENT_MODES`; BLOCK_REQUIREMENT `randomPiles`; `source_player` of a resolved TARGETING_RULE; layer 3 ADD_CARD_NAMES; ACTIVATED on the STACK for any player.
- **Effects and values:** COPY_ENTRY `untilFaceDown`; `grants` of `native.permanent.become_copy`; FOLLOW_MOVE with `native.copy.cast_copy_of_card`; `native.spell.counter_if_destroys`, `native.spell.delay`, `native.spell.put_back`; ATTR IS_TYPE; BOUND players fixed in given abilities.
- **Digital:** keyword PRISMATIC; DUPLICATE `randomPerPlayer`; conjure zone EXILE_FACE_DOWN.
- **Names, fights and control:** HAS_NAME `names` (1 to 1000, sorted, distinct); event WON_FIGHT; `native.control.play_card`; `native.spell.cast_face_down`. Control of a player can last for the resolution of a spell, with its own encoding tag.
- **Decks:** `DeckSubmission.leaderColors` and `cardColors` (ZONE_RULE DECK_COLORS) are optional; without them the submission keeps its form.
- **Reason:** the last card lines that no reader and no written definition could express. Definitions without these shapes keep their form and hash.

## CR-410 — Named mana outputs in a payment (REQ-CAST-001, REQ-API-002)
Requested by: core (REQ-CAST-001)   Kind: breaking (amends CR-026 for hosts that name outputs)   Status: open
Change:
- **PayState:** a provided method `mana_output_labels(player, source, ability_id) -> Vec<String>`, default empty, in the order of the output indices.
- **Request:** with one label for every output, the payment window asks `CHOOSE_MODES` (one of the labels, such as `W` or `WU`) answered by `SELECT_MODES`; otherwise it asks `CHOOSE_OPTION_OR_VALUE` with a number as before. The engine names its outputs.
- **Reason:** a bare index does not say which mana it makes, and the same ability asks for its mode by these names outside a payment. A replay that stored the number for such a question is not accepted any more.

## CR-411 — Databases that outlive the engine, and card updates
Requested by: api host and bindings (REQ-ING-014, REQ-ING-017, REQ-API-002)   Kind: additive   Status: open
Change:
- **Reading:** the derived parts of a database's manifest (vocabulary, counts, coverage) no longer have to equal those of the running engine. A card that the engine can't use is set aside alone instead of refusing the file. Files and hashes keep their form.
- **Card update:** new file `*.fpup`: `FPUP\x01`, the SHA-256 of the rest, a canonical JSON with `replaces` (definition hashes by card) and `evidence`, then the changed definitions as in a database.
- **Engine API:** `updateCardDatabase(update)` and `pendingCardDatabase()` between `beginCardDatabase` and the first `continueCardDatabase`. An import step has `update` (counts, or null) and, when done, `setAside`.
- **Tool:** `fineprint-ingest update`.
- **Reason:** every new engine refused the databases of the one before, so players had to import everything again.
