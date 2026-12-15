# M1 acceptance record

[PR #350](https://github.com/donfuldauer/fineprint/pull/350) merged the engine,
toolchain, clients and tests into `main` at
[`1b266002040ee04079feb2482eaa57091226e7ac`](https://github.com/donfuldauer/fineprint/commit/1b266002040ee04079feb2482eaa57091226e7ac).
The [main workflow](https://github.com/donfuldauer/fineprint/actions/runs/49493794786)
covers `1b26600`, including the 87 requirement mappings below. The Learn fix
landed later on the acceptance branch and has separate evidence.

## What the evidence covers

M1 covers two-player constructed play, including nonvariant layouts, the DSL,
card ingestion, overrides, support reporting and play through the public API
and bindings. The public API matrix exercised both seats, invalid responses
and restoration at pending decisions, including a merge onto a token and a
reflexive trigger. The [scenario job][pzl] checked 270 synthetic scenarios.

**Rules parity and card coverage are separate.** The tests exercise engine
behavior against synthetic definitions. They provide no estimate of the share
of any real card pool supported. Each client definition needs passing behavioral
evidence before the engine grants verified status.

The SRS assigns multiplayer departures, Commander, Brawl, community formats,
digital mechanics, variant layouts, subgames and ante to later milestones.
The cross-mode results below include those features for regression coverage.
No M1 implementation findings were deferred.

## Verification on main

All 38 jobs passed, including [main-status][status]. The [differential
job][diff] ran the full workspace with the layer cache bypassed. The cached
and full-recompute scenario digests and state hashes matched.

The workspace suite passed on [Linux][linux], [Windows][windows] and
[macOS][mac]. The macOS log reported 10,027 passes and zero failures
across 453 test summaries, including all 3,712 core unit tests. The single
ignored function, `seal_library`, is a generator that rewrites fixtures.
The [format][fmt], [Clippy][lint], [guards][guards] and [trace][trace] jobs
passed. The merged tree matches `09f8f49`, where the local gate also reported
4,978 integration checks across 383 modules, 1,648 files checked by guards and
2,049 rule citations matched with two exclusions.

### Line coverage

The [Linux job][linux] measured line coverage per workspace crate with
`cargo llvm-cov`. All 11 crates passed the [documented floors](DEVELOPMENT.md).
Percentages below are the values reported by the gate. The separate
[.NET test jobs][managed] enforced a 75% line threshold for the managed wrapper.

| Crate | Lines measured | Lines covered | Coverage | Minimum |
|---|---:|---:|---:|---:|
| `fineprint-base` | 4,966 | 4,946 | 99.59% | 90% |
| `fineprint-dsl` | 32,699 | 32,291 | 98.75% | 90% |
| `fineprint-core` | 353,127 | 341,598 | 96.73% | 90% |
| `fineprint-ingest` | 13,057 | 12,715 | 97.38% | 75% |
| `fineprint-ffi` | 521 | 441 | 84.64% | 75% |
| `fineprint-bindings` | 1,020 | 817 | 80.09% | 75% |
| `fineprint-wasm` | 39 | 38 | 97.43% | 75% |
| `fineprint-bot` | 1,178 | 1,088 | 92.35% | 75% |
| `fineprint-cli` | 419 | 383 | 91.40% | 75% |
| `xtask` | 7,737 | 7,040 | 90.99% | 75% |
| `fineprint-spike-libs` | 1,105 | 916 | 82.89% | 75% |

### Clients and replay consistency

The [shared corpus job][corpus] recorded four baseline replays, 18 complete
mode games and four departures. It also compared demo games with interactive
play and completed 10,000 seeded matches. The [Linux][native-linux], [macOS][native-mac] and
[Windows][native-win] replay jobs ran each replay ten times in Rust and
checked C and .NET against the same corpus. The [WASM job][wasm] exercised
Node.js, Chromium, Firefox and WebKit. The [comparison job][golden] matched
both replay manifests byte for byte across the native and WASM jobs.

Each of the 26 name and final-hash pairs appeared six times across the
native logs, once per C and .NET runner on each OS. The two digests below
identify the input archive and the output set separately.

| Evidence | SHA-256 |
|---|---|
| [Corpus archive](https://github.com/donfuldauer/fineprint/actions/runs/49493794786/artifacts/16857971979) | `1ab183ababe143d17160b15958f3944a053b621ba9e89b60fb7e85da09d8de3d` |
| Native output pairs, space-separated with LF endings, sorted uniquely under the C locale | `5d1b44cef8d9819211ad73bc6f663a0eaf528cd8860f227c4fd7e3365297f430` |

The [browser demo][web] passed 36 tests. The [Rust CLI][cli], [C][c] and [.NET][dotnet] demos ran
on Linux, macOS and Windows. The [integration log](RUN_LOG.md) records the
earlier seed-42 comparison at `05d743c`. The three native clients agreed on
winners, final hashes and decision counts across 18 formats, 58 seats and
2,040 decisions. The default format used the packaged demo and the other
17 formats used a sealed synthetic collection.

### Performance

The [main benchmark][bench] measured 200 permanents on Ubuntu. The medians
below use 100 samples per configuration, each divided by its iteration count.
Both full recomputations met the 2 ms target.

| Configuration | Median (ms) |
|---|---:|
| Duel, full recomputation | 1.398675 |
| Four players, full recomputation | 1.344023 |
| Cold cache | 1.600318 |
| Warm cache | 0.172343 |
| After invalidation | 1.587023 |

The Criterion archive for this commit has SHA-256
`255c4f8da94a7dbd883c08d0c5f0b7d23ce059ecd75d2c835b8f109cfc59e395`.
The [PR trend job](https://github.com/donfuldauer/fineprint/actions/runs/49485115304/job/152337803551)
established the initial measurements of 1.50236 ms for duels, 1.49097 ms for
four players, 980.56737 decisions per second and 3.53995 bot games per second.
No prior phase baseline existed for the 10% regression comparison.

## Review disposition

The [M1 audit](https://github.com/donfuldauer/fineprint/issues/219) closed as
completed after PR #350 merged. This record covers that implementation.
The acceptance PR for [#123](https://github.com/donfuldauer/fineprint/issues/123)
has its own verification, review and merge steps.

The cumulative review covered 1,314 changed paths since
`reviewed/02-state-objects`. The [run log](RUN_LOG.md) records dispositions
for 111 CodeRabbit items and eight other automated findings across
[#364](https://github.com/donfuldauer/fineprint/pull/364),
[#365](https://github.com/donfuldauer/fineprint/pull/365),
[#366](https://github.com/donfuldauer/fineprint/pull/366),
[#367](https://github.com/donfuldauer/fineprint/pull/367) and
[#368](https://github.com/donfuldauer/fineprint/pull/368).
All threads were resolved. CodeRabbit reached its review limit before
completing every area. The [P6](PROCESS.md) disposition is **unreviewed
(review limit)**. The gate received no reviewed tag.

## Supplemental Learn regression

The cumulative acceptance review found that Learn failed to offer eligible
Lessons from a submitted sideboard. The public API regression
[`req_dsl_015_live_learn_sideboards`](../crates/fineprint-core/tests/spec_keyword_actions_live.rs)
expected one private prompt on the first attempt and observed zero.
It passed locally after [the correction](https://github.com/donfuldauer/fineprint/commit/874d1b047ba36b57871df0d2b34c781a27d6fa98)
on the acceptance branch at `874d1b0` ([#371](https://github.com/donfuldauer/fineprint/pull/371)).

The test exercises each seat as chooser. Only that player can answer the
prompt. Duplicate Lessons remain available until each copy is taken. The
opponent sees revealed selections, while a guest spectator sees no card
identities in the player's hand. Neither sees the private menu. A saved
sampled match excludes the other player's private sideboard cards.
Restoring a save and loading a replay both reproduce the pending choice.
Replaying the completed sequence reproduces its state hash.

The [final checks for PR #370](https://github.com/donfuldauer/fineprint/pull/370/checks)
provide supplemental CI evidence for the acceptance branch. The 38 main jobs
reported above predate this correction.

## Requirement evidence

The milestone trace found 87 active M1 requirements. Each **Hosted** row maps
to an individual pass in the [macOS log][mac] for the merge commit. The 87
rows use 84 distinct test functions because one compiler-boundary test covers
four requirements. The project-wide trace covers all 92 active IDs, with one
withdrawn requirement excluded. Counts of references measure traceability.
The executed tests provide the behavioral evidence.

```sh
python3 scripts/req_coverage.py --milestone "M1 — Two-player engine" --tests crates tests clients xtask
python3 scripts/req_coverage.py --tests crates tests clients xtask
```

| Requirement | Representative test | Evidence |
|---|---|---|
| REQ-API-001 | `req_api_001_002_defender_decides_and_damage_is_simultaneous` | Hosted |
| REQ-API-002 | `req_api_002_live_state_restores_venture_for_each_player` | Hosted |
| REQ-API-003 | `req_api_003_rewind_through_executor_on_state_host` | Hosted |
| REQ-API-004 | `req_api_004_host_payment_in_progress` | Hosted |
| REQ-API-005 | `req_api_005_recorded_game_replays_to_identical_final_hash` | Hosted |
| REQ-ARCH-000 | `req_arch_000_registration_and_coverage` | Hosted |
| REQ-ARCH-001 | `req_arch_001_compiler_boundary` | Hosted |
| REQ-ARCH-002 | `req_arch_002_cast_matrix` | Hosted |
| REQ-ARCH-003 | `req_arch_003_package_and_binding_names` | Hosted |
| REQ-CAST-001 | `req_cast_001_select_symbols_and_mode_costs` | Hosted |
| REQ-CAST-002 | `req_cast_002_mutate_choice_and_illegal_target` | Hosted |
| REQ-CAST-003 | `req_cast_003_copy_of_ability` | Hosted |
| REQ-CORE-001 | `req_core_001_pcg64_dxsm_matches_numpy_published_vectors` | Hosted |
| REQ-CORE-002 | `req_sba_001_req_core_002_copy_status_survives_external_moves` | Hosted |
| REQ-CORE-003 | `req_core_003_destination_stays_owner_based` | Hosted |
| REQ-CORE-004 | `req_core_004_leak_property_over_random_games` | Hosted |
| REQ-CORE-005 | `req_core_005_errors_change_nothing` | Hosted |
| REQ-CORE-006 | `req_core_006_face_down_deterministic_and_cache_agrees` | Hosted |
| REQ-CORE-007 | `req_cast_001_req_core_007_per_instance_history` | Hosted |
| REQ-DOC-001 | `req_doc_001_ext_c_rules_exist_in_cr_cache` | Hosted |
| REQ-DSL-001 | `req_dsl_001_version_parse` | Hosted |
| REQ-DSL-002 | `req_dsl_002_enums_round_trip` | Hosted |
| REQ-DSL-003 | `req_dsl_003_history_basics` | Hosted |
| REQ-DSL-004 | `req_dsl_008_req_dsl_004_lock_in_cross_check` | Hosted |
| REQ-DSL-005 | `req_dsl_005_targets` | Hosted |
| REQ-DSL-006 | `req_dsl_006_srs_example_1_damage_trigger` | Hosted |
| REQ-DSL-007 | `req_dsl_007_composite_tap_then_sacrifice_self` | Hosted |
| REQ-DSL-008 | `req_dsl_008_srs_example_5_block_restriction` | Hosted |
| REQ-DSL-009 | `req_dsl_009_tier_from_ability` | Hosted |
| REQ-DSL-010 | `req_dsl_010_reflexive` | Hosted |
| REQ-DSL-011 | `req_dsl_011_mode` | Hosted |
| REQ-DSL-012 | `req_dsl_012_acceptance_compiled_effect_retargets_dependent_ability` | Hosted |
| REQ-DSL-013 | `req_dsl_013_cast_timing` | Hosted |
| REQ-DSL-014 | `req_dsl_014_storm` | Hosted |
| REQ-DSL-015 | `req_dsl_015_native_invocation_replay` | Hosted |
| REQ-EVENT-001 | `req_event_001_r4_j3_unchanged_destination_modification_does_not_beat_redirect` | Hosted |
| REQ-EVENT-002 | `req_event_002_delayed_and_reflexive_snapshots_outlive_source` | Hosted |
| REQ-FMT-001 | `req_fmt_001_copies` | Hosted |
| REQ-ING-000 | `offline_build` | Hosted |
| REQ-ING-001 | `fetch_respects_the_24_hour_cache` | Hosted |
| REQ-ING-002 | `req_ing_002_color_identity_against_source` | Hosted |
| REQ-ING-003 | `table_every_row` | Hosted |
| REQ-ING-004 | `normalize_variants` | Hosted |
| REQ-ING-005 | `every_ability_expands` | Hosted |
| REQ-ING-006 | `synthetic_corpus_snapshots` | Hosted |
| REQ-ING-007 | `lint_and_smoke_rejections_are_atomic` | Hosted |
| REQ-ING-008 | `adversarial_submissions_cannot_declare_verified` | Hosted |
| REQ-ING-009 | `req_ing_009_max_iter` | Hosted |
| REQ-ING-010 | `passing_tests_control_tournament_admission` | Hosted |
| REQ-ING-012 | `every_characteristic_changes_the_correct_face` | Hosted |
| REQ-ING-013 | `req_ing_013_native_share` | Hosted |
| REQ-ING-014 | `byte_stable_and_bound` | Hosted |
| REQ-ING-016 | `ability_patch_and_report` | Hosted |
| REQ-LAYER-001 | `req_layer_001_cdas_apply_in_multiple_zones` | Hosted |
| REQ-LAYER-002 | `req_layer_002_cdas_ordered_by_timestamp_among_themselves` | Hosted |
| REQ-LAYER-003 | `req_layer_003_resolved_group_rechecks_duration_but_keeps_affected_objects` | Hosted |
| REQ-LAYER-004 | `req_layer_004_land_plays` | Hosted |
| REQ-LAYER-005 | `diff_layer7_chain_with_counters` | Hosted |
| REQ-LOOP-001 | `req_loop_001_draw_on_game_state_repeat` | Hosted |
| REQ-NET-001 | `req_net_001_state_version_and_hash` | Hosted |
| REQ-NET-002 | `req_core_004_net_002_look_reveal_and_shuffle` | Hosted |
| REQ-NET-003 | `req_net_003_costs_request_and_validation` | Hosted |
| REQ-NET-004 | `req_net_004_facade_private_draws_and_choice_order` | Hosted |
| REQ-NFR-001 | `req_arch_001_compiler_boundary` | Hosted |
| REQ-NFR-002 | `req_nfr_002_lifecycle_and_replay` | Hosted |
| REQ-NFR-003 | `req_api_005_check_golden_passes` | Hosted |
| REQ-NFR-004 | `req_arch_001_compiler_boundary` | Hosted |
| REQ-NFR-005 | `req_arch_001_compiler_boundary` | Hosted |
| REQ-NFR-006 | `req_nfr_006_digest_api` | Hosted |
| REQ-NFR-007 | `req_nfr_007_citation_index_and_fetch` | Hosted |
| REQ-NFR-008 | `req_fmt_001_req_nfr_008_deserialization_survives_random_bytes` | Hosted |
| REQ-NFR-009 | `req_nfr_009_phase_gate_uses_stored_baseline` | Hosted |
| REQ-NFR-010 | `n_player_sizes` | Hosted |
| REQ-NFR-011 | `req_nfr_011_ci_and_review_gates` | Hosted |
| REQ-NFR-012 | `req_nfr_012_distribution_licenses` | Hosted |
| REQ-OBJ-001 | `req_obj_001_cr_202_3f_colorless_hybrid_costs` | Hosted |
| REQ-OBJ-002 | `req_obj_002_live_transform_convert_and_phasing` | Hosted |
| REQ-OBJ-003 | `req_obj_003_live_manifest_cloak_priority` | Hosted |
| REQ-SBA-001 | `req_test_001_req_sba_001_toughness_zero_creature_goes_to_the_graveyard` | Hosted |
| REQ-SUB-001 | `req_sub_001_predefined_activation_timing_and_restrictions` | Hosted |
| REQ-SUB-002 | `req_sub_002_cr_122_1h_finality` | Hosted |
| REQ-SUB-003 | `req_sub_003_initiative_retake` | Hosted |
| REQ-TEST-001 | `req_test_001_every_assertion_kind_fails_on_a_wrong_observation` | Hosted |
| REQ-TURN-001 | `req_turn_001_t7_all_pass_resolves_top_and_active_player_gets_priority` | Hosted |
| REQ-TURN-002 | `req_turn_002_cr_508_8_skipped_declare_attackers_with_attackers_keeps_blockers_and_damage` | Hosted |
| REQ-TURN-003 | `req_turn_003_cr_614_10b_follow_ups_run_once_and_stale_handles_stay_rejected` | Hosted |
| REQ-ZONE-001 | `req_zone_001_cr_404_3_two_cards_form_one_group` | Hosted |

[bench]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724818
[c]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724761
[cli]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724759
[corpus]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724739
[diff]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724603
[dotnet]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152371993793
[fmt]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724609
[golden]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152382428116
[guards]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366647109
[lint]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724546
[linux]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724628
[mac]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724639
[managed]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724750
[native-linux]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152372446785
[native-mac]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152372446697
[native-win]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152372446863
[pzl]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724526
[status]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152389614447
[trace]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366646763
[wasm]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152372446716
[web]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724692
[windows]: https://github.com/donfuldauer/fineprint/actions/runs/49493794786/job/152366724584
