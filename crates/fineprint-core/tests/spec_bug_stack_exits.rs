// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Spells and abilities as they leave the stack or are copied (REQ-CAST-002, REQ-CAST-003; CR
//! 716.3d, 702.34a, 707.10, 702.6e).
#[path = "spec_api_casting_leads_support.rs"]
mod support;
use fineprint_core::events::{GameEvent, Outcome};
use fineprint_core::permanent::AttachTarget;
use fineprint_core::zones::ZoneId;
use fineprint_dsl::card::{FaceKind, LayoutBehavior};
use serde_json::json;
use support::*;

mod adventure_exiled_without_resolving {
    use super::*;
    fn run(flashback: bool, fizzle: bool) -> Vec<String> {
        let spell = json!({"kind":"SPELL","abilityId":"j","targets":[target(0, of_type("Artifact"))],"effect":[gain(1)]});
        let mut probe = card("test.probe", "Creature", &["Elf"], "{0}", json!([]));
        let mut face = card("test.probe", "Sorcery", &[], "{0}", json!([spell]))
            .faces
            .remove(0);
        face.face_kind = FaceKind::Adventure;
        probe.faces.push(face);
        probe.layout = LayoutBehavior::Adventurer;
        let mut t = game(vec![
            probe.seal().unwrap(),
            card("test.mark", "Artifact", &["Clue"], "{0}", json!([])),
            console(&[
                (
                    "grant",
                    json!([change(
                        "6",
                        within(
                            "GRAVEYARD",
                            json!({"pred":"HAS_SUBTYPE","value":{"name":"Elf"}})
                        ),
                        json!({"op":"ADD_KEYWORD","keyword":"FLASHBACK","params":{"cost":[mana("{0}")]}})
                    )]),
                ),
                (
                    "kill",
                    json!([{"op":"DESTROY","objects":within("BATTLEFIELD",
            json!({"pred":"HAS_SUBTYPE","value":{"name":"Clue"}}))}]),
                ),
            ]),
        ]);
        let mark = field(&mut t, "test.mark");
        let c = field(&mut t, CONSOLE);
        let it = if flashback {
            put(&mut t, "test.probe", ZoneId::Graveyard(P1), P1)
        } else {
            in_hand(&mut t, "test.probe")
        };
        if flashback {
            respond_with(&mut t, c, "grant");
        }
        let life = t.life(1);
        let a = actions(&t)
            .into_iter()
            .find(|a| matches!(a, R::InitiateCast{object,face_index:1,..} if *object==it))
            .unwrap_or_else(|| panic!("{:?}", actions(&t)));
        println!("{a:?}");
        submit(&mut t, a);
        for _ in 0..5 {
            let q = t.request();
            if q.choice_type == fineprint_core::choice::ChoiceType::ChooseTargets {
                break;
            }
            submit(&mut t, reply(&q, true));
        }
        choose_targets(&mut t, &[mark]);
        finish(&mut t);
        if fizzle {
            respond_with(&mut t, c, "kill");
        }
        settle(&mut t);
        assert_eq!(t.life(1), life + if fizzle { -1 } else { 1 });
        match find(&t, "exile", "test.probe") {
            Some(o) => modes(&t, o),
            None => vec!["not exiled".into()],
        }
    }
    #[test]
    fn resolved_from_hand_allows_the_creature() {
        assert_eq!(run(false, false), ["NORMAL"]);
    }
    #[test]
    fn fizzled_from_hand_goes_to_the_graveyard() {
        assert_eq!(run(false, true), ["not exiled"]);
    }
    #[test]
    fn flashback_that_did_not_resolve_allows_no_cast() {
        assert_eq!(run(true, true), Vec::<String>::new());
    }
}

mod copied_equip_luminary_ability {
    use super::*;
    /// CR 707.10, 702.6e. A copy of "equip luminary" attaches the Equipment too.
    fn run(copy: bool) -> bool {
        let gear = |id: &str| {
            card(
                id,
                "Artifact",
                &["Equipment"],
                "{0}",
                json!([keyword(
                    "special",
                    "EQUIP",
                    json!({"cost":[mana("{1}")],"luminary":true})
                )]),
            )
        };
        let mut lum = card("test.luminary", "Luminary", &[], "{0}", json!([]));
        lum.faces[0].loyalty = Some(4);
        let mut lum2 = card("test.luminary2", "Luminary", &[], "{0}", json!([]));
        lum2.faces[0].loyalty = Some(4);
        let mut fork = activated(
            "fork",
            json!([{"cost":"PAY_LIFE","amount":lit(1)}]),
            json!([{"op":"COPY_SPELL_OR_ABILITY","objects":{"ref":"TARGET","slot":0},"newTargets":true}]),
        );
        fork["targets"] = json!([target(0, json!({"zones":["STACK"]}))]);
        let mut t = game(vec![
            gear("test.gear"),
            lum.seal().unwrap(),
            lum2.seal().unwrap(),
            card("test.fork", "Artifact", &[], "{0}", json!([fork])),
        ]);
        let mut lums = vec![];
        for id in ["test.luminary", "test.luminary2"] {
            let l = in_hand(&mut t, id);
            cast(&mut t, l, "NORMAL");
            complete(&mut t);
            lums.push(found(&t, "battlefield", id));
        }
        let g = field(&mut t, "test.gear");
        let f = field(&mut t, "test.fork");
        pool(&mut t, units(1, &[]));
        activate(&mut t, g, "special");
        for _ in 0..5 {
            let q = t.request();
            if q.choice_type == fineprint_core::choice::ChoiceType::ChooseTargets {
                break;
            }
            submit(&mut t, reply(&q, true));
        }
        choose_targets(&mut t, &[lums[0]]);
        finish(&mut t);
        assert_eq!(stack(&t), 1);
        let until = usize::from(copy);
        if copy {
            activate(&mut t, f, "fork");
        }
        let mut attached = vec![];
        for _ in 0..40 {
            if stack(&t) == until && has_priority(&t) {
                break;
            }
            let q = t.request();
            let a = if has_priority(&t) {
                R::PassPriority
            } else {
                reply(&q, true)
            };
            for e in submit(&mut t, a).events {
                if let GameEvent::Attach { attachment, target } = e.instance.event()
                    && *attachment == g
                    && matches!(e.outcome, Outcome::Attached { .. })
                {
                    attached.push(*target);
                }
            }
        }
        // With `copy`, only the fork and the copy have resolved; the original is still on the stack.
        assert_eq!(stack(&t), until);
        attached == [AttachTarget::Permanent(lums[0])]
    }
    #[test]
    fn the_original_attaches() {
        assert!(run(false));
    }
    #[test]
    fn the_copy_attaches() {
        assert!(run(true));
    }
}
