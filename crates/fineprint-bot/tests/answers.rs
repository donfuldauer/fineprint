// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-TEST-001. Exercise the same public choice surface as a client.
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_bot::RandomLegal;
use fineprint_core::choice::{
    AllowedValues, ChoiceOption, ChoiceOptions, ChoicePayload as P, ChoiceReason,
    ChoiceResponse as R, ChoiceTarget as Target, ChoiceType, OrderDestination as Dest,
    PendingChoiceRequest, RequestId, TargetSlot, ValidatorContract, ValidatorRule,
};
use std::collections::{BTreeMap, BTreeSet};

fn request(payload: P, min: u64, max: u64) -> PendingChoiceRequest {
    let rule = match &payload {
        P::ChooseCardName => ValidatorRule::CardName { max_bytes: 16 },
        P::SelectObjectsFromZone { candidates } => ValidatorRule::Subset {
            candidates: candidates.clone(),
        },
        P::ChooseOptionOrValue {
            allowed: AllowedValues::Range,
            ..
        } => ValidatorRule::IntegerRange,
        P::ChooseModes {
            labels,
            repeats_allowed,
            ..
        } => ValidatorRule::Modes {
            count: labels.len() as u64,
            repeats_allowed: *repeats_allowed,
        },
        _ => ValidatorRule::Payload,
    };
    PendingChoiceRequest {
        request_id: RequestId::new(1),
        chooser: PlayerId::new(1),
        choice_type: payload.choice_type(),
        reason: ChoiceReason {
            cr: String::new(),
            source: None,
        },
        min,
        max,
        hidden: false,
        reveal_to: vec![],
        default_on_timeout: R::SubmitCardName {
            name: "Synthetic".into(),
        },
        options: ChoiceOptions::Validator(ValidatorContract { min, max, rule }),
        payload,
    }
}

fn labels() -> Vec<String> {
    vec!["a".into(), "b".into()]
}

