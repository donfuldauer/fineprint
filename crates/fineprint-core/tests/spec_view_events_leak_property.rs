// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! THE EVENT LEAK PROPERTY TEST (REQ-CORE-004, REQ-NET-001; REQ-NET-004), "as for views":
//! random domain-event batches redacted for every viewer of random component worlds, checked on
//! the JSON text AND the MessagePack bytes. Black-box: written from the FP-079 brief only
//! (requirement T-3).
//!
//! For every viewer in {Player 1, Player 2, Spectator}: (1) every `OBJ_<n>` names an object the
//! viewer may see (computed from `Knowledge::project` / the zones, not from the code under
//! test); (2) no `CARD_<n>`, cardDefId, name, definitionHash or memory token of any object;
//! (3) no ability id of a non-identified source, no designation of a hidden holder, no
//! engine-fault details, no `EFF_<n>` of a non-identified source; (4) other-viewer CardsDrawn /
//! LookedAtCards carry no id; (5) counts are true; (6) both decoders return the identical
//! value. Each output also equals the reference model of the brief's policy. A mutation check
//! proves the checker detects injected leaks.

#[path = "spec_view_events_support.rs"]
mod esupport;

use esupport::*;
use fineprint_base::ids::ObjectId;
use fineprint_core::view::{
    EngineDomainEvent, OmniscientEvent, Viewer, events_from_json, events_from_msgpack,
    events_to_json, events_to_msgpack, redact_events,
};
use serde_json::{Value, json};

/// Redacts, encodes and checks one batch for one viewer; returns the violations.
fn check_one(w: &World, batch: &[OmniscientEvent], v: Viewer) -> Vec<String> {
    let o = ev_oracle(w, v);
    let out = redact_events(&w.source(), batch, v).expect("redact_events");
    let mut bad = Vec::new();
    if out.len() != batch.len() {
        bad.push(format!("{} outputs for {} inputs", out.len(), batch.len()));
    }
    for (i, (inp, got)) in batch.iter().zip(&out).enumerate() {
        let want = model(&o, inp);
        if got != &want {
            bad.push(format!(
                "event {i}: got {got:?}, the brief's policy gives {want:?}"
            ));
        }
    }
    let json = events_to_json(&out).expect("events_to_json");
    let mp = events_to_msgpack(&out).expect("events_to_msgpack");
    // (6) round trips.
    if events_from_json(&json).as_ref() != Ok(&out) {
        bad.push("events_from_json(events_to_json(x)) != x".to_string());
    }
    if events_from_msgpack(&mp).as_ref() != Ok(&out) {
        bad.push("events_from_msgpack(events_to_msgpack(x)) != x".to_string());
    }
    let jv: Value = serde_json::from_str(&json).expect("json parses");
    let mv: Value = rmp_serde::from_slice(&mp).expect("msgpack parses as a generic value");
    bad.extend(check_events(&o, batch, &jv, json.as_bytes()));
    bad.extend(
        check_events(&o, batch, &mv, &mp)
            .into_iter()
            .map(|s| format!("msgpack: {s}")),
    );
    bad
}

/// REQ-CORE-004, REQ-NET-001, REQ-NET-004: the event leak property over at least 200 random
/// worlds (literal seeds) and random batches of every variant with ids drawn from every object
/// (hidden ones included) and unknown ids, for P1, P2 and the spectator.
#[test]
fn events_leak_property_random_worlds() {
    let mut paths = Paths::default();
    let mut worlds = 0u64;
    let mut events = 0usize;
    for seed in 0..240u64 {
        let w = random_world(seed, &mut paths);
        let mut g = Gen::new(seed.wrapping_mul(0x5851_F42D).wrapping_add(79));
        let n = N_VARIANTS + g.range(0, 30);
        let batch = rand_batch(&mut g, &w, n);
        let before = batch.clone();
        for v in w.viewers() {
            let bad = check_one(&w, &batch, v);
            assert!(bad.is_empty(), "world seed {seed} {v:?}: {bad:#?}");
        }
        assert_eq!(batch, before, "the input is unchanged");
        worlds += 1;
        events += n;
    }
    assert!(worlds >= 200, "at least 200 worlds: {worlds}");
    assert!(events >= 200 * N_VARIANTS);
    assert!(
        paths.face_down_permanent > 0 && paths.grant_look > 0 && paths.reveal_hand_to_one > 0,
        "hidden-information paths exercised: {paths:?}"
    );
}

/// REQ-CORE-004, REQ-NET-001: the hand-built fixture's batches, checked the same way.
#[test]
fn events_leak_property_fixture() {
    let fx = Fixture::new();
    let mut g = Gen::new(0x0FB0_0079);
    for _ in 0..40 {
        let n = N_VARIANTS + g.range(0, 20);
        let batch = rand_batch(&mut g, &fx.w, n);
        for v in Fixture::viewers() {
            let bad = check_one(&fx.w, &batch, v);
            assert!(bad.is_empty(), "fixture {v:?}: {bad:#?}");
        }
    }
}

