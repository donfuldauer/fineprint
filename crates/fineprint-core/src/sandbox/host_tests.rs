// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-API-003: every sandbox command and every player and permanent mutation on the reference
//! host [`StateSandboxHost`], composite permanents, and rejection (never a panic) of malformed
//! injected nodes and unknown ids. Synthetic definitions only (R5).

use std::collections::BTreeSet;

use fineprint_base::ids::{ObjectId, PlayerId};
use serde_json::{Value, json};

use super::host::blank_characteristics;
use super::*;
use crate::events::{Phase, Step};
use crate::mana::{ManaRestriction, ManaType, ManaUnit};
use crate::memory::ChoiceValue;
use crate::objects::Characteristics;
use crate::permanent::{AttachTarget, AttackState, AttackTarget, CombatState};
use crate::state::{DesignationValue, GameState};
use crate::zones::{MoveRequest, Position, ZoneId, ZoneKind};

const DEF: &str = "test.sandbox_card";
const OTHER_DEF: &str = "test.sandbox_other";

fn p(n: u64) -> PlayerId {
    PlayerId::new(n)
}

fn chars(name: &str) -> Characteristics {
    let mut c = blank_characteristics();
    c.names.insert(name.to_owned());
    c
}

fn components() -> SandboxComponents {
    SandboxComponents::new(GameState::new(7, 2, 20).expect("game"))
}

fn host_from(components: SandboxComponents) -> StateSandboxHost {
    StateSandboxHost::new(components)
        .with_definition(DEF, chars(DEF))
        .with_definition(OTHER_DEF, chars(OTHER_DEF))
}

fn host() -> StateSandboxHost {
    host_from(components())
}

fn spawn_cmd(
    zone: ZoneId,
    owner: PlayerId,
    controller: PlayerId,
    face_down: bool,
) -> SandboxCommand {
    SandboxCommand::SpawnCard {
        card_def_id: DEF.to_owned(),
        zone,
        position: Position::Bottom,
        owner,
        controller,
        face_down,
    }
}

fn spawn(h: &mut StateSandboxHost, zone: ZoneId, owner: PlayerId) -> ObjectId {
    spawn_as(h, zone, owner, owner)
}

fn spawn_as(
    h: &mut StateSandboxHost,
    zone: ZoneId,
    owner: PlayerId,
    controller: PlayerId,
) -> ObjectId {
    h.apply(&spawn_cmd(zone, owner, controller, false))
        .expect("spawn")
        .spawned
        .expect("spawned id")
}

fn mutate(
    h: &mut StateSandboxHost,
    object: ObjectId,
    mutations: Vec<PermanentMutation>,
) -> Result<SandboxApplied, SandboxError> {
    h.apply(&SandboxCommand::MutatePermanent { object, mutations })
}

fn mutate_player(
    h: &mut StateSandboxHost,
    player: PlayerId,
    mutations: Vec<PlayerMutation>,
) -> Result<SandboxApplied, SandboxError> {
    h.apply(&SandboxCommand::MutatePlayer { player, mutations })
}

fn move_cmd(object: ObjectId, to: ZoneId, bypass_triggers: bool) -> SandboxCommand {
    SandboxCommand::MoveObject {
        object,
        to,
        position: Position::Top,
        bypass_replacements: false,
        bypass_triggers,
    }
}

fn is_rejected<T: std::fmt::Debug>(r: Result<T, SandboxError>) -> bool {
    matches!(r, Err(SandboxError::Rejected(_)))
}

/// Asserts that `cmd` is rejected and leaves the host unchanged.
fn assert_rejected_unchanged(h: &mut StateSandboxHost, cmd: &SandboxCommand) {
    let before = h.snapshot();
    let r = h.apply(cmd);
    assert!(is_rejected(r.clone()), "{cmd:?} gave {r:?}");
    assert_eq!(h.snapshot(), before, "{cmd:?} changed the host");
}

// ---------------------------------------------------------------------------------------------
// Group 1: SpawnCard
// ---------------------------------------------------------------------------------------------

/// REQ-API-003: SpawnCard into every zone, with its definition recorded.
#[test]
fn req_api_003_spawn_card_every_zone() {
    let mut h = host();
    let zones = [
        ZoneId::Library(p(1)),
        ZoneId::Hand(p(1)),
        ZoneId::Graveyard(p(1)),
        ZoneId::Battlefield,
        ZoneId::Stack,
        ZoneId::Exile,
        ZoneId::Command,
    ];
    for zone in zones {
        let id = spawn(&mut h, zone, p(1));
        let record = *h.components().zones.object(id).expect("record");
        assert_eq!(record.zone, zone);
        assert_eq!(record.owner, p(1));
        assert!(!record.face_down);
        assert_eq!(h.card_definition_of(record.card), Some(DEF));
        assert_eq!(
            h.components().permanents.get(id).is_some(),
            zone == ZoneId::Battlefield
        );
    }
}