/// REQ-TEST-001: every distinct legal answer is sampled, without bias toward
/// small selections or sole alternatives. Fixed seed, generous frequency bounds.
#[test]
fn every_choice_type_samples_legal_answers() {
    let a = ObjectId::new(1);
    let b = ObjectId::new(2);
    let c = ObjectId::new(3);
    let p = PlayerId::new(1);
    let t = Target::Player(p);
    let u = Target::Object(a);
    let cases = [
        (
            P::PriorityAction {
                can_pass: true,
                can_propose_shortcut: false,
                actions: vec![R::PlayLand {
                    object: a,
                    face_index: 0,
                }],
            },
            1,
            1,
            2,
        ),
        (
            P::ChooseModes {
                labels: labels(),
                repeats_allowed: true,
                mode_costs: vec![],
            },
            0,
            2,
            6,
        ),
        (
            P::ChooseModes {
                labels: labels(),
                repeats_allowed: false,
                mode_costs: vec![],
            },
            1,
            2,
            3,
        ),
        (
            P::ChooseCostsAndX {
                alternative_costs: vec!["a".into()],
                additional_costs: vec!["b".into()],
                x_range: Some((0, 1)),
                symbol_slots: vec![labels()],
                harmonize_candidates: vec![a],
            },
            0,
            1,
            32,
        ),
        (
            P::ChooseTargets {
                slots: vec![TargetSlot {
                    distinct_groups: false,
                    constraint: None,
                    previous: None,
                    groups: Vec::new(),
                    min: 1,
                    max: 2,
                    legal: vec![t],
                    current: vec![t, u],
                }],
                may_keep_illegal: true,
            },
            1,
            2,
            3,
        ),
        (
            P::DivideValue {
                total: 5,
                recipients: vec![(t, 1), (u, 2)],
            },
            2,
            2,
            3,
        ),
        (
            P::PayManaAndCosts {
                locked_total: String::new(),
                methods: vec![("a".into(), vec![a])],
                mana_abilities: vec![(b, "b".into()), (c, "c".into())],
                auto_pay: true,
                optional: true,
                cancellable: true,
            },
            0,
            1,
            13,
        ),
        (
            P::DeclareAttackers {
                attackers: vec![(a, vec![t]), (b, vec![t, u])],
                max_requirements: 0,
            },
            0,
            2,
            6,
        ),
        (
            P::DeclareBlockers {
                blockers: vec![(c, vec![a, b], 1)],
            },
            0,
            1,
            3,
        ),
        (P::OrderSimultaneousTriggers { triggers: labels() }, 2, 2, 2),
        (
            P::ChooseOptionalTrigger {
                description: String::new(),
            },
            1,
            1,
            2,
        ),
        (
            P::ChooseReplacementEffect {
                event: String::new(),
                effects: labels(),
            },
            1,
            1,
            2,
        ),
        (
            P::SelectObjectsFromZone {
                candidates: vec![a, b, c],
            },
            1,
            3,
            7,
        ),
        (
            P::OrderCards {
                cards: vec![a, b],
                destinations: vec![Dest::Top, Dest::Bottom, Dest::Graveyard],
            },
            2,
            2,
            12,
        ),
        (
            P::ChoosePlayer {
                players: vec![p, PlayerId::new(2)],
            },
            1,
            1,
            2,
        ),
        (
            P::ChooseOptionOrValue {
                option_type: String::new(),
                allowed: AllowedValues::Range,
            },
            5,
            8,
            4,
        ),
        (
            P::ChooseOptionOrValue {
                option_type: String::new(),
                allowed: AllowedValues::Texts(labels()),
            },
            1,
            1,
            2,
        ),
        (P::ChooseCardName, 1, 1, 2),
        (
            P::ChooseUntapSet {
                permanents: vec![a, b],
            },
            0,
            2,
            4,
        ),
        (
            P::ShortcutResponse {
                sequence: labels(),
                until: None,
            },
            1,
            1,
            3,
        ),
        (
            P::MulliganDecision {
                hand: vec![a, b, c],
                mulligans_taken: 2,
                to_bottom: 2,
            },
            2,
            2,
            7,
        ),
        (
            P::MulliganDecision {
                hand: vec![a, b],
                mulligans_taken: 2,
                to_bottom: 2,
            },
            2,
            2,
            2,
        ),
        (
            P::PregameAction {
                eligible: vec![a, b],
            },
            0,
            2,
            4,
        ),
    ];
    let mut bot = RandomLegal::new(93).with_names(vec![
        "a".into(),
        "b".into(),
        "b".into(),
        " ".into(),
        "c".repeat(17),
    ]);
    let mut seen = BTreeSet::new();
    for (payload, min, max, n) in cases {
        let q = request(payload, min, max);
        seen.insert(q.choice_type);
        let mut counts = BTreeMap::new();
        for _ in 0..n * 512 {
            let r = bot.answer(&q).unwrap_or_else(|| panic!("{q:?}"));
            q.validate(&r).unwrap();
            *counts.entry(r).or_insert(0) += 1;
        }
        assert_eq!(counts.len(), n, "{q:?}");
        assert!(
            counts.values().all(|x| (384..=640).contains(x)),
            "{counts:?}"
        );
    }
    assert_eq!(seen, BTreeSet::from(ChoiceType::ALL));
}

/// REQ-TEST-001: equal seeds reproduce huge domains with no enumeration or summation overflow.
#[test]
fn reproducible_large_validators() {
    let a = RandomLegal::new(207);
    let mut first = a.clone();
    let mut second = a;
    let qs = [
        request(
            P::SelectObjectsFromZone {
                candidates: (1..=200).map(ObjectId::new).collect(),
            },
            80,
            120,
        ),
        request(
            P::ChooseModes {
                labels: vec!["mode".into(); 100],
                repeats_allowed: true,
                mode_costs: vec![],
            },
            80,
            120,
        ),
        request(
            P::ChooseOptionOrValue {
                option_type: String::new(),
                allowed: AllowedValues::Range,
            },
            0,
            i64::MAX as u64,
        ),
        request(
            P::DivideValue {
                total: u64::MAX,
                recipients: (1..=4)
                    .map(|id| (Target::Player(PlayerId::new(id)), 0))
                    .collect(),
            },
            4,
            4,
        ),
        request(
            P::ChooseCostsAndX {
                alternative_costs: vec![],
                additional_costs: vec![],
                x_range: Some((0, u64::MAX)),
                symbol_slots: vec![],
                harmonize_candidates: vec![],
            },
            1,
            1,
        ),
    ];
    for q in qs {
        let mut seen = BTreeSet::new();
        for _ in 0..32 {
            let r = first.answer(&q).unwrap();
            assert_eq!(Some(&r), second.answer(&q).as_ref());
            q.validate(&r).unwrap();
            seen.insert(r);
        }
        assert_eq!(seen.len(), 32);
    }
}

