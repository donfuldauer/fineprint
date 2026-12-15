// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Unit tests of the monarch, the initiative, day/night, speed and the city's blessing, and the
//! designation invariants as deterministic property loops (REQ-SUB-003, REQ-EVENT-002,
//! REQ-CORE-006).

use super::test_host::{Host, dungeon, p, run};
use super::*;
use crate::choice::ChoiceError;
use crate::interp::EvalContext;
use crate::triggers::{EventField, SourcelessAbility, SourcelessKind};

// ---------------------------------------------------------------------------------------------
// Monarch (CR 726.2, CR 726.3)
// ---------------------------------------------------------------------------------------------

/// REQ-SUB-003, CR 726.1, CR 726.3: a player becomes the monarch from none.
#[test]
fn monarch_from_none() {
    let mut h = Host::new();
    assert!(become_monarch(&mut h, p(1)));
    assert_eq!(h.monarch, Some(p(1)));
    assert!(h.sourceless.is_registered(p(1), SourcelessKind::Monarch));
    assert_eq!(
        h.log,
        vec![DesignationChange::Monarch {
            from: None,
            to: p(1)
        }]
    );
    // The record comes after the setter.
    let set = h.calls.iter().position(|c| c.starts_with("set_monarch"));
    let rec = h.calls.iter().position(|c| c.starts_with("record"));
    assert!(set < rec);
}

/// REQ-SUB-003, REQ-EVENT-002, CR 726.3: a new monarch replaces the old one; the old one's
/// registration is removed.
#[test]
fn monarch_replaced() {
    let mut h = Host::new();
    become_monarch(&mut h, p(1));
    assert!(become_monarch(&mut h, p(2)));
    assert_eq!(h.monarch, Some(p(2)));
    assert!(!h.sourceless.is_registered(p(1), SourcelessKind::Monarch));
    assert!(h.sourceless.is_registered(p(2), SourcelessKind::Monarch));
    assert_eq!(
        h.log[1],
        DesignationChange::Monarch {
            from: Some(p(1)),
            to: p(2)
        }
    );
}

/// REQ-SUB-003, CR 726.3, CR 603.2e: becoming the monarch again changes nothing.
#[test]
fn monarch_repeat_is_noop() {
    let mut h = Host::new();
    become_monarch(&mut h, p(1));
    let before = h.clone();
    assert!(!become_monarch(&mut h, p(1)));
    assert_eq!(h, before);
}

/// REQ-SUB-003, REQ-EVENT-002, CR 726.2, CR 113.8: the end-step trigger fires only for the
/// monarch on their own end step, sourceless and controlled by the monarch.
#[test]
fn monarch_end_step_trigger_only_for_monarch() {
    let mut h = Host::new();
    assert!(monarch_end_step_trigger(&h, p(1)).is_none());
    become_monarch(&mut h, p(1));
    let t = monarch_end_step_trigger(&h, p(1)).expect("the monarch's end step");
    assert_eq!(t.controller, p(1));
    assert_eq!(t.source, None);
    assert_eq!(t.ability_id, SourcelessAbility::MonarchEndStep.ability_id());
    assert_eq!(t.bindings.get("player"), Some(&EventField::Player(p(1))));
    assert!(monarch_end_step_trigger(&h, p(2)).is_none());
}

/// REQ-SUB-003, CR 726.2: one combat-damage trigger per creature, in order, with the creature's
/// controller bound; none when the damaged player is not the monarch.
#[test]
fn monarch_combat_damage_triggers_per_creature() {
    let mut h = Host::new();
    become_monarch(&mut h, p(1));
    let ts = monarch_combat_damage_triggers(&h, p(1), &[p(2), p(2)]);
    assert_eq!(ts.len(), 2);
    for t in &ts {
        assert_eq!(t.controller, p(1));
        assert_eq!(t.source, None);
        assert_eq!(t.bindings.get("player"), Some(&EventField::Player(p(1))));
        assert_eq!(
            t.bindings.get("creatureController"),
            Some(&EventField::Player(p(2)))
        );
    }
    assert!(monarch_combat_damage_triggers(&h, p(2), &[p(1)]).is_empty());
}

