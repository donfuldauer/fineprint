// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! `RulesTraceEvent` (REQ-NET-004, debug builds and the `rules-trace` feature only): policy
//! row l of the FP-079 brief for P1, P2 and the spectator. Structure (layer names, tier names,
//! list lengths and order, loop grouping) is preserved; `effectId` is `EFF_<n>` iff the effect
//! has a source the viewer identifies, else `null`. Black-box: written from the brief only
//! (requirement T-6).

#![cfg(any(debug_assertions, feature = "rules-trace"))]

#[path = "spec_view_events_support.rs"]
mod esupport;

use esupport::*;
use fineprint_base::ids::{EffectId, ObjectId};
use fineprint_core::view::{
    EngineDomainEvent, OmniscientEvent, RulesTraceInput, TraceEffect, TraceLayerStep,
    TraceLayerStepView, TraceReplacementChoice, TraceReplacementChoiceView, Viewer,
    events_from_json, events_from_msgpack, events_to_json, events_to_msgpack, redact_events,
};
use serde_json::{Value, json};

fn eff(n: u64, source: Option<ObjectId>) -> TraceEffect {
    TraceEffect {
        effect: EffectId::new(n),
        source,
    }
}

fn e(n: u64) -> Option<String> {
    Some(estr(EffectId::new(n)))
}

/// The trace input: effect 1 from P1's face-down permanent (identified by P1 only), 2 with no
/// source, 3 from a face-up permanent (identified by all), 4 from a library card (hidden),
/// 5 from P2's hand card (P2 only; P1 knows it but cannot see it), 6 from an unknown id,
/// 7 from the face-down exile card P2 may look at, 8 from P2's face-down permanent P1 knows.
fn trace(fx: &Fixture) -> RulesTraceInput {
    RulesTraceInput {
        layer_order: vec![
            TraceLayerStep {
                layer: "TEST_LAYER_1".into(),
                effect: eff(1, Some(fx.bf1_down)),
            },
            TraceLayerStep {
                layer: "TEST_LAYER_4A".into(),
                effect: eff(2, None),
            },
            TraceLayerStep {
                layer: "TEST_LAYER_7C".into(),
                effect: eff(3, Some(fx.bf2_up)),
            },
            TraceLayerStep {
                layer: "TEST_LAYER_1".into(),
                effect: eff(4, Some(fx.l1)),
            },
        ],
        dependency_loops_resolved: vec![
            vec![
                eff(5, Some(fx.h2)),
                eff(3, Some(fx.bf2_up)),
                eff(6, Some(UNKNOWN_A)),
            ],
            vec![],
            vec![eff(8, Some(fx.bf2_down))],
        ],
        replacement_tier_choices: vec![
            TraceReplacementChoice {
                tier: "TEST_TIER_SELF".into(),
                effect: eff(7, Some(fx.ex_down)),
            },
            TraceReplacementChoice {
                tier: "TEST_TIER_OTHER".into(),
                effect: eff(2, None),
            },
        ],
    }
}

fn expected(p1: [bool; 8]) -> EngineDomainEvent {
    // shown[n-1]: whether effect n is shown.
    let s = |n: u64| -> Option<String> { if p1[(n - 1) as usize] { e(n) } else { None } };
    EngineDomainEvent::RulesTrace {
        layer_order: vec![
            TraceLayerStepView {
                layer: "TEST_LAYER_1".into(),
                effect_id: s(1),
            },
            TraceLayerStepView {
                layer: "TEST_LAYER_4A".into(),
                effect_id: s(2),
            },
            TraceLayerStepView {
                layer: "TEST_LAYER_7C".into(),
                effect_id: s(3),
            },
            TraceLayerStepView {
                layer: "TEST_LAYER_1".into(),
                effect_id: s(4),
            },
        ],
        dependency_loops_resolved: vec![vec![s(5), s(3), s(6)], vec![], vec![s(8)]],
        replacement_tier_choices: vec![
            TraceReplacementChoiceView {
                tier: "TEST_TIER_SELF".into(),
                effect_id: s(7),
            },
            TraceReplacementChoiceView {
                tier: "TEST_TIER_OTHER".into(),
                effect_id: s(2),
            },
        ],
    }
}

