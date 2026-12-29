// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Which players a rule names (#491), the triggers that keep a Saga (#464) and the amount of a
//! resolved cost change (#405), on the live host: REQ-DSL-010, REQ-DSL-013, REQ-SBA-001.
use super::super::test_support::{P1, P2, defs};
use super::environment::context;
use super::host_tests::{with_choices, world};
use super::*;
use crate::designations::DesignationHost;
use crate::effects::StateHost;
use crate::interp::Referent;
use crate::layers::RuleEntry;
use crate::permanent::AttachTarget;
use crate::sandbox::SandboxCommand;
use crate::triggers::{PendingTrigger, TriggerOrigin, WaitingTrigger};
use fineprint_dsl::ability::{RuleKind, TriggeredAbilityAST};
use serde_json::{Value, json};

fn decode<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("decodes")
}

/// Puts a card with these types, subtypes and abilities onto the battlefield.
fn create(
    w: &mut World,
    owner: PlayerId,
    types: &[&str],
    subtypes: &[&str],
    abilities: Value,
) -> ObjectId {
    let card = w.game.issue_card_id().expect("card");
    let mut def = defs().remove(0);
    let words = |all: &[&str]| all.iter().map(|t| (*t).to_owned()).collect();
    def.faces[0].card_types = words(types);
    def.faces[0].subtypes = words(subtypes);
    def.faces[0].abilities = decode(abilities);
    Arc::make_mut(&mut w.defs).insert(card, def);
    let id = w
        .zones
        .create_object(
            &mut w.ids,
            card,
            owner,
            MoveRequest::new(ZoneKind::Battlefield),
        )
        .expect("object");
    w.game
        .stamp_object(id, crate::layers::StampReason::EntersZone)
        .expect("stamp");
    w.permanents.enter(id, owner, 1).expect("enters");
    id
}

fn creatures() -> Value {
    json!({"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"})
}

/// Each way to write `players`, and whether the rule of a source of P1 then binds P1 and P2.
fn selections() -> [(Option<Value>, [bool; 2]); 4] {
    [
        (None, [true, true]),
        (Some(json!({"players":"ALL_PLAYERS"})), [true, true]),
        (Some(json!({"ref":"CONTROLLER"})), [true, false]),
        (Some(json!({"ref":"EACH_OPPONENT"})), [false, true]),
    ]
}

/// P1 has a source with `rule` for these `players`, and each player has a creature.
fn ruled(rule: &Value, players: &Option<Value>) -> (World, ObjectId, [ObjectId; 2]) {
    let (mut w, _) = world(0, 0);
    w.permanents = Permanents::new();
    w.zones = Zones::new(w.game.turn_order(), Default::default());
    let mut rule = rule.clone();
    rule["type"] = json!("RULE");
    if let Some(players) = players {
        rule["players"] = players.clone();
    }
    let ability = json!([{"kind":"STATIC","abilityId":"law","effects":[rule]}]);
    let law = create(&mut w, P1, &["Enchantment"], &[], ability);
    let owned = [P1, P2].map(|p| create(&mut w, p, &["Creature"], &[], json!([])));
    (w, law, owned)
}

/// REQ-DSL-013; CR 101.2: a ban on transforming binds the permanents of the players it names.
#[test]
fn req_dsl_013_transform_ban_binds_the_named_players() {
    let rule = json!({"kind":"PROHIBITION","action":"TRANSFORM","objects":creatures()});
    for (players, bound) in selections() {
        let (w, _, owned) = ruled(&rule, &players);
        let banned = owned.map(|id| w.flip_prohibited(id));
        assert_eq!(banned, bound, "{players:?}");
    }
}