/// REQ-API-003: SpawnCard under another controller, face down, at a position.
#[test]
fn req_api_003_spawn_card_controller_face_down_position() {
    let mut h = host();
    let out = h
        .apply(&spawn_cmd(ZoneId::Battlefield, p(1), p(2), true))
        .expect("spawn");
    let id = out.spawned.expect("id");
    let record = *h.components().zones.object(id).expect("record");
    assert_eq!(record.controller, p(2));
    assert!(record.face_down);
    let permanent = h.components().permanents.get(id).expect("permanent");
    assert_eq!(permanent.controller(), p(2));
    assert!(permanent.status().face_down);

    let a = spawn(&mut h, ZoneId::Library(p(1)), p(1));
    let b = spawn(&mut h, ZoneId::Library(p(1)), p(1));
    let top = h
        .apply(&SandboxCommand::SpawnCard {
            card_def_id: OTHER_DEF.to_owned(),
            zone: ZoneId::Library(p(1)),
            position: Position::Index(1),
            owner: p(1),
            controller: p(1),
            face_down: false,
        })
        .expect("spawn")
        .spawned
        .expect("id");
    assert_eq!(
        h.components().zones.contents(ZoneId::Library(p(1))),
        vec![a, top, b]
    );
    let card = h.components().zones.object(top).expect("record").card;
    assert_eq!(h.card_definition_of(card), Some(OTHER_DEF));

    let stacked = spawn_as(&mut h, ZoneId::Stack, p(2), p(1));
    assert_eq!(
        h.components().zones.object(stacked).expect("r").controller,
        p(1)
    );
}

/// REQ-API-003: SpawnCard rejects unknown definitions, players and mismatched zones, unchanged.
#[test]
fn req_api_003_spawn_card_rejections() {
    let mut h = host();
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::SpawnCard {
            card_def_id: "test.unregistered".to_owned(),
            zone: ZoneId::Hand(p(1)),
            position: Position::Top,
            owner: p(1),
            controller: p(1),
            face_down: false,
        },
    );
    assert_rejected_unchanged(&mut h, &spawn_cmd(ZoneId::Hand(p(9)), p(9), p(9), false));
    assert_rejected_unchanged(&mut h, &spawn_cmd(ZoneId::Battlefield, p(1), p(9), false));
    assert_rejected_unchanged(&mut h, &spawn_cmd(ZoneId::Hand(p(2)), p(1), p(1), false));
    assert_rejected_unchanged(&mut h, &spawn_cmd(ZoneId::Hand(p(1)), p(1), p(2), false));
}

// ---------------------------------------------------------------------------------------------
// Group 2: MoveObject
// ---------------------------------------------------------------------------------------------

/// REQ-API-003: MoveObject through the event path: a new object and permanent, trigger-visible
/// unless bypassed.
#[test]
fn req_api_003_move_object_event_path_and_trigger_visibility() {
    let mut h = host();
    let card = spawn(&mut h, ZoneId::Hand(p(1)), p(1));
    h.apply(&move_cmd(card, ZoneId::Battlefield, false))
        .expect("move");
    let on_bf = h.components().zones.contents(ZoneId::Battlefield);
    assert_eq!(on_bf.len(), 1);
    let new = on_bf[0];
    assert_ne!(new, card);
    assert!(h.components().zones.object(card).is_none());
    assert!(h.components().permanents.get(new).is_some());
    assert_eq!(h.trigger_visible_batches().len(), 1);
    let visible = h.trigger_visible_batches()[0];
    assert!(h.components().events.log().batches_since(visible).len() == 1);

    // Counters and permanent go away on leaving; LKI is captured with the definition's
    // characteristics; a bypassed move is not trigger-visible.
    mutate(
        &mut h,
        new,
        vec![PermanentMutation::SetCounter {
            kind: "charge".to_owned(),
            amount: 2,
        }],
    )
    .expect("counter");
    h.apply(&SandboxCommand::MoveObject {
        object: new,
        to: ZoneId::Graveyard(p(1)),
        position: Position::Top,
        bypass_replacements: true,
        bypass_triggers: true,
    })
    .expect("move");
    assert!(h.components().permanents.is_empty());
    assert_eq!(h.components().events.markers().counter(new, "charge"), 0);
    let lki = h.components().lki.get(new).expect("lki");
    assert!(lki.characteristics().names.contains(DEF));
    assert_eq!(h.trigger_visible_batches().len(), 1);
    assert_eq!(h.components().zones.len(ZoneId::Graveyard(p(1))), 1);
}

