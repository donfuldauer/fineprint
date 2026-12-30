// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A replay loads with the definitions that the host registered, also one whose registration trial
//! failed (REQ-API-005; issue #478).

#[path = "spec_replay_dropped_definitions_support.rs"]
mod dropped;

use dropped::hand::card;
use dropped::hand::support::cfg;
use dropped::*;
use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::format::PolicyAction;
use fineprint_core::replay::{DriftEntry, load_replay_log};
use fineprint_dsl::card::CardDefinitionDSL;
use serde_json::json;

const FAULTY: &str = "test.faulty";
const FINE: &str = "test.fine";

/// The engine can't carry out this card: it keeps it as unsupported.
fn faulty(amount: i64) -> CardDefinitionDSL {
    let unknown = json!({"op": "NATIVE_EFFECT", "id": "native.nope", "version": 1, "params": {}});
    spell(FAULTY, json!([life("GAIN_LIFE", amount), unknown]))
}
fn fine(amount: i64) -> CardDefinitionDSL {
    spell(FINE, json!([life("GAIN_LIFE", amount)]))
}
fn defs() -> Vec<CardDefinitionDSL> {
    vec![faulty(1), fine(1)]
}
fn played() -> Game {
    let mut format = cfg().format;
    format.banlist_ref = None;
    format.deck.min_main = 1;
    format.deck.max_copies = 200;
    format.deck.max_main = Some(200);
    format.card_policy.on_unsupported = PolicyAction::Warn;
    let mut g = Game::on(Box::new(RulesEngine::new()), format, &defs(), 2, 20);
    let mut probe = RulesEngine::new();
    probe.register_card_definitions(defs());
    let faults = probe.get_card_support_report().into_iter();
    assert!(faults.flat_map(|r| r.faults).next().is_some(), "setup");
    g.play(FINE);
    g.step();
    let log = g.export();
    assert_ne!(
        log.header.definition_hashes[FAULTY],
        faulty(1).definition_hash,
        "setup: the engine keeps another definition than it was given"
    );
    g
}

/// REQ-API-005: with the original definitions the log loads on a new engine, on one that has them
/// already and on the engine of the match, at every prefix.
#[test]
fn req_api_005_a_lowered_definition_is_no_drift() {
    let mut g = played();
    let log = g.check();
    let mut again = RulesEngine::new();
    again.register_card_definitions(defs());
    for engine in [&mut again as &mut dyn IRulesEngine, &mut *g.e] {
        for _ in 0..2 {
            let r = load_replay_log(engine, &log, &defs(), None).unwrap();
            assert!(r.drift.is_empty(), "{}", r.drift);
            assert_eq!(r.applied_actions, log.actions.len());
            let s = r.session.unwrap();
            assert_eq!(engine.export_replay_log(s).unwrap(), log);
        }
    }
}

/// REQ-API-005: a card that really changed is still drift, whether or not the engine can carry it
/// out, and leaves the engine as it was.
#[test]
fn req_api_005_a_changed_card_is_drift() {
    let log = played().export();
    let vanilla = card(FAULTY, "Artifact", &[], "{0}", json!([]));
    let changed = [
        (FAULTY, vec![faulty(2), fine(1)]),
        (FAULTY, vec![vanilla, fine(1)]),
        (FINE, vec![faulty(1), fine(2)]),
    ];
    for (id, defs) in changed {
        let mut engine = RulesEngine::new();
        let r = load_replay_log(&mut engine, &log, &defs, None).unwrap();
        assert!(r.session.is_none());
        let [
            DriftEntry::DefinitionChanged {
                card_def_id,
                recorded,
                loaded,
            },
        ] = &r.drift.entries[..]
        else {
            panic!("{id}: {}", r.drift)
        };
        assert_eq!(card_def_id, id);
        assert_eq!(recorded, &log.header.definition_hashes[id]);
        assert_ne!(loaded, recorded);
        assert_untouched(&engine);
    }
}
