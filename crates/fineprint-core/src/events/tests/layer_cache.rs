// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// REQ-LAYER-001, REQ-LAYER-005, REQ-NFR-006. Make every observed input change
// a visible characteristic to detect stale hits even when object identity survives.
use super::*;
use crate::layers::{LayerCache, LayerInputs, MatchContext, ObjectBase, evaluate_all};
use crate::state::{DesignationValue, GameEnvironment, ObjectWorld};
use fineprint_dsl::card::ValueExpressionAST;
use fineprint_dsl::expr::ObjectSelectorAST;

struct Live<'a>(&'a World);

impl ObjectWorld for Live<'_> {
    fn layer_inputs(&self) -> Option<LayerInputs<'_>> {
        Some((&self.0.zones, &self.0.permanents, self.0.events.markers()))
    }
    fn objects(&self) -> Vec<ObjectId> {
        self.0.zones.all_object_ids()
    }
    fn base(&self, id: ObjectId) -> Option<ObjectBase> {
        let w = self.0;
        let record = w.zones.object(id)?;
        let permanent = w.permanents.get(id);
        let mut base = chars("sample");
        let power = i64::from(permanent.is_some_and(|x| x.status().tapped))
            + i64::from(permanent.is_some_and(|x| x.designation("sample").is_some()))
            + i64::from(w.permanents.attached_to(id).is_some());
        base.power = Some(ValueExpressionAST::Literal(power));
        base.toughness = Some(ValueExpressionAST::Literal(1));
        Some(ObjectBase {
            characteristics: base,
            controller: permanent
                .map(|x| x.controller())
                .or_else(|| record.rules_controller()),
            on_battlefield: permanent.is_some(),
        })
    }
    fn counters(&self, id: ObjectId) -> BTreeMap<String, i64> {
        self.0.events.markers().counters(id)
    }
    fn matches(&self, _: &ObjectSelectorAST, _: &MatchContext<'_>) -> bool {
        false
    }
}

fn check(w: &World, cache: &mut LayerCache) {
    let board = Live(w);
    let env = GameEnvironment::new(&w.game, &board);
    let effects = w.game.effects();
    let full = evaluate_all(effects, &env).unwrap();
    assert_eq!(cache.evaluate_all(effects, &env).unwrap(), full);
    let version = cache.version();
    for (id, expected) in full {
        assert_eq!(cache.evaluate(effects, &env, id).unwrap(), expected);
    }
    assert_eq!(cache.version(), version);
}

#[test]
fn req_layer_001_req_nfr_006_all_mutation_orders_match_full() {
    // Factoradic enumeration visits every permutation of the six mutation families.
    let mut initial = World::new();
    let id = initial.create(1, 1, ZoneKind::Battlefield);
    let host = initial.create(2, 1, ZoneKind::Battlefield);
    let mut cache = LayerCache::new();
    for mut index in 0..720 {
        let mut w = initial.clone();
        check(&w, &mut cache);
        let mut remaining = vec![0, 1, 2, 3, 4, 5];
        while !remaining.is_empty() {
            let len = remaining.len();
            let mutation = remaining.remove(index % len);
            index /= len;
            let before = cache.version();
            match mutation {
                0 => {
                    w.create(3, 1, ZoneKind::Hand);
                }
                1 => w.permanents.set_controller(id, p(2), 1).unwrap(),
                2 => {
                    w.exec(GameEvent::AddCounters {
                        target: CounterTarget::Object(id),
                        kind: "+1/+1".to_owned(),
                        amount: 1,
                    })
                    .unwrap();
                }
                3 => w
                    .permanents
                    .attach(id, AttachTarget::Permanent(host))
                    .unwrap(),
                4 => w.permanents.set_tapped(id, true).unwrap(),
                _ => w
                    .permanents
                    .set_designation(id, "sample", DesignationValue::Flag)
                    .unwrap(),
            }
            check(&w, &mut cache);
            assert!(cache.version() > before);
        }
    }
}