/// REQ-API-003: MoveObject keeps the controller between controlled zones, places at a position,
/// and keeps knowledge consistent.
#[test]
fn req_api_003_move_object_controller_position_knowledge() {
    let mut h = host();
    let spell = spawn_as(&mut h, ZoneId::Stack, p(1), p(2));
    h.apply(&move_cmd(spell, ZoneId::Battlefield, false))
        .expect("move");
    let new = h.components().zones.contents(ZoneId::Battlefield)[0];
    assert_eq!(
        h.components().zones.object(new).expect("r").controller,
        p(2)
    );
    assert_eq!(
        h.components()
            .permanents
            .get(new)
            .expect("perm")
            .controller(),
        p(2)
    );

    let a = spawn(&mut h, ZoneId::Library(p(1)), p(1));
    let b = spawn(&mut h, ZoneId::Library(p(1)), p(1));
    let hand = spawn(&mut h, ZoneId::Hand(p(1)), p(1));
    h.apply(&SandboxCommand::RevealTo {
        object: hand,
        viewers: vec![p(2)],
    })
    .expect("reveal");
    h.apply(&SandboxCommand::MoveObject {
        object: hand,
        to: ZoneId::Library(p(1)),
        position: Position::Index(1),
        bypass_replacements: false,
        bypass_triggers: false,
    })
    .expect("move");
    let lib = h.components().zones.contents(ZoneId::Library(p(1)));
    assert_eq!(lib.len(), 3);
    assert_eq!(lib[0], a);
    assert_eq!(lib[2], b);
    // Same-zone reposition keeps the id.
    h.apply(&SandboxCommand::MoveObject {
        object: a,
        to: ZoneId::Library(p(1)),
        position: Position::Bottom,
        bypass_replacements: false,
        bypass_triggers: true,
    })
    .expect("reposition");
    assert_eq!(h.components().zones.contents(ZoneId::Library(p(1)))[2], a);
}

/// REQ-API-003: MoveObject rejects unknown objects and another player's per-player zone.
#[test]
fn req_api_003_move_object_rejections() {
    let mut h = host();
    let card = spawn(&mut h, ZoneId::Hand(p(1)), p(1));
    assert_rejected_unchanged(&mut h, &move_cmd(ObjectId::new(999), ZoneId::Exile, false));
    assert_rejected_unchanged(&mut h, &move_cmd(card, ZoneId::Graveyard(p(2)), false));
}

// ---------------------------------------------------------------------------------------------
// Group 3: MutatePlayer
// ---------------------------------------------------------------------------------------------

/// REQ-API-003: every PlayerMutation.
#[test]
fn req_api_003_mutate_player_every_variant() {
    let mut h = host();
    let restricted = ManaUnit {
        restrictions: vec![ManaRestriction::only_for(["test.purpose"])],
        ..ManaUnit::new(ManaType::Red, ObjectId::new(5))
    };
    let plain = ManaUnit::new(ManaType::Blue, ObjectId::new(6));
    mutate_player(
        &mut h,
        p(2),
        vec![
            PlayerMutation::SetLife(3),
            PlayerMutation::SetCounter {
                kind: "poison".to_owned(),
                amount: 4,
            },
            PlayerMutation::SetManaPool(vec![restricted.clone(), plain.clone()]),
            PlayerMutation::SetDesignation {
                key: "monarch".to_owned(),
                value: DesignationValue::Flag,
            },
            PlayerMutation::SetDesignation {
                key: "speed".to_owned(),
                value: DesignationValue::Int(3),
            },
            PlayerMutation::SetLandsPlayedThisTurn(2),
        ],
    )
    .expect("mutate");
    let player = h.components().game.player(p(2)).expect("player");
    assert_eq!(player.life(), 3);
    assert_eq!(player.counter("poison"), 4);
    assert_eq!(player.designation("monarch"), Some(&DesignationValue::Flag));
    assert_eq!(player.designation("speed"), Some(&DesignationValue::Int(3)));
    assert_eq!(h.mana_pool(p(2)).units(), &[restricted, plain][..]);
    assert!(h.mana_pool(p(1)).is_empty());
    assert_eq!(h.lands_played_this_turn(p(2)), 2);
    assert_eq!(h.lands_played_this_turn(p(1)), 0);

    mutate_player(
        &mut h,
        p(2),
        vec![
            PlayerMutation::SetCounter {
                kind: "poison".to_owned(),
                amount: 0,
            },
            PlayerMutation::ClearDesignation {
                key: "monarch".to_owned(),
            },
            PlayerMutation::SetManaPool(Vec::new()),
            PlayerMutation::SetLandsPlayedThisTurn(0),
        ],
    )
    .expect("mutate");
    let player = h.components().game.player(p(2)).expect("player");
    assert_eq!(player.counter("poison"), 0);
    assert!(player.counters().is_empty());
    assert_eq!(player.designation("monarch"), None);
    assert!(h.mana_pool(p(2)).is_empty());
    assert_eq!(h.lands_played_this_turn(p(2)), 0);
    assert!(h.components().lands_played.is_empty());
}

