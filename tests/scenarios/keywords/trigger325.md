# Triggered and static keyword scenarios for #325

Run the live scripts with `cargo xtask pzl tests/scenarios/keywords/trigger325_*.pzl`.
Each row gives the filename suffixes and related host tests in
`api::host::trigger_keywords::tests`. These scripts use normal priority,
payment, combat and resolution with synthetic definitions.

| Suffixes | Observations | Related host test |
| --- | --- | --- |
| normal, infect, toxic, combined | Two damage with lifelink. Compare defender life and poison, including a second-seat attacker with both poison sources. | `req_dsl_014_damage_keywords_use_lki_once` |
| wither, both | The blocker receives two counters even with both keywords. Its evaluated toughness remains three. | `req_dsl_014_damage_keywords_use_lki_once` |
| persist, undying and their once controls | Combat death returns the creature with the appropriate counter unless it already had that counter at death. | `req_dsl_014_persist_and_undying_follow_only_the_dead_card` |
| affinity, modular | One mana casts a two-mana spell with a matching permanent. Modular supplies two counters on entry. | `req_dsl_014_affinity_and_modular_in_the_stack_zone` |
| changeling, devoid | The resolved creature has the complete creature subtype set or is colorless despite a green mana cost. | `req_layer_001_cdas_apply_in_multiple_zones` |
| storm, storm_positive | With zero or one earlier spell, the original resolves once and storm supplies zero or one additional resolutions. | `req_dsl_014_storm_captures_count_and_copy_ceases` |
| cascade, cascade_positive, cascade_decline | Empty library, accepting the hit below a more expensive card, and declining the hit. | `req_dsl_014_cascade_exiles_prefix_and_casts_without_mana` |
| increment, increment_positive | A one-mana cast ties both stats. A two-mana cast exceeds them and grants one counter. | `req_dsl_014_increment_reads_actual_spending` |
| evolve, evolve_equal | A larger entering creature grants one counter. Equal stats grant none. | Live scripts drive both entries. |
