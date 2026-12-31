// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Live game seams: restarting the game, token copies, shortcuts and restored saves
//! (REQ-TURN-003, REQ-CAST-003, REQ-API-002, REQ-ING-008, REQ-NFR-006; CR 728.2, 903.3,
//! 400.11a, 707.9b, 724.5, 733.2a).
#[path = "spec_api_checkpoint_live_support.rs"]
mod live;
use live::*;

mod restart_keeps_leaders {
    use super::*;
    use fineprint_core::format::preset;
    use live::hand::support::{COLORLESS_2_2, def};

    #[test]
    fn leader_after_restart() {
        let mut lead = card(
            "test.lead",
            "Creature",
            &[],
            "{0}",
            json!([button("restart", json!([turn("restart_game", json!({}))]))]),
        );
        lead.faces[0].supertypes = vec!["Legendary".into()];
        lead.color_identity = def(COLORLESS_2_2).color_identity;
        let lead = lead.seal().unwrap();
        let mut rock = card("test.rock", "Artifact", &[], "{9}", json!([]));
        rock.color_identity = def(COLORLESS_2_2).color_identity;
        let rock = rock.seal().unwrap();
        let mut engine = RulesEngine::new();
        let r = engine.register_card_definitions(vec![lead, rock]);
        assert!(r.rejected.is_empty(), "{r:?}");
        let mut format = preset("leader").unwrap();
        format.banlist_ref = None;
        format.deck.max_copies = 100;
        let mut d = deck(&[("test.lead", 1), ("test.rock", 99)]);
        d.command_zone = vec!["test.lead".into()];
        let mut config = config_with(format, vec![d; 2]);
        config.starting_player = Some(P1);
        let session = start(&mut engine, config, 3);
        let mut t = Table {
            engine,
            session,
            asked: vec![],
            accept: true,
        };
        t.advance_to(1, "MAIN");
        let command = |t: &Table| {
            t.view()["zones"]["command"]
                .to_string()
                .matches("\"cardDefId\":\"test.lead\"")
                .count()
        };
        assert_eq!(command(&t), 2, "setup: {}", t.view()["zones"]["command"]);
        t.act("test.lead", None);
        t.begin("test.lead", Some("restart"));
        for _ in 0..10 {
            if t.stack_len() == 0 {
                break;
            }
            t.step();
        }
        t.advance_to(1, "MAIN");
        assert_eq!(t.count("battlefield", "test.lead"), 0, "setup: restarted");
        let lib = t.view()["zones"]["libraries"]
            .to_string()
            .matches("\"cardDefId\":\"test.lead\"")
            .count();
        assert_eq!(
            command(&t),
            2,
            "leaders in the command zone (in libraries: {lib})"
        );
    }
}

mod restart_keeps_the_sideboard {
    use super::*;
    use fineprint_core::choice::AllowedValues;

    fn run(restart: bool) {
        let mut engine = RulesEngine::new();
        let cards = vec![
            console(vec![
                button("restart", json!([turn("restart_game", json!({}))])),
                button(
                    "take",
                    json!([native("native.outside.take", json!({"mandatory": true}))]),
                ),
            ]),
            card("test.side_relic", "Artifact", &[], "{0}", json!([])),
        ];
        let r = engine.register_card_definitions(cards);
        assert!(r.rejected.is_empty(), "{r:?}");
        let mut config = cfg();
        config.format.banlist_ref = None;
        config.format.deck.min_main = 1;
        config.format.deck.max_copies = 100;
        config.format.deck.max_main = Some(100);
        config.format.deck.max_sideboard = 10;
        config.format.starting_hand_size = 3;
        config.starting_player = Some(P1);
        let mut d = deck(&[(CONSOLE, 14)]);
        d.sideboard = deck(&[("test.side_relic", 2)]).main;
        config.decks = vec![d; 2];
        let session = start(&mut engine, config, 7);
        let mut t = Table {
            engine,
            session,
            asked: vec![],
            accept: true,
        };
        t.advance_to(1, "MAIN");
        t.act(CONSOLE, None);
        if restart {
            t.begin(CONSOLE, Some("restart"));
            for _ in 0..10 {
                if t.stack_len() == 0 {
                    break;
                }
                t.step();
            }
            t.advance_to(1, "MAIN");
            assert_eq!(t.count("battlefield", CONSOLE), 0, "setup: restarted");
            t.act(CONSOLE, None);
        }
        open_action(&mut t, "take");
        for _ in 0..20 {
            if let ChoicePayload::ChooseOptionOrValue {
                allowed: AllowedValues::Texts(x),
                ..
            } = t.request().payload
            {
                assert_eq!(x.len(), 2, "{x:?}");
                return;
            }
            if t.stack_len() == 0 && has_priority(&t) {
                break;
            }
            t.step();
        }
        panic!("no card outside the game was offered (restart: {restart})");
    }
    #[test]
    fn the_sideboard_is_offered() {
        run(false);
    }
    #[test]
    fn the_sideboard_is_offered_after_a_restart() {
        run(true);
    }
}

mod token_copy_keeps_every_name {
    use super::*;
    use fineprint_dsl::card::{FaceKind, LayoutBehavior};