/// REQ-SUB-003, CR 726.2: resolving the end-step trigger draws one card for that player;
/// resolving the combat-damage trigger makes the creature's controller the monarch.
#[test]
fn monarch_resolutions() {
    let mut h = Host::new();
    become_monarch(&mut h, p(1));
    let h2 = run(&h, &[], |h, ch| resolve_monarch_end_step(h, ch, p(1))).done();
    assert_eq!(h2.draws, vec![(p(1), 1)]);
    resolve_monarch_combat_damage(&mut h, p(2));
    assert_eq!(h.monarch, Some(p(2)));
}

// ---------------------------------------------------------------------------------------------
// Initiative (CR 727.2, CR 727.3, CR 727.5)
// ---------------------------------------------------------------------------------------------

/// REQ-SUB-003, CR 727.1, CR 727.2, CR 727.3: taking the initiative from none.
#[test]
fn initiative_take() {
    let mut h = Host::new();
    let t = take_initiative(&mut h, p(1)).expect("the taken trigger");
    assert_eq!(h.initiative, Some(p(1)));
    assert!(h.sourceless.is_registered(p(1), SourcelessKind::Initiative));
    assert_eq!(t.controller, p(1));
    assert_eq!(t.source, None);
    assert_eq!(
        t.ability_id,
        SourcelessAbility::InitiativeTaken.ability_id()
    );
    assert_eq!(
        h.log,
        vec![DesignationChange::InitiativeTaken {
            from: None,
            to: p(1)
        }]
    );
}

/// REQ-SUB-003, CR 727.3: another player takes it; the old holder loses it and its
/// registration; the taken trigger is the new holder's.
#[test]
fn initiative_replace() {
    let mut h = Host::new();
    take_initiative(&mut h, p(1));
    let t = take_initiative(&mut h, p(2)).expect("trigger");
    assert_eq!(t.controller, p(2));
    assert_eq!(h.initiative, Some(p(2)));
    assert!(!h.sourceless.is_registered(p(1), SourcelessKind::Initiative));
    assert!(h.sourceless.is_registered(p(2), SourcelessKind::Initiative));
}

/// REQ-SUB-003, CR 727.5: retaking it records the change and fires the taken trigger again, with
/// no second designation.
#[test]
fn initiative_retake() {
    let mut h = Host::new();
    take_initiative(&mut h, p(1));
    let t = take_initiative(&mut h, p(1)).expect("retake trigger");
    assert_eq!(t.controller, p(1));
    assert_eq!(
        h.log[1],
        DesignationChange::InitiativeTaken {
            from: Some(p(1)),
            to: p(1)
        }
    );
    assert_eq!(
        h.sourceless.players_with(SourcelessKind::Initiative),
        vec![p(1)]
    );
}

/// REQ-SUB-003, CR 727.2: the upkeep trigger only for the holder, held and controlled by them.
#[test]
fn initiative_upkeep() {
    let mut h = Host::new();
    assert!(initiative_upkeep_trigger(&h, p(1)).is_none());
    take_initiative(&mut h, p(2));
    assert!(initiative_upkeep_trigger(&h, p(1)).is_none());
    let t = initiative_upkeep_trigger(&h, p(2)).expect("upkeep");
    assert_eq!(t.controller, p(2));
    assert_eq!(
        t.ability_id,
        SourcelessAbility::InitiativeUpkeep.ability_id()
    );
    assert_eq!(t.bindings.get("player"), Some(&EventField::Player(p(2))));
}

/// REQ-SUB-003, CR 727.2: one combat-damage trigger per distinct damaging player, ascending.
#[test]
fn initiative_combat_damage_distinct_players() {
    let mut h = Host::new();
    h.players = vec![p(1), p(2), p(3)];
    take_initiative(&mut h, p(1));
    let ts = initiative_combat_damage_triggers(&h, p(1), &[p(3), p(2), p(3), p(2)]);
    let bound: Vec<_> = ts
        .iter()
        .map(|t| t.bindings.get("creatureController").cloned())
        .collect();
    assert_eq!(
        bound,
        vec![
            Some(EventField::Player(p(2))),
            Some(EventField::Player(p(3)))
        ]
    );
    assert!(
        ts.iter()
            .all(|t| t.controller == p(1) && t.source.is_none())
    );
    assert!(initiative_combat_damage_triggers(&h, p(2), &[p(1)]).is_empty());
    let taken = resolve_initiative_combat_damage(&mut h, p(2)).expect("taken");
    assert_eq!(taken.controller, p(2));
    assert_eq!(h.initiative, Some(p(2)));
}