/// Asserts the checker flags `mutated` in JSON and in MessagePack.
fn assert_flagged(o: &EvOracle, batch: &[OmniscientEvent], mutated: &Value, what: &str) {
    let text = serde_json::to_string(mutated).expect("json");
    assert!(
        !check_events(o, batch, mutated, text.as_bytes()).is_empty(),
        "mutation check (JSON): {what} must be detected"
    );
    let mp = rmp_serde::to_vec_named(mutated).expect("msgpack");
    let back: Value = rmp_serde::from_slice(&mp).expect("msgpack");
    assert!(
        !check_events(o, batch, &back, &mp).is_empty(),
        "mutation check (MessagePack): {what} must be detected"
    );
}

/// The mutation check (REQ-CORE-004): the checker is not vacuous. A correct encoding passes;
/// the same encoding with a hidden object's `OBJ_<n>`, a `CARD_<n>`, a cardDefId, an ability id
/// of a non-identified source, engine-fault details, an id in another viewer's CardsDrawn, or a
/// wrong count injected is flagged, in JSON and in MessagePack.
#[test]
fn events_leak_checker_detects_injected_leaks() {
    let mut paths = Paths::default();
    let mut applied = 0usize;
    for seed in 0..12u64 {
        let w = random_world(seed, &mut paths);
        let mut g = Gen::new(seed + 1000);
        let batch = rand_batch(&mut g, &w, N_VARIANTS);
        for v in w.viewers() {
            let o = ev_oracle(&w, v);
            let out: Vec<EngineDomainEvent> =
                redact_events(&w.source(), &batch, v).expect("redact_events");
            let json = events_to_json(&out).expect("json");
            let base: Value = serde_json::from_str(&json).expect("json");
            assert!(
                check_events(&o, &batch, &base, json.as_bytes()).is_empty(),
                "the correct encoding passes"
            );
            let idx = |ty: &str| {
                base.as_array()
                    .expect("array")
                    .iter()
                    .position(|e| e["type"] == json!(ty))
                    .expect("type present")
            };
            // A hidden object's OBJ id appended to a CostPaid list.
            let hidden: Vec<ObjectId> = o.all.difference(&o.visible).copied().collect();
            let h = hidden[0];
            let mut m = base.clone();
            m[idx("CostPaidEvent")]["objectIds"]
                .as_array_mut()
                .expect("array")
                .push(json!(ostr(h)));
            assert_flagged(&o, &batch, &m, "a hidden OBJ id in a list");
            // A hidden OBJ id as a scalar member.
            let mut m = base.clone();
            m[idx("TransformEvent")]["objectId"] = json!(ostr(h));
            assert_flagged(&o, &batch, &m, "a hidden OBJ id");
            // A CARD id and a cardDefId.
            let mut m = base.clone();
            m[idx("EngineFaultEvent")]["kind"] = json!("CARD_1");
            assert_flagged(&o, &batch, &m, "a CARD id");
            let mut m = base.clone();
            m[idx("EngineFaultEvent")]["details"] = json!(o.card_strings[0].clone());
            assert_flagged(&o, &batch, &m, "a card identity string");
            // Engine-fault details.
            let mut m = base.clone();
            m[idx("EngineFaultEvent")]["details"] = json!("x");
            assert_flagged(&o, &batch, &m, "engine-fault details");
            // The ability id of the TriggerPutOnStack (event 0) when its source is not
            // identified.
            if let OmniscientEvent::TriggerPutOnStack {
                source, ability_id, ..
            } = &batch[0]
                && !o.idf(*source)
            {
                let mut m = base.clone();
                m[0]["abilityId"] = json!(ability_id.clone());
                assert_flagged(&o, &batch, &m, "an ability id of a non-identified source");
                applied += 1;
            }
            // A wrong count.
            let mut m = base.clone();
            let c = idx("CardsDrawnEvent");
            m[c]["count"] = json!(m[c]["count"].as_u64().expect("count") + 1);
            assert_flagged(&o, &batch, &m, "a wrong count");
            // An id in another viewer's CardsDrawn (a visible id: only the rule catches it).
            if let OmniscientEvent::CardsDrawn { player, .. } = &batch[c]
                && o.player() != Some(*player)
                && let Some(vis) = o.visible.iter().next()
            {
                let mut m = base.clone();
                m[c]["objectIds"] = json!([ostr(*vis)]);
                assert_flagged(&o, &batch, &m, "an id in another viewer's CardsDrawn");
                applied += 1;
            }
            // Appended raw text in the encoding.
            let mut text = json.clone();
            text.push_str(&format!(" {}", ostr(h)));
            assert!(
                !check_events(&o, &batch, &base, text.as_bytes()).is_empty(),
                "a hidden OBJ id appended to the serialized text is detected"
            );
            applied += 7;
        }
    }
    assert!(applied >= 12 * 3 * 7, "mutations applied: {applied}");
}