/// REQ-DSL-013; CR 702.16c-d: a rule about attachments binds those that the named players control.
#[test]
fn req_dsl_013_attachment_rule_binds_the_named_players() {
    let rule = json!({"kind":"SBA_RULE","rule":"PROTECTION","host":creatures()});
    for (players, bound) in selections() {
        let (mut w, _, [host, _]) = ruled(&rule, &players);
        let gear = [P1, P2].map(|p| create(&mut w, p, &["Artifact"], &["Equipment"], json!([])));
        let banned = gear.map(|id| !w.attachment_rules_allow(id, AttachTarget::Permanent(host)));
        assert_eq!(banned, bound, "{players:?}");
    }
}

/// REQ-DSL-013; CR 115.1, 601.2c: a targeting ban binds the named players as they target.
#[test]
fn req_dsl_013_targeting_ban_binds_the_named_players() {
    let rule = json!({"kind":"TARGETING_RULE","keyword":"OTHER","objects":creatures()});
    let slot = decode(json!({"slot":0,"min":1,"max":1,"selector":creatures()}));
    for (players, bound) in selections() {
        let (w, law, owned) = ruled(&rule, &players);
        for (p, banned) in [(P1, bound[0]), (P2, bound[1])] {
            let legal = w.candidates(&context(p, law), &slot);
            for id in owned {
                let offered = legal.contains(&crate::choice::ChoiceTarget::Object(id));
                assert_eq!(offered, !banned, "{players:?} {p:?}");
            }
        }
    }
}

/// REQ-SBA-001; CR 704.5s: only a triggered chapter ability keeps the Saga, not another triggered
/// ability with the same id, whether it waits or is on the stack.
#[test]
fn req_sba_001_only_a_chapter_trigger_keeps_the_saga() {
    let draw = json!([{"op":"DRAW","player":{"ref":"CONTROLLER"},"count":{"LITERAL":1}}]);
    let chapter = json!({"kind":"TRIGGERED","abilityId":"same","effect":draw,
        "trigger":{"mode":"EVENT","event":{"kind":"COUNTERS_PUT","subject":{"ref":"SELF"},
            "filters":{"chapter":1}}}});
    let other = json!({"kind":"TRIGGERED","abilityId":"same","effect":draw,
        "trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED"}}});
    let (mut w, _) = world(0, 0);
    let saga = create(
        &mut w,
        P1,
        &["Enchantment"],
        &["Saga"],
        json!([chapter, other]),
    );
    for (ability, keeps) in [(&chapter, true), (&other, false)] {
        let mut ability = ability.clone();
        ability.as_object_mut().expect("object").remove("kind");
        let ability: TriggeredAbilityAST = decode(ability);
        let waiting = WaitingTrigger {
            source: saga,
            controller: P1,
            ability_id: "same".into(),
            look_back: None,
            event_indices: Vec::new(),
            bindings: BTreeMap::new(),
        };
        let trigger = PendingTrigger::from_waiting(waiting, &ability, TriggerOrigin::Event);
        let mut waits = w.clone();
        waits.play.waiting.push((trigger.clone(), ability.clone()));
        waits.refresh_chapters();
        assert_eq!(waits.sba_env.saga_final_chapter.get(&saga), Some(&1));
        assert_eq!(waits.sba_env.chapter_pending.contains(&saga), keeps);
        let mut stacked = w.clone();
        let id = stacked.ids.issue().expect("id");
        stacked.play.stack.push(crate::resolve::StackEntry {
            id,
            controller: P1,
            owner: P1,
            source: Some(saga),
            kind: crate::resolve::EntryKind::Triggered(trigger),
            targets: vec![],
            has_intervening_if: false,
            instructions: ability.effect.clone(),
        });
        stacked.refresh_chapters();
        assert_eq!(stacked.sba_env.chapter_pending.contains(&saga), keeps);
    }
}

/// The amount of the last rule of `kind`, as it is stored.
fn amount(w: &World, kind: RuleKind) -> Value {
    let rules = w.live_rules().expect("rules");
    let entry: &RuleEntry = rules.entries(kind).last().expect("rule");
    entry.modification.params["genericAmount"].clone()
}