/// REQ-API-003: MutatePlayer is all-or-nothing and rejects bad input.
#[test]
fn req_api_003_mutate_player_rejections() {
    let mut h = host();
    let bad_counter = SandboxCommand::MutatePlayer {
        player: p(1),
        mutations: vec![
            PlayerMutation::SetLife(1),
            PlayerMutation::SetCounter {
                kind: "poison".to_owned(),
                amount: -1,
            },
        ],
    };
    assert_rejected_unchanged(&mut h, &bad_counter);
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::MutatePlayer {
            player: p(1),
            mutations: vec![PlayerMutation::SetDesignation {
                key: String::new(),
                value: DesignationValue::Flag,
            }],
        },
    );
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::MutatePlayer {
            player: p(1),
            mutations: vec![PlayerMutation::SetCounter {
                kind: String::new(),
                amount: 1,
            }],
        },
    );
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::MutatePlayer {
            player: p(3),
            mutations: vec![PlayerMutation::SetLife(1)],
        },
    );
}

// ---------------------------------------------------------------------------------------------
// Group 4: MutatePermanent
// ---------------------------------------------------------------------------------------------

/// REQ-API-003: the four status mutations.
#[test]
fn req_api_003_mutate_permanent_status() {
    let mut h = host();
    let id = spawn(&mut h, ZoneId::Battlefield, p(1));
    mutate(
        &mut h,
        id,
        vec![
            PermanentMutation::SetTapped(true),
            PermanentMutation::SetFlipped(true),
            PermanentMutation::SetFaceDown(true),
            PermanentMutation::SetPhasedOut(true),
        ],
    )
    .expect("mutate");
    let s = h.components().permanents.get(id).expect("perm").status();
    assert!(s.tapped && s.flipped && s.face_down && s.phased_out);
    assert!(h.components().zones.object(id).expect("r").face_down);
    mutate(
        &mut h,
        id,
        vec![
            PermanentMutation::SetTapped(false),
            PermanentMutation::SetFlipped(false),
            PermanentMutation::SetFaceDown(false),
            PermanentMutation::SetPhasedOut(false),
        ],
    )
    .expect("mutate");
    let s = h.components().permanents.get(id).expect("perm").status();
    assert!(!s.tapped && !s.flipped && !s.face_down && !s.phased_out);
    assert!(!h.components().zones.object(id).expect("r").face_down);
}

/// REQ-API-003: counters up, down, unchanged and to zero.
#[test]
fn req_api_003_mutate_permanent_counters() {
    let mut h = host();
    let id = spawn(&mut h, ZoneId::Battlefield, p(1));
    let set = |amount| PermanentMutation::SetCounter {
        kind: "charge".to_owned(),
        amount,
    };
    let count = |h: &StateSandboxHost| h.components().events.markers().counter(id, "charge");
    mutate(&mut h, id, vec![set(5)]).expect("up");
    assert_eq!(count(&h), 5);
    mutate(&mut h, id, vec![set(2)]).expect("down");
    assert_eq!(count(&h), 2);
    let log_len = h.components().events.log().len();
    mutate(&mut h, id, vec![set(2)]).expect("same");
    assert_eq!(h.components().events.log().len(), log_len);
    mutate(&mut h, id, vec![set(0)]).expect("zero");
    assert_eq!(count(&h), 0);
    assert!(h.components().events.markers().counters(id).is_empty());
    assert!(h.trigger_visible_batches().is_empty());
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::MutatePermanent {
            object: id,
            mutations: vec![set(-1)],
        },
    );
}

/// REQ-API-003: damage up, unchanged and down, other permanents' damage preserved.
#[test]
fn req_api_003_mutate_permanent_damage() {
    let mut h = host();
    let a = spawn(&mut h, ZoneId::Battlefield, p(1));
    let b = spawn(&mut h, ZoneId::Battlefield, p(2));
    let damage = |h: &StateSandboxHost, id| h.components().events.markers().damage(id);
    let start = h.components().events.log().len();
    mutate(&mut h, a, vec![PermanentMutation::SetDamage(4)]).expect("a");
    mutate(&mut h, b, vec![PermanentMutation::SetDamage(3)]).expect("b");
    assert_eq!((damage(&h, a), damage(&h, b)), (4, 3));
    mutate(&mut h, a, vec![PermanentMutation::SetDamage(4)]).expect("same");
    mutate(&mut h, a, vec![PermanentMutation::SetDamage(1)]).expect("down");
    assert_eq!((damage(&h, a), damage(&h, b)), (1, 3));
    // REQ-EVENT-001. Lowering a mark deals no damage to either permanent.
    assert_eq!(h.components().events.log().len(), start + 2);
    assert!(h.trigger_visible_batches().is_empty());
    mutate(&mut h, b, vec![PermanentMutation::SetDamage(0)]).expect("zero");
    assert_eq!((damage(&h, a), damage(&h, b)), (1, 0));
    // Sourceless damage changes no player's life.
    assert_eq!(h.components().game.player(p(1)).expect("p").life(), 20);
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::MutatePermanent {
            object: a,
            mutations: vec![PermanentMutation::SetDamage(-2)],
        },
    );
}