    fn count(name: &str) -> Value {
        json!({"op":"GAIN_LIFE","player":you(),"amount":{"COUNT":{"zones":["BATTLEFIELD"],
        "pred":"HAS_NAME","value":{"name":name}}}})
    }
    fn thing(double: bool) -> CardDefinitionDSL {
        let mut c = card("test.thing", "Artifact", &["Equipment"], "{0}", json!([]));
        if double {
            let mut back = c.faces[0].clone();
            back.face_kind = FaceKind::Back;
            back.name = "test.back".into();
            back.mana_cost = None;
            c.layout = LayoutBehavior::DfcNonmodal;
            c.faces.push(back);
        }
        c.seal().unwrap()
    }
    fn run(double: bool) -> (i64, i64) {
        let eq = json!({"zones":["BATTLEFIELD"],"pred":"HAS_SUBTYPE","value":{"name":"Equipment"}});
        let buttons = vec![
            button(
                "mk",
                json!([{"op":"CREATE_COPY_TOKEN","of":eq,
            "except":{"names":["test.first","test.second"]}}]),
            ),
            button("one", json!([count("test.first")])),
            button("two", json!([count("test.second")])),
        ];
        let mut t = staged_with(2, buttons, vec![thing(double)]);
        t.act("test.thing", None);
        press(&mut t, "mk", &[]);
        let a = t.life(1);
        press(&mut t, "one", &[]);
        let b = t.life(1);
        press(&mut t, "two", &[]);
        (b - a, t.life(1) - b)
    }
    #[test]
    fn single_faced() {
        assert_eq!(run(false), (1, 1));
    }
    #[test]
    fn double_faced() {
        assert_eq!(run(true), (1, 1));
    }
}

mod shortcut_under_player_control {
    use super::*;
    #[test]
    fn somebody_can_propose_when_it_is_offered() {
        let mut t = staged(
            2,
            vec![button(
                "ctl",
                json!([turn("control_player", json!({"player": 2}))]),
            )],
        );
        // Control: P1 can propose in the own turn.
        let own = plain_fork(&mut t);
        assert!(
            t.engine
                .propose_shortcut(own, P1, vec![(P1, R::PassPriority)])
                .is_ok()
        );
        press(&mut t, "ctl", &[]);
        for _ in 0..200 {
            if t.view()["turnInfo"]["turnNumber"] == 2 && has_priority(&t) {
                break;
            }
            t.step();
        }
        let q = t.request();
        assert_eq!(t.view()["turnInfo"]["turnNumber"], 2);
        assert_eq!(q.chooser, P1, "P1 answers for P2");
        let ChoicePayload::PriorityAction {
            can_propose_shortcut,
            ..
        } = q.payload
        else {
            panic!()
        };
        assert!(can_propose_shortcut);
        let mut out = vec![];
        for proposer in [P1, P2] {
            for first in [P1, P2] {
                let s = plain_fork(&mut t);
                let r = t
                    .engine
                    .propose_shortcut(s, proposer, vec![(first, R::PassPriority)]);
                out.push((proposer, first, r.map(|_| ()).map_err(|e| e.to_string())));
            }
        }
        // P1 may answer the same request with a plain pass.
        let s = plain_fork(&mut t);
        within(&mut t, s, |t| t.answer(R::PassPriority));
        assert!(
            out.iter().any(|(_, _, r)| r.is_ok()),
            "offered, but refused for all: {out:?}"
        );
    }
}

mod restored_cost_limit {
    use super::*;

    const MANY: &str = "test.many";
    fn many(n: usize) -> CardDefinitionDSL {
        let cost: Vec<Value> = (0..n)
            .map(|_| json!({"cost":"DISCARD","count":lit(1),"selector":{"zones":["HAND"]}}))
            .collect();
        card(
            MANY,
            "Artifact",
            &[],
            "{0}",
            json!([{"kind":"ACTIVATED","abilityId":"many","cost":cost,"effect":[gain(1)]}]),
        )
    }
    fn edited(saved: &[u8], def: &CardDefinitionDSL) -> Vec<u8> {
        let mut body: Value = rmp_serde::from_slice(&saved[..saved.len() - 32]).unwrap();
        let mut hits = 0;
        for c in body["cards"].as_array_mut().unwrap() {
            let v: Value = serde_json::from_str(c.as_str().unwrap()).unwrap();
            if v["cardDefId"] == MANY {
                *c = json!(String::from_utf8(def.to_canonical_json().unwrap()).unwrap());
                hits += 1;
            }
        }
        assert_eq!(hits, 1);
        let mut out = rmp_serde::to_vec_named(&body).unwrap();
        let hash = fineprint_base::hash::sha256(&out);
        out.extend_from_slice(hash.as_bytes());
        out
    }
    #[test]
    fn a_definition_that_registration_refuses_is_refused() {
        let mut t = staged_with(2, vec![button("life", json!([gain(1)]))], vec![many(1)]);
        t.act(MANY, None);
        let saved = bytes(&t.engine, t.session);
        // The honest save restores, re-encoded too.
        assert!(
            t.engine
                .deserialize_state(&edited(&saved, &many(1)))
                .is_ok()
        );
        let mut got = vec![];
        for n in [65, 1000, 4000] {
            let bad = many(n);
            let r = t.engine.deserialize_state(&edited(&saved, &bad));
            got.push((n, r.is_ok()));
        }
        assert!(got.iter().all(|(_, ok)| !ok), "accepted: {got:?}");
    }
}