/// REQ-SUB-003, CR 727.2, CR 701.49d: the initiative's venture is into Undercity.
#[test]
fn initiative_venture_uses_undercity() {
    let mut h = Host::new();
    h.own_outside(
        p(1),
        &[("test.dungeon_a", &[]), ("test.dungeon_u", &[UNDERCITY])],
    );
    h.layout(dungeon("test.dungeon_a", &[("a1", &[])]));
    h.layout(dungeon("test.dungeon_u", &[("u1", &["u2"]), ("u2", &[])]));
    let ctx = EvalContext::new(p(1));
    let h2 = run(&h, &[], |h, ch| {
        resolve_initiative_venture(h, ch, &ctx, p(1))
    })
    .done();
    assert_eq!(h2.progress[&p(1)].dungeon, "test.dungeon_u");
    assert_eq!(h2.progress[&p(1)].room, "u1");
}

// ---------------------------------------------------------------------------------------------
// Day and night (CR 732, CR 502.2, CR 702.145)
// ---------------------------------------------------------------------------------------------

/// REQ-SUB-003, CR 502.2, CR 732.2a-c: every branch of the untap-step check.
#[test]
fn day_night_check_branches() {
    use DayNight::{Day, Neither, Night};
    // CR 732.2a.
    assert_eq!(day_night_check(Day, &[0]), Night);
    assert_eq!(day_night_check(Day, &[]), Night);
    assert_eq!(day_night_check(Day, &[1]), Day);
    assert_eq!(day_night_check(Day, &[2]), Day);
    // CR 732.2b.
    assert_eq!(day_night_check(Night, &[0]), Night);
    assert_eq!(day_night_check(Night, &[1]), Night);
    assert_eq!(day_night_check(Night, &[2]), Day);
    assert_eq!(day_night_check(Night, &[3]), Day);
    // CR 732.2c.
    assert_eq!(day_night_check(Neither, &[0]), Neither);
    assert_eq!(day_night_check(Neither, &[5]), Neither);
}

/// REQ-SUB-003, CR 502.2a, CR 732.2a, CR 732.2b: shared team turns: day becomes night only if no
/// teammate cast a spell; night becomes day if any teammate cast two or more.
#[test]
fn day_night_check_team_slices() {
    use DayNight::{Day, Night};
    assert_eq!(day_night_check(Day, &[0, 0]), Night);
    assert_eq!(day_night_check(Day, &[0, 1]), Day);
    assert_eq!(day_night_check(Night, &[1, 1]), Night);
    assert_eq!(day_night_check(Night, &[0, 2]), Day);
}

/// REQ-SUB-003, CR 502.2: the host-level check applies and records only real changes.
#[test]
fn untap_check_applies() {
    let mut h = Host::new();
    assert!(!apply_untap_day_night_check(&mut h, &[0]));
    assert_eq!(h.day_night, DayNight::Neither);
    h.day_night = DayNight::Day;
    assert!(apply_untap_day_night_check(&mut h, &[0]));
    assert_eq!(h.day_night, DayNight::Night);
    assert!(!apply_untap_day_night_check(&mut h, &[1]));
    assert!(apply_untap_day_night_check(&mut h, &[2]));
    assert_eq!(h.day_night, DayNight::Day);
    assert_eq!(
        h.log,
        vec![
            DesignationChange::DayNight {
                from: DayNight::Day,
                to: DayNight::Night
            },
            DesignationChange::DayNight {
                from: DayNight::Night,
                to: DayNight::Day
            },
        ]
    );
}

/// REQ-SUB-003, CR 732.1, CR 732.1a: setting day/night; never back to neither.
#[test]
fn set_day_night_cases() {
    let mut h = Host::new();
    let neither = set_day_night_to(&mut h, DayNight::Neither);
    assert!(matches!(
        neither,
        Err(Interrupt::Error(ChoiceError::Procedure(_)))
    ));
    assert_eq!(set_day_night_to(&mut h, DayNight::Day), Ok(true));
    assert_eq!(set_day_night_to(&mut h, DayNight::Day), Ok(false));
    assert!(set_day_night_to(&mut h, DayNight::Neither).is_err());
    assert_eq!(set_day_night_to(&mut h, DayNight::Night), Ok(true));
    assert_eq!(h.day_night, DayNight::Night);
    assert_eq!(h.log.len(), 2);
}