/// REQ-NET-004 row l: the trace for P1, P2 and the spectator. Hidden source (library card,
/// another player's hand card, unknown id): null. No source: null. Identified source: shown
/// (face-down sources only to the viewers that identify them). Structure and loop grouping
/// preserved.
#[test]
fn events_trace_row_l_per_viewer() {
    let fx = Fixture::new();
    let input = OmniscientEvent::RulesTrace(trace(&fx));
    //             1      2      3     4      5      6      7      8
    let p1 = [true, false, true, false, false, false, false, true];
    let p2 = [false, false, true, false, true, false, true, true];
    let sp = [false, false, true, false, false, false, false, false];
    for (v, shown) in [
        (Viewer::Player(P1), p1),
        (Viewer::Player(P2), p2),
        (Viewer::Spectator, sp),
    ] {
        let out =
            redact_events(&fx.w.source(), std::slice::from_ref(&input), v).expect("redact_events");
        assert_eq!(out, vec![expected(shown)], "{v:?}");
        assert_eq!(out[0], model(&ev_oracle(&fx.w, v), &input), "{v:?} model");
        // Codecs.
        let json = events_to_json(&out).expect("json");
        let mp = events_to_msgpack(&out).expect("msgpack");
        assert_eq!(events_from_json(&json).expect("from_json"), out);
        assert_eq!(events_from_msgpack(&mp).expect("from_msgpack"), out);
        for (i, &s) in shown.iter().enumerate() {
            let tok = format!("\"EFF_{}\"", i + 1);
            assert_eq!(json.contains(&tok), s, "{v:?}: {tok} in JSON");
        }
        for id in fx.hidden() {
            assert!(!json.contains(&format!("\"{}\"", ostr(id))), "{v:?}");
        }
    }
}

/// REQ-NET-004: the JSON of a trace event: `type` `RulesTraceEvent` with exactly the members
/// `layerOrder`, `dependencyLoopsResolved`, `replacementTierChoices`; each step and choice has
/// `layer`/`tier` and `effectId` (null present, not omitted).
#[test]
fn events_trace_wire_shape() {
    let fx = Fixture::new();
    let out = redact_events(
        &fx.w.source(),
        &[OmniscientEvent::RulesTrace(trace(&fx))],
        Viewer::Spectator,
    )
    .expect("redact_events");
    let v: Value = serde_json::from_str(&events_to_json(&out).expect("json")).expect("parse");
    let ev = &v[0];
    assert_eq!(ev["type"], json!("RulesTraceEvent"));
    let keys: Vec<&str> = ev
        .as_object()
        .expect("obj")
        .keys()
        .map(String::as_str)
        .collect();
    let mut keys = keys;
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "dependencyLoopsResolved",
            "layerOrder",
            "replacementTierChoices",
            "type"
        ]
    );
    assert_eq!(
        ev["layerOrder"][1],
        json!({"layer": "TEST_LAYER_4A", "effectId": null})
    );
    assert_eq!(
        ev["layerOrder"][2],
        json!({"layer": "TEST_LAYER_7C", "effectId": "EFF_3"})
    );
    assert_eq!(
        ev["dependencyLoopsResolved"],
        json!([[null, "EFF_3", null], [], [null]])
    );
    assert_eq!(
        ev["replacementTierChoices"],
        json!([
            {"tier": "TEST_TIER_SELF", "effectId": null},
            {"tier": "TEST_TIER_OTHER", "effectId": null}
        ])
    );
}

/// REQ-NET-004: an empty trace keeps its (empty) structure; a trace in a mixed batch keeps its
/// position.
#[test]
fn events_trace_empty_and_in_batch() {
    let fx = Fixture::new();
    let empty = OmniscientEvent::RulesTrace(RulesTraceInput {
        layer_order: vec![],
        dependency_loops_resolved: vec![],
        replacement_tier_choices: vec![],
    });
    let batch = vec![
        OmniscientEvent::ShortcutApplied {
            player: P1,
            iterations: 2,
        },
        empty.clone(),
        OmniscientEvent::RulesTrace(trace(&fx)),
        OmniscientEvent::ShortcutApplied {
            player: P2,
            iterations: 3,
        },
    ];
    for v in Fixture::viewers() {
        let out = redact_events(&fx.w.source(), &batch, v).expect("redact_events");
        assert_eq!(out.len(), 4);
        assert_eq!(
            out[1],
            EngineDomainEvent::RulesTrace {
                layer_order: vec![],
                dependency_loops_resolved: vec![],
                replacement_tier_choices: vec![],
            }
        );
        assert_eq!(out[2], model(&ev_oracle(&fx.w, v), &batch[2]));
        assert!(matches!(out[0], EngineDomainEvent::ShortcutApplied { .. }));
        assert!(matches!(out[3], EngineDomainEvent::ShortcutApplied { .. }));
    }
}