/// REQ-TEST-001: options storage never changes the domain or random draws.
#[test]
fn enumerated_and_validator_agree() {
    let candidates = vec![ObjectId::new(1), ObjectId::new(2)];
    let q = request(
        P::SelectObjectsFromZone {
            candidates: candidates.clone(),
        },
        0,
        1,
    );
    let mut e = q.clone();
    e.options =
        ChoiceOptions::Enumerated(candidates.into_iter().map(ChoiceOption::Object).collect());
    let mut a = RandomLegal::new(1);
    let mut b = RandomLegal::new(1);
    for _ in 0..100 {
        assert_eq!(a.answer(&e), b.answer(&q));
    }
}

/// REQ-TEST-001: naming uses the engine default without client data. Invalid requests fail closed.
#[test]
fn boundaries() {
    let mut bot = RandomLegal::new(0);
    let name = request(P::ChooseCardName, 1, 1);
    assert_eq!(bot.answer(&name), Some(name.default_on_timeout));
    assert_eq!(
        bot.answer(&request(
            P::ChooseModes {
                labels: labels(),
                repeats_allowed: true,
                mode_costs: vec![]
            },
            0,
            u64::MAX
        )),
        None
    );
    assert_eq!(
        bot.answer(&request(
            P::SelectObjectsFromZone { candidates: vec![] },
            1,
            1
        )),
        None
    );
    assert_eq!(
        bot.answer(&request(
            P::DivideValue {
                total: 0,
                recipients: vec![]
            },
            0,
            0
        )),
        Some(R::SubmitDivision {
            assignments: vec![]
        })
    );
    assert_eq!(
        bot.answer(&request(P::ChoosePlayer { players: vec![] }, 1, 1)),
        None
    );
}

/// REQ-TEST-001: a reproducible policy for both seats of the synthetic demo.
#[test]
fn demo_plays_lands_before_spells_and_pays_in_the_window() {
    let a = ObjectId::new(1);
    let b = ObjectId::new(2);
    let opponent = Target::Player(PlayerId::new(2));
    let land = R::PlayLand {
        object: a,
        face_index: 0,
    };
    let cast = R::InitiateCast {
        object: b,
        face_index: 0,
        cast_mode: "NORMAL".into(),
    };
    let mana = vec![(a, "intrinsic:Mountain".to_owned())];
    let priority = || P::PriorityAction {
        can_pass: true,
        can_propose_shortcut: false,
        actions: vec![
            cast.clone(),
            land.clone(),
            R::Activate {
                object: a,
                ability_id: mana[0].1.clone(),
            },
        ],
    };
    let pay = |auto_pay| P::PayManaAndCosts {
        locked_total: String::new(),
        methods: vec![],
        mana_abilities: mana.clone(),
        auto_pay,
        optional: false,
        cancellable: true,
    };
    let mut bot = fineprint_bot::DemoBot::new(10);
    for (id, (mut q, expected)) in [
        (
            request(
                P::MulliganDecision {
                    hand: vec![a, b],
                    mulligans_taken: 0,
                    to_bottom: 0,
                },
                0,
                0,
            ),
            R::KeepHand { bottom: vec![] },
        ),
        (request(priority(), 1, 1), land.clone()),
        (request(priority(), 1, 1), cast.clone()),
        (
            request(pay(false), 0, 1),
            R::PayCosts {
                auto_pay: false,
                methods: vec![],
                mana_abilities: mana.clone(),
            },
        ),
        (
            request(pay(true), 0, 1),
            R::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            },
        ),
        (request(priority(), 1, 1), R::PassPriority),
        (
            request(
                P::DeclareAttackers {
                    attackers: vec![(a, vec![opponent]), (b, vec![opponent])],
                    max_requirements: 0,
                },
                0,
                2,
            ),
            R::SubmitAttackers {
                attacks: vec![(a, opponent), (b, opponent)],
            },
        ),
        (
            request(
                P::ChooseTargets {
                    slots: vec![TargetSlot {
                        distinct_groups: false,
                        constraint: None,
                        previous: None,
                        groups: Vec::new(),
                        min: 1,
                        max: 1,
                        legal: vec![Target::Player(PlayerId::new(1)), opponent],
                        current: vec![],
                    }],
                    may_keep_illegal: false,
                },
                1,
                1,
            ),
            R::SelectTargets {
                targets: vec![vec![opponent]],
            },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        q.request_id = RequestId::new(id as u64);
        assert_eq!(bot.answer(&q), Some(expected), "decision {id}");
        let retry = bot.answer(&q).expect("retry after rejection");
        assert!(q.validate(&retry).is_ok());
    }
}