/// REQ-SUB-003, CR 702.145d, CR 702.145g: the daybound/nightbound checks while neither.
#[test]
fn daybound_nightbound_table() {
    use DayNight::{Day, Neither, Night};
    for current in [Day, Night] {
        for a in [false, true] {
            for b in [false, true] {
                for c in [false, true] {
                    assert_eq!(daybound_nightbound_check(current, a, b, c), current);
                }
            }
        }
    }
    // CR 702.145d.
    assert_eq!(daybound_nightbound_check(Neither, true, false, true), Day);
    assert_eq!(daybound_nightbound_check(Neither, true, true, true), Day);
    // CR 702.145g.
    assert_eq!(
        daybound_nightbound_check(Neither, false, true, false),
        Night
    );
    assert_eq!(
        daybound_nightbound_check(Neither, false, true, true),
        Neither
    );
    assert_eq!(
        daybound_nightbound_check(Neither, false, false, false),
        Neither
    );
}

// ---------------------------------------------------------------------------------------------
// Speed (CR 702.178, CR 702.179, CR 603.4)
// ---------------------------------------------------------------------------------------------

/// REQ-SUB-003, CR 702.179c: no speed becomes the amount; capped at 4.
#[test]
fn speed_from_none() {
    let mut h = Host::new();
    assert_eq!(increase_speed(&mut h, p(1), 2), Some(2));
    assert_eq!(
        h.log,
        vec![DesignationChange::SpeedChanged {
            player: p(1),
            from: None,
            to: 2
        }]
    );
    assert!(h.sourceless.is_registered(p(1), SourcelessKind::Speed));
    assert_eq!(increase_speed(&mut h, p(2), 9), Some(MAX_SPEED));
}

/// REQ-SUB-003, CR 702.179, CR 702.179e: adding, the cap and max speed.
#[test]
fn speed_add_and_cap() {
    let mut h = Host::new();
    increase_speed(&mut h, p(1), 1);
    assert_eq!(increase_speed(&mut h, p(1), 2), Some(3));
    assert!(!has_max_speed(&h, p(1)));
    assert_eq!(increase_speed(&mut h, p(1), 5), Some(4));
    assert!(has_max_speed(&h, p(1)));
    let before = h.log.len();
    assert_eq!(increase_speed(&mut h, p(1), 1), None);
    assert_eq!(h.log.len(), before);
    assert_eq!(h.speed[&p(1)], 4);
    // Saturating: a huge amount never overflows.
    assert_eq!(increase_speed(&mut h, p(2), i64::MAX), Some(4));
}

/// REQ-SUB-003, CR 702.179: a zero or negative increase changes nothing.
#[test]
fn speed_nonpositive_amount() {
    let mut h = Host::new();
    assert_eq!(increase_speed(&mut h, p(1), 0), None);
    assert_eq!(increase_speed(&mut h, p(1), -3), None);
    assert_eq!(h.speed.get(&p(1)), None);
    assert!(h.log.is_empty());
    assert!(!h.sourceless.is_registered(p(1), SourcelessKind::Speed));
}

/// REQ-SUB-003, REQ-EVENT-002, CR 702.179d: triggers once per turn; again on a new turn.
#[test]
fn speed_trigger_once_per_turn() {
    let mut h = Host::new();
    assert!(speed_trigger(&mut h, p(1)).is_none());
    increase_speed(&mut h, p(1), 1);
    let t = speed_trigger(&mut h, p(1)).expect("first life loss this turn");
    assert_eq!(t.controller, p(1));
    assert_eq!(t.source, None);
    assert_eq!(t.ability_id, SourcelessAbility::Speed.ability_id());
    assert_eq!(h.last_speed[&p(1)], 1);
    assert!(speed_trigger(&mut h, p(1)).is_none());
    h.turn = 2;
    assert!(speed_trigger(&mut h, p(1)).is_some());
}