/// REQ-DSL-010; CR 608.2h, 611.2a: the amount of a resolved or injected cost change is worked out
/// once, so a later board doesn't change it; that of a static ability stays live.
#[test]
fn req_dsl_010_resolved_cost_amount_is_fixed_when_applied() {
    let count = json!({"COUNT":creatures()});
    let power = json!({"ATTR":{"ref":"TARGET","slot":0,"attr":"POWER"}});
    for (kind, name) in [
        (RuleKind::CostIncrease, "COST_INCREASE"),
        (RuleKind::CostReduction, "COST_REDUCTION"),
    ] {
        for (written, expected) in [(&count, 2), (&power, 2), (&json!("X"), 3)] {
            let (w, source, [_, target]) = ruled(
                &json!({"kind":"PROHIBITION","action":"TRANSFORM","objects":creatures()}),
                &None,
            );
            let fixed = json!({"LITERAL":expected});
            let node = json!({"type":"RULE","kind":name,"players":{"players":"ALL_PLAYERS"},
                "objects":{"zones":["STACK"]},"genericAmount":written});
            let i = decode(json!({"op":"CREATE_CONTINUOUS_EFFECT",
                "duration":{"kind":"PERMANENT"},"effects":[node]}));
            with_choices(w.clone(), |w, c| {
                let mut ctx = context(P1, source);
                ctx.targets = vec![Some(Referent::Object(target))];
                ctx.x = Some(3);
                w.instruction(c, &ctx, &i).expect("resolves");
                assert_eq!(amount(w, kind), fixed, "{written}");
                create(w, P1, &["Creature"], &[], json!([]));
                w.permanents.leave(target).expect("leaves");
                assert_eq!(amount(w, kind), fixed, "{written}");
            });
            if *written == count {
                let mut w = w;
                w.edit_components(&SandboxCommand::InjectContinuousEffect {
                    node,
                    controller: P1,
                    source: Some(source),
                })
                .expect("injected");
                create(&mut w, P1, &["Creature"], &[], json!([]));
                assert_eq!(amount(&w, kind), fixed, "injected");
            }
        }
        let rule = json!({"kind":name,"objects":{"zones":["STACK"]},"genericAmount":count});
        let (w, _, _) = ruled(&rule, &None);
        assert_eq!(amount(&w, kind), count, "a static amount stays live");
    }
}

/// REQ-DSL-003; CR 702.95b, 702.95e: a pair ends as soon as the partner has gone, so what
/// `ATTR` reads through it is 0 and not the last known information.
#[test]
fn req_dsl_003_a_partner_that_has_gone_is_not_read() {
    for effect_moves_it in [false, true] {
        let (mut w, _) = world(0, 0);
        let [one, two] = [P1, P1].map(|p| create(&mut w, p, &["Creature"], &["Fox"], json!([])));
        for (id, other) in [(one, two), (two, one)] {
            let link = format!("{}:{}", P1.get(), other.get());
            w.set_object_designation(
                id,
                super::designation::PAIRED,
                Some(crate::state::DesignationValue::Text(link)),
            );
        }
        let gained = with_choices(w, move |w, c| {
            let mut ctx = context(P1, one);
            ctx.targets = vec![Some(Referent::Object(two))];
            let read = decode(json!({"op":"GAIN_LIFE","player":{"ref":"CONTROLLER"},
                "amount":{"ATTR":{"ref":"LINKED","linkId":"PAIRED","attr":"POWER"}}}));
            let leave = decode(json!({"op":"MOVE","objects":{"ref":"TARGET","slot":0},
                "toZone":"GRAVEYARD"}));
            let life = |w: &World| w.game.player(P1).expect("player").life();
            let before = life(w);
            w.instruction(c, &ctx, &read).expect("read");
            let there = life(w) - before;
            if effect_moves_it {
                let log = w.events.log().len();
                w.play.hooks.flow.begin_resolution(log);
            }
            w.instruction(c, &ctx, &leave).expect("moves");
            w.instruction(c, &ctx, &read).expect("read");
            (there, life(w) - before - there)
        });
        assert_eq!(gained, (2, 0));
    }
}