/// REQ-API-003: designations, attachments, controller and Memory fields.
#[test]
fn req_api_003_mutate_permanent_designation_attach_controller_memory() {
    let mut h = host();
    let host_perm = spawn(&mut h, ZoneId::Battlefield, p(1));
    let aura = spawn(&mut h, ZoneId::Battlefield, p(1));
    mutate(
        &mut h,
        aura,
        vec![
            PermanentMutation::SetDesignation {
                key: "test.marked".to_owned(),
                value: DesignationValue::Text("x".to_owned()),
            },
            PermanentMutation::Attach(AttachTarget::Permanent(host_perm)),
            PermanentMutation::SetMemoryChoice {
                key: "color".to_owned(),
                value: ChoiceValue::Color("green".to_owned()),
            },
        ],
    )
    .expect("mutate");
    let perms = &h.components().permanents;
    assert_eq!(
        perms.get(aura).expect("p").designation("test.marked"),
        Some(&DesignationValue::Text("x".to_owned()))
    );
    assert_eq!(
        perms.attached_to(aura),
        Some(AttachTarget::Permanent(host_perm))
    );
    assert_eq!(
        h.components()
            .memories
            .get(aura)
            .expect("memory")
            .choice("color"),
        Some(&ChoiceValue::Color("green".to_owned()))
    );
    mutate(
        &mut h,
        aura,
        vec![
            PermanentMutation::ClearDesignation {
                key: "test.marked".to_owned(),
            },
            PermanentMutation::Attach(AttachTarget::Player(p(2))),
        ],
    )
    .expect("mutate");
    let perms = &h.components().permanents;
    assert!(perms.get(aura).expect("p").designations().is_empty());
    assert_eq!(perms.attached_to(aura), Some(AttachTarget::Player(p(2))));
    mutate(&mut h, aura, vec![PermanentMutation::Detach]).expect("detach");
    assert_eq!(h.components().permanents.attached_to(aura), None);

    mutate(&mut h, aura, vec![PermanentMutation::SetController(p(2))]).expect("control");
    assert_eq!(
        h.components().zones.object(aura).expect("r").controller,
        p(2)
    );
    assert_eq!(
        h.components().permanents.get(aura).expect("p").controller(),
        p(2)
    );

    for bad in [
        PermanentMutation::Attach(AttachTarget::Player(p(9))),
        PermanentMutation::Attach(AttachTarget::Permanent(aura)),
        PermanentMutation::Attach(AttachTarget::Permanent(ObjectId::new(999))),
        PermanentMutation::SetController(p(9)),
        PermanentMutation::SetDesignation {
            key: String::new(),
            value: DesignationValue::Flag,
        },
        PermanentMutation::SetMemoryChoice {
            key: String::new(),
            value: ChoiceValue::Number(1),
        },
    ] {
        assert_rejected_unchanged(
            &mut h,
            &SandboxCommand::MutatePermanent {
                object: aura,
                mutations: vec![bad],
            },
        );
    }
}

/// REQ-API-003: transformation, meld and merge persist in snapshots.
#[test]
fn req_api_003_mutate_permanent_components() {
    for meld in [true, false] {
        let mut h = host();
        let a = spawn(&mut h, ZoneId::Battlefield, p(1));
        let b = spawn(&mut h, ZoneId::Battlefield, p(1));
        mutate(&mut h, a, vec![PermanentMutation::SetTransformed(true)]).expect("transform");
        assert!(h.components().permanents.get(a).expect("a").transformed);
        let (target, mutation) = if meld {
            (a, PermanentMutation::Meld { partner: b })
        } else {
            (
                b,
                PermanentMutation::Merge {
                    onto: a,
                    under: true,
                },
            )
        };
        if !meld {
            assert_rejected_unchanged(
                &mut h,
                &SandboxCommand::MutatePermanent {
                    object: target,
                    mutations: vec![
                        mutation.clone(),
                        PermanentMutation::SetMemoryChoice {
                            key: "removed".into(),
                            value: ChoiceValue::Number(1),
                        },
                    ],
                },
            );
        }
        mutate(&mut h, target, vec![mutation]).expect("combine");
        let perm = h.components().permanents.get(a).expect("combined");
        assert_eq!(perm.melded, meld);
        assert_eq!(perm.components.len(), 2);
        assert!(h.components().zones.object(b).is_none());
    }
}