// REQ-LOOP-001, REQ-NET-003, CR 733.2b. Sample each legal endpoint
// exactly once in the domain even when labels and menu entries repeat.
#[test]
fn shortcut_sparse_prefixes_are_uniform_and_replayable() {
    use ChoiceOption::{Number, Yes};
    let legacy = request(
        P::ShortcutResponse {
            sequence: vec!["pass".into(); 4],
            until: None,
        },
        1,
        1,
    );
    let mut q = legacy.clone();
    q.options = ChoiceOptions::Enumerated(vec![
        Yes,
        Number(3),
        Number(1),
        Number(3),
        Number(-1),
        Number(4),
    ]);
    let mut a = RandomLegal::new(42);
    let mut b = RandomLegal::new(42);
    let mut counts = BTreeMap::new();
    for _ in 0..3000 {
        let answer = a.answer(&q).unwrap();
        assert_eq!(Some(&answer), b.answer(&q).as_ref());
        q.validate(&answer).unwrap();
        *counts.entry(answer).or_insert(0) += 1;
    }
    assert_eq!(counts.len(), 3);
    for answer in [
        R::Accept,
        R::Shorten { at_index: 1 },
        R::Shorten { at_index: 3 },
    ] {
        assert!((850..1150).contains(&counts[&answer]));
    }
    q.options = ChoiceOptions::Enumerated(vec![Yes, Number(0), Number(1), Number(2), Number(3)]);
    for _ in 0..100 {
        assert_eq!(a.answer(&q), b.answer(&legacy));
    }
    q.options = ChoiceOptions::Enumerated(vec![Yes]);
    for sequence in [labels(), vec![]] {
        q.payload = P::ShortcutResponse {
            sequence,
            until: None,
        };
        assert_eq!(a.answer(&q), Some(R::Accept));
    }
}

// REQ-TEST-001, CR 702.194a. Teamwork may not pick a count-valid but
// underpowered subset. A malformed timeout choice still fails closed.
#[test]
fn teamwork_uses_validated_fallback() {
    let [a, b] = [21, 22].map(ObjectId::new);
    let mut q = request(
        P::SelectObjectsFromZone {
            candidates: vec![a, b],
        },
        1,
        2,
    );
    q.options = ChoiceOptions::Validator(ValidatorContract {
        min: 1,
        max: 2,
        rule: ValidatorRule::TotalPower {
            minimum: 3,
            powers: vec![(a, 3), (b, -1)],
        },
    });
    let mut bot = RandomLegal::new(42);
    for seat in [1, 2] {
        q.chooser = PlayerId::new(seat);
        q.default_on_timeout = R::SubmitObjectSelection { objects: vec![a] };
        assert_eq!(bot.answer(&q), Some(q.default_on_timeout.clone()));
        q.default_on_timeout = R::SubmitObjectSelection {
            objects: vec![a, b],
        };
        assert_eq!(bot.answer(&q), None);
    }
}

/// REQ-NET-003, CR 702.94a: a yes or no question whose only option is No is never answered Yes.
#[test]
fn single_option_question_is_answered_no() {
    let mut q = request(
        P::ChooseOptionalTrigger {
            description: "Reveal?".into(),
        },
        1,
        1,
    );
    q.options = ChoiceOptions::Enumerated(vec![ChoiceOption::No]);
    assert!(q.validate(&R::Yes).is_err());
    let mut bot = RandomLegal::new(7);
    for _ in 0..32 {
        assert_eq!(bot.answer(&q), Some(R::No));
    }
}