/// REQ-SUB-003, CR 702.179d, CR 603.4: no trigger at speed 4 (intervening "if"), and the turn
/// is not used up.
#[test]
fn speed_trigger_not_at_max() {
    let mut h = Host::new();
    increase_speed(&mut h, p(1), 4);
    assert!(speed_trigger(&mut h, p(1)).is_none());
    assert_eq!(h.last_speed.get(&p(1)), None);
}

/// REQ-SUB-003, CR 603.4: the resolution re-checks the condition.
#[test]
fn speed_resolve_rechecks() {
    let mut h = Host::new();
    increase_speed(&mut h, p(1), 3);
    assert!(speed_trigger(&mut h, p(1)).is_some());
    assert_eq!(resolve_speed_trigger(&mut h, p(1)), Some(4));
    // Now at 4: a second resolution does nothing.
    assert_eq!(resolve_speed_trigger(&mut h, p(1)), None);
    // No speed: nothing.
    assert_eq!(resolve_speed_trigger(&mut h, p(2)), None);
}

/// REQ-SUB-003, REQ-EVENT-002, CR 702.179d, CR 704.5aa: the registration follows the speed,
/// also after the SBA sets it.
#[test]
fn speed_registration_sync() {
    let mut h = Host::new();
    // As the SBA would (CR 704.5aa).
    h.speed.insert(p(1), 1);
    sync_speed_registration(&mut h, p(1));
    assert!(h.sourceless.is_registered(p(1), SourcelessKind::Speed));
    h.speed.insert(p(1), 0);
    sync_speed_registration(&mut h, p(1));
    assert!(!h.sourceless.is_registered(p(1), SourcelessKind::Speed));
    h.speed.remove(&p(1));
    sync_speed_registration(&mut h, p(1));
    assert!(!h.sourceless.is_registered(p(1), SourcelessKind::Speed));
    // speed_trigger registers a player the host forgot to sync.
    h.speed.insert(p(1), 2);
    assert!(speed_trigger(&mut h, p(1)).is_some());
    // A speed of 0 never triggers.
    h.speed.insert(p(2), 0);
    assert!(speed_trigger(&mut h, p(2)).is_none());
}

/// REQ-SUB-003, CR 702.179f: no speed reads as 0.
#[test]
fn speed_for_effects_reads_zero() {
    let mut h = Host::new();
    assert_eq!(speed_for_effects(&h, p(1)), 0);
    increase_speed(&mut h, p(1), 2);
    assert_eq!(speed_for_effects(&h, p(1)), 2);
}

// ---------------------------------------------------------------------------------------------
// City's blessing (CR 702.131)
// ---------------------------------------------------------------------------------------------

/// REQ-SUB-003, CR 702.131a, CR 702.131b: nine permanents are not enough; ten are; never twice;
/// several players may have it (CR 702.131c).
#[test]
fn citys_blessing_threshold() {
    let mut h = Host::new();
    h.permanents.insert(p(1), 9);
    assert!(!ascend_spell_resolves(&mut h, p(1)));
    assert!(!ascend_permanent_check(&mut h, p(1)));
    h.permanents.insert(p(1), 10);
    assert!(ascend_spell_resolves(&mut h, p(1)));
    assert!(!ascend_permanent_check(&mut h, p(1)));
    assert!(!gain_citys_blessing(&mut h, p(1)));
    h.permanents.insert(p(2), 12);
    assert!(ascend_permanent_check(&mut h, p(2)));
    // Never lost (CR 702.131a "for the rest of the game").
    h.permanents.insert(p(1), 0);
    assert!(h.blessed.contains(&p(1)) && h.blessed.contains(&p(2)));
    assert_eq!(
        h.log,
        vec![
            DesignationChange::CitysBlessing { player: p(1) },
            DesignationChange::CitysBlessing { player: p(2) },
        ]
    );
}

// ---------------------------------------------------------------------------------------------
// Layouts (R12)
// ---------------------------------------------------------------------------------------------

