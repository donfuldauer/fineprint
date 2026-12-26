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