/// REQ-API-003: MutatePermanent rejects an object that is not a permanent.
#[test]
fn req_api_003_mutate_permanent_unknown() {
    let mut h = host();
    let in_hand = spawn(&mut h, ZoneId::Hand(p(1)), p(1));
    for object in [in_hand, ObjectId::new(999)] {
        assert_rejected_unchanged(
            &mut h,
            &SandboxCommand::MutatePermanent {
                object,
                mutations: vec![PermanentMutation::SetTapped(true)],
            },
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Group 5: JumpToPhaseStep
// ---------------------------------------------------------------------------------------------

/// REQ-API-003: JumpToPhaseStep sets phase and step; clears the stack and combat when asked.
#[test]
fn req_api_003_jump_to_phase_step() {
    let mut comps = components();
    let card = comps.game.issue_card_id().expect("card");
    let attacker = comps
        .zones
        .create_object(
            &mut comps.ids,
            card,
            p(1),
            MoveRequest {
                controller: Some(p(1)),
                ..MoveRequest::new(ZoneKind::Battlefield)
            },
        )
        .expect("create");
    comps.permanents.enter(attacker, p(1), 0).expect("enter");
    comps
        .permanents
        .set_attack(
            attacker,
            AttackState::Attacking(Some(AttackTarget::Player(p(2)))),
        )
        .expect("attack");
    let mut h = host_from(comps);
    let spell = spawn(&mut h, ZoneId::Stack, p(1));

    h.apply(&SandboxCommand::JumpToPhaseStep {
        phase: Phase::Combat,
        step: Some(Step::DeclareBlockers),
        clear_stack: false,
        clear_combat: false,
    })
    .expect("jump");
    assert_eq!(h.components().events.phase(), Some(Phase::Combat));
    assert_eq!(h.components().events.step(), Some(Step::DeclareBlockers));
    assert!(h.components().zones.object(spell).is_some());
    assert_ne!(
        h.components().permanents.get(attacker).expect("p").combat(),
        &CombatState::default()
    );

    h.apply(&SandboxCommand::JumpToPhaseStep {
        phase: Phase::PostcombatMain,
        step: None,
        clear_stack: true,
        clear_combat: true,
    })
    .expect("jump");
    assert_eq!(h.components().events.phase(), Some(Phase::PostcombatMain));
    assert_eq!(h.components().events.step(), None);
    assert!(h.components().zones.is_empty(ZoneId::Stack));
    assert_eq!(
        h.components().permanents.get(attacker).expect("p").combat(),
        &CombatState::default()
    );
    assert!(h.trigger_visible_batches().is_empty());

    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::JumpToPhaseStep {
            phase: Phase::Beginning,
            step: Some(Step::End),
            clear_stack: true,
            clear_combat: true,
        },
    );
}

// ---------------------------------------------------------------------------------------------
// Group 6: Inject*
// ---------------------------------------------------------------------------------------------

fn continuous_node() -> Value {
    json!({"type": "RULE", "kind": "DRAW_RULE"})
}

fn replacement_node() -> Value {
    json!({"abilityId": "a", "kind": "REPLACEMENT",
        "match": {"event": "DIES", "affected": {"ref": "SELF"}},
        "replaceWith": [{"op": "SKIP"}]})
}

fn trigger_node() -> Value {
    json!({"abilityId": "a", "kind": "TRIGGERED",
        "trigger": {"mode": "STATE", "state": {"pred": "IS_CREATURE"}}, "effect": []})
}

/// REQ-API-003: each Inject* command validates and stores its node in order.
#[test]
fn req_api_003_inject_nodes_stored_in_order() {
    let mut h = host();
    let source = spawn(&mut h, ZoneId::Battlefield, p(1));
    h.apply(&SandboxCommand::InjectContinuousEffect {
        node: continuous_node(),
        controller: p(1),
        source: Some(source),
    })
    .expect("continuous");
    h.apply(&SandboxCommand::InjectReplacementEffect {
        node: replacement_node(),
        controller: p(2),
        source: None,
    })
    .expect("replacement");
    h.apply(&SandboxCommand::InjectTrigger {
        node: trigger_node(),
        controller: p(1),
        source: None,
    })
    .expect("trigger");
    let kinds: Vec<InjectedKind> = h.injected().iter().map(|n| n.kind).collect();
    assert_eq!(
        kinds,
        vec![
            InjectedKind::ContinuousEffect,
            InjectedKind::ReplacementEffect,
            InjectedKind::Trigger
        ]
    );
    assert_eq!(
        h.injected()[0],
        InjectedNode {
            kind: InjectedKind::ContinuousEffect,
            node: continuous_node(),
            controller: p(1),
            source: Some(source),
        }
    );
    assert_eq!(h.injected()[1].controller, p(2));
    assert_eq!(h.injected()[2].node, trigger_node());
}

fn inject(kind: u8, node: Value, controller: PlayerId, source: Option<ObjectId>) -> SandboxCommand {
    match kind {
        0 => SandboxCommand::InjectContinuousEffect {
            node,
            controller,
            source,
        },
        1 => SandboxCommand::InjectReplacementEffect {
            node,
            controller,
            source,
        },
        _ => SandboxCommand::InjectTrigger {
            node,
            controller,
            source,
        },
    }
}

/// REQ-API-003 (R12): malformed nodes, a wrong node kind, unknown controllers and sources are
/// rejected without a panic or a change.
#[test]
fn req_api_003_inject_rejections() {
    let mut h = host();
    for kind in 0..3 {
        assert_rejected_unchanged(&mut h, &inject(kind, json!(null), p(1), None));
        assert_rejected_unchanged(&mut h, &inject(kind, json!("x"), p(1), None));
        assert_rejected_unchanged(&mut h, &inject(kind, json!({"kind": 5}), p(1), None));
        assert_rejected_unchanged(&mut h, &inject(kind, continuous_node(), p(9), None));
        assert_rejected_unchanged(
            &mut h,
            &inject(kind, continuous_node(), p(1), Some(ObjectId::new(999))),
        );
    }
    // Each node only fits its own command.
    assert_rejected_unchanged(&mut h, &inject(0, trigger_node(), p(1), None));
    assert_rejected_unchanged(&mut h, &inject(1, continuous_node(), p(1), None));
    assert_rejected_unchanged(&mut h, &inject(2, replacement_node(), p(1), None));
    assert!(h.injected().is_empty());
}

/// A deterministic pseudo-random JSON value of bounded depth.
fn random_value(seed: &mut u64, depth: u32) -> Value {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    let pick = (*seed >> 33) % if depth == 0 { 5 } else { 7 };
    let words = [
        "kind",
        "type",
        "RULE",
        "TRIGGERED",
        "REPLACEMENT",
        "match",
        "effect",
        "x",
    ];
    let word = words[((*seed >> 13) % words.len() as u64) as usize].to_owned();
    match pick {
        0 => Value::Null,
        1 => Value::Bool(*seed & 1 == 0),
        2 => json!((*seed >> 40) as i64 - 1000),
        3 => Value::String(word),
        4 => json!(1.5),
        5 => Value::Array(
            (0..(*seed % 4))
                .map(|_| random_value(seed, depth - 1))
                .collect(),
        ),
        _ => {
            let mut map = serde_json::Map::new();
            for _ in 0..(*seed % 4) {
                let v = random_value(seed, depth - 1);
                map.insert(word.clone(), v);
            }
            Value::Object(map)
        }
    }
}

/// REQ-API-003 (R12): a bounded run of random JSON nodes never panics; each is accepted or
/// rejected.
#[test]
fn req_api_003_inject_random_nodes_never_panic() {
    let mut h = host();
    let mut seed = 0x5eed_u64;
    for i in 0..600u32 {
        let node = random_value(&mut seed, 5);
        let r = h.apply(&inject((i % 3) as u8, node, p(1), None));
        assert!(matches!(r, Ok(_) | Err(SandboxError::Rejected(_))), "{r:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Group 7: RewindToSnapshot (the executor owns it)
// ---------------------------------------------------------------------------------------------

/// REQ-API-003, REQ-CORE-005: the host refuses RewindToSnapshot; through the executor a rewind
/// restores the host components and keeps the flag.
#[test]
fn req_api_003_rewind_through_executor_on_state_host() {
    let mut h = host();
    assert_rejected_unchanged(&mut h, &SandboxCommand::RewindToSnapshot { ticks: 0 });

    let mut mode: SandboxMode<SandboxHostSnapshot> = SandboxMode::with_default_capacity();
    mode.record_tick(&h);
    let pristine = h.snapshot();
    let out = mode
        .execute(
            &mut h,
            &SandboxRequest {
                command: spawn_cmd(ZoneId::Battlefield, p(1), p(1), false),
                run_sba_and_triggers_after: true,
            },
        )
        .expect("spawn");
    let id = out.spawned.expect("id");
    assert!(out.ran_sba_and_triggers);
    assert_eq!(h.after_runs(), 1);
    assert!(h.components().permanents.get(id).is_some());
    mode.execute(
        &mut h,
        &SandboxRequest {
            command: SandboxCommand::RewindToSnapshot { ticks: 0 },
            run_sba_and_triggers_after: false,
        },
    )
    .expect("rewind");
    assert_eq!(h.snapshot(), pristine);
    assert_eq!(pristine.components(), h.components());
    assert!(mode.sandboxed());
    // Instrumentation is outside snapshots.
    assert_eq!(h.after_runs(), 1);
}

// ---------------------------------------------------------------------------------------------
// Group 8: SetLibraryOrder / RevealTo
// ---------------------------------------------------------------------------------------------

/// REQ-API-003: SetLibraryOrder reorders without new ids and drops position knowledge.
#[test]
fn req_api_003_set_library_order() {
    let mut comps = components();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let card = comps.game.issue_card_id().expect("card");
        let req = MoveRequest {
            position: Position::Bottom,
            ..MoveRequest::new(ZoneKind::Library)
        };
        ids.push(
            comps
                .zones
                .create_object(&mut comps.ids, card, p(1), req)
                .expect("create"),
        );
    }
    comps
        .knowledge
        .set_position_known(&comps.zones, p(1), p(1), 0, ids[0])
        .expect("known");
    assert_eq!(
        comps
            .knowledge
            .position_known(&comps.zones, p(1), p(1))
            .len(),
        1
    );
    let mut h = host_from(comps);
    let order = vec![ids[2], ids[0], ids[1]];
    h.apply(&SandboxCommand::SetLibraryOrder {
        player: p(1),
        order: order.clone(),
    })
    .expect("order");
    let c = h.components();
    assert_eq!(c.zones.contents(ZoneId::Library(p(1))), order);
    assert!(c.knowledge.position_known(&c.zones, p(1), p(1)).is_empty());

    for bad in [
        vec![ids[0], ids[1]],
        vec![ids[0], ids[0], ids[1]],
        vec![ids[0], ids[1], ids[2], ObjectId::new(999)],
        vec![ids[0], ids[1], ObjectId::new(999)],
    ] {
        assert_rejected_unchanged(
            &mut h,
            &SandboxCommand::SetLibraryOrder {
                player: p(1),
                order: bad,
            },
        );
    }
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::SetLibraryOrder {
            player: p(9),
            order: Vec::new(),
        },
    );
    // An empty library accepts the empty order.
    h.apply(&SandboxCommand::SetLibraryOrder {
        player: p(2),
        order: Vec::new(),
    })
    .expect("empty");
}

/// REQ-API-003: RevealTo makes exactly the listed viewers know the card; bad ids are rejected.
#[test]
fn req_api_003_reveal_to() {
    let mut h = host();
    let card = spawn(&mut h, ZoneId::Library(p(1)), p(1));
    h.apply(&SandboxCommand::RevealTo {
        object: card,
        viewers: vec![p(2), p(2)],
    })
    .expect("reveal");
    let c = h.components();
    assert_eq!(
        c.knowledge.known_to(&c.zones, card).expect("known"),
        BTreeSet::from([p(2)])
    );
    assert!(c.knowledge.can_identify(&c.zones, p(2), card).expect("p2"));
    assert!(!c.knowledge.can_identify(&c.zones, p(1), card).expect("p1"));
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::RevealTo {
            object: card,
            viewers: vec![p(1), p(9)],
        },
    );
    assert_rejected_unchanged(
        &mut h,
        &SandboxCommand::RevealTo {
            object: ObjectId::new(999),
            viewers: vec![p(1)],
        },
    );
}

// ---------------------------------------------------------------------------------------------
// Settle hook, snapshots, accessors
// ---------------------------------------------------------------------------------------------

/// REQ-API-003: the default settle only counts; a custom hook runs on the host, and its error
/// makes the executor restore the host.
#[test]
fn req_api_003_settle_hook() {
    let mut h = host();
    h.run_sba_and_triggers().expect("default");
    assert_eq!(h.after_runs(), 1);

    let hook: SandboxHook = Box::new(|host: &mut StateSandboxHost| {
        host.apply(&SandboxCommand::MutatePlayer {
            player: PlayerId::new(1),
            mutations: vec![PlayerMutation::SetLife(1)],
        })
        .map(|_| ())
    });
    let mut h = host().with_hook(hook);
    h.run_sba_and_triggers().expect("hook");
    assert_eq!(h.components().game.player(p(1)).expect("p").life(), 1);
    assert_eq!(h.after_runs(), 1);

    let failing: SandboxHook =
        Box::new(|_: &mut StateSandboxHost| Err(SandboxError::Rejected("settle".to_owned())));
    let mut h = host().with_hook(failing);
    let before = h.snapshot();
    let mut mode = SandboxMode::with_default_capacity();
    let r = mode.execute(
        &mut h,
        &SandboxRequest {
            command: spawn_cmd(ZoneId::Hand(p(1)), p(1), p(1), false),
            run_sba_and_triggers_after: true,
        },
    );
    assert_eq!(r, Err(SandboxError::Rejected("settle".to_owned())));
    assert_eq!(h.snapshot(), before);
    assert!(mode.sandboxed());
    // The hook is kept after it ran.
    assert!(h.run_sba_and_triggers().is_err());
    assert_eq!(h.after_runs(), 2);
}

/// REQ-API-003: snapshot and restore round-trip; Debug names the host; the same commands give
/// the same state (R3).
#[test]
fn req_api_003_snapshot_restore_and_determinism() {
    let script = |h: &mut StateSandboxHost| {
        let a = spawn(h, ZoneId::Hand(p(1)), p(1));
        h.apply(&move_cmd(a, ZoneId::Battlefield, false))
            .expect("move");
        let b = spawn(h, ZoneId::Battlefield, p(2));
        mutate(h, b, vec![PermanentMutation::SetDamage(2)]).expect("damage");
    };
    let mut h1 = host();
    let mut h2 = host();
    let start = h1.snapshot();
    script(&mut h1);
    script(&mut h2);
    assert_eq!(h1.snapshot(), h2.snapshot());
    h1.restore(start.clone());
    assert_eq!(h1.snapshot(), start);
    assert!(h1.trigger_visible_batches().is_empty());
    let text = format!("{h1:?}");
    assert!(text.contains("StateSandboxHost"));
    assert!(text.contains(DEF));
}