/// REQ-SUB-003, CR 309.4, R12: layout accessors and validation.
#[test]
fn layout_validation() {
    let ok = dungeon(
        "test.dungeon_a",
        &[("a1", &["a2", "a3"]), ("a2", &["a3"]), ("a3", &[])],
    );
    assert!(ok.validate().is_ok());
    assert_eq!(ok.topmost().map(|r| r.id.as_str()), Some("a1"));
    assert_eq!(ok.bottommost().map(|r| r.id.as_str()), Some("a3"));
    assert!(ok.room("a2").is_some());
    assert!(ok.room("zz").is_none());
    assert!(dungeon("test.empty", &[]).validate().is_err());
    let two_ends = dungeon("test.two_ends", &[("a", &[]), ("b", &[])]);
    assert!(two_ends.bottommost().is_none());
    assert!(two_ends.validate().is_err());
    assert!(
        dungeon("test.dup", &[("a", &["b"]), ("a", &["b"]), ("b", &[])])
            .validate()
            .is_err()
    );
    assert!(
        dungeon("test.dangling", &[("a", &["x"]), ("b", &[])])
            .validate()
            .is_err()
    );
}

// ---------------------------------------------------------------------------------------------
// Property loops (REQ-CORE-006)
// ---------------------------------------------------------------------------------------------

/// A tiny deterministic generator for the property loops (no PRNG in rules code; tests only).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
}

/// REQ-SUB-003, REQ-EVENT-002, REQ-CORE-006, CR 726.3, CR 727.3, CR 702.179: after any sequence
/// of operations there is at most one monarch and one initiative holder, the registrations equal
/// the holders, and every speed is absent or within 1..=4.
#[test]
fn property_holders_registrations_speed() {
    for seed in 0..200_u64 {
        let mut rng = Lcg(seed);
        let mut h = Host::new();
        h.players = vec![p(1), p(2), p(3)];
        for _ in 0..60 {
            let who = p(1 + rng.next() % 3);
            match rng.next() % 6 {
                0 => {
                    become_monarch(&mut h, who);
                }
                1 => {
                    let _ = take_initiative(&mut h, who);
                }
                2 => {
                    let amount = i64::try_from(rng.next() % 7).unwrap_or(0) - 2;
                    increase_speed(&mut h, who, amount);
                }
                3 => {
                    let _ = speed_trigger(&mut h, who);
                }
                4 => {
                    let _ = resolve_speed_trigger(&mut h, who);
                }
                _ => {
                    h.turn += 1;
                }
            }
            let monarchs = h.sourceless.players_with(SourcelessKind::Monarch);
            assert_eq!(monarchs, h.monarch.into_iter().collect::<Vec<_>>());
            let holders = h.sourceless.players_with(SourcelessKind::Initiative);
            assert_eq!(holders, h.initiative.into_iter().collect::<Vec<_>>());
            for (player, s) in &h.speed {
                assert!((1..=MAX_SPEED).contains(s), "speed {s} of {player:?}");
                assert!(h.sourceless.is_registered(*player, SourcelessKind::Speed));
            }
            for player in h.sourceless.players_with(SourcelessKind::Speed) {
                assert!(h.speed.contains_key(&player));
            }
        }
    }
}

/// REQ-CORE-006: the same operations on the same host give the same state (no hidden inputs).
#[test]
fn property_deterministic() {
    let build = || {
        let mut h = Host::new();
        h.creature(10, p(1));
        h.creature(11, p(1));
        become_monarch(&mut h, p(2));
        take_initiative(&mut h, p(1));
        increase_speed(&mut h, p(1), 2);
        speed_trigger(&mut h, p(1));
        h
    };
    assert_eq!(build(), build());
}

/// REQ-SUB-003, CR 726.4, 727.4. Only the monarch tests eligibility.
#[test]
fn req_sub_003_departure_transfer() {
    let mut h = Host::new();
    become_monarch(&mut h, p(1));
    take_initiative(&mut h, p(1));
    let trigger =
        player::transfer_on_exit(&mut h, p(1), &[p(2), p(3)], |q| q != p(2)).expect("initiative");
    assert_eq!(trigger.controller, p(2));
    assert_eq!(h.monarch, Some(p(3)));
    assert_eq!(h.initiative, Some(p(2)));
    player::transfer_on_exit(&mut h, p(3), &[p(2)], |_| false);
    player::transfer_on_exit(&mut h, p(2), &[], |_| true);
    assert_eq!(h.monarch, None);
    assert_eq!(h.initiative, None);
}
