// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Per-viewer redaction of domain events (REQ-NET-004; REQ-NET-001, REQ-CORE-004): policy rows
//! a-k of the FP-079 brief for P1, P2 and the spectator on a hand-built world with known zones
//! (T-1), a mixed batch of every non-trace event type (T-2), and the error cases (T-5).
//! Black-box: written from the brief only. Row l (the rules trace) is in
//! `spec_view_events_trace.rs`.

#[path = "spec_view_events_support.rs"]
mod esupport;

use esupport::*;
use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::view::{
    DesignationValueView, EngineDomainEvent as E, EventZone, Holder, HolderKind, HolderView,
    OmniscientEvent as O, PlayerLeftReason, TriggerRemovedReason, ViewError, Viewer,
    events_to_json, events_to_msgpack, redact_events,
};

/// Redacts `events` for `v` in the fixture.
fn rd(fx: &Fixture, events: &[O], v: Viewer) -> Vec<E> {
    redact_events(&fx.w.source(), events, v).expect("redact_events")
}

/// Asserts the single event `ev` redacts to `exp[0]` for P1, `exp[1]` for P2 and `exp[2]` for
/// the spectator, and that the brief's reference model agrees.
fn per_viewer(fx: &Fixture, ev: O, exp: [E; 3]) {
    for (v, e) in Fixture::viewers().into_iter().zip(exp) {
        let got = rd(fx, std::slice::from_ref(&ev), v);
        assert_eq!(got, vec![e.clone()], "{v:?} for {ev:?}");
        assert_eq!(
            model(&ev_oracle(&fx.w, v), &ev),
            e,
            "test model for {v:?} (test self-check)"
        );
    }
}

fn obj_holder(id: Option<String>) -> HolderView {
    HolderView {
        kind: HolderKind::Object,
        id,
    }
}

fn player_holder(p: PlayerId) -> HolderView {
    HolderView {
        kind: HolderKind::Player,
        id: Some(pstr(p)),
    }
}

/// REQ-NET-004, REQ-CORE-004: the fixture oracle is what the brief defines (own hand visible,
/// opponent hand and libraries never; face-down permanents visible, identified by their
/// controller and through `add_known`; a face-down exile card identified through `grant_look`).
#[test]
fn events_fixture_visibility_table() {
    let fx = Fixture::new();
    let [o1, o2, os] = Fixture::viewers().map(|v| ev_oracle(&fx.w, v));
    for id in [fx.l1, fx.l1b, fx.l2, fx.l2b, UNKNOWN_A] {
        assert!(!o1.vis(id) && !o2.vis(id) && !os.vis(id));
    }
    assert!(o1.idf(fx.h1) && !o2.vis(fx.h1) && !os.vis(fx.h1));
    assert!(o2.idf(fx.h2) && !o1.vis(fx.h2) && !os.vis(fx.h2));
    for id in [fx.bf1_up, fx.bf2_up, fx.st, fx.gy, fx.ex] {
        assert!(o1.idf(id) && o2.idf(id) && os.idf(id));
    }
    assert!(o1.idf(fx.bf1_down) && o2.vis(fx.bf1_down) && !o2.idf(fx.bf1_down));
    assert!(os.vis(fx.bf1_down) && !os.idf(fx.bf1_down));
    assert!(o1.idf(fx.bf2_down) && o2.idf(fx.bf2_down) && !os.idf(fx.bf2_down));
    assert!(os.vis(fx.bf2_down));
    assert!(o2.idf(fx.ex_down) && o1.vis(fx.ex_down) && !o1.idf(fx.ex_down));
    assert!(os.vis(fx.ex_down) && !os.idf(fx.ex_down));
}

/// REQ-NET-004 row a: TriggerPutOnStack. controllerId always; sourceId / stackObjectId iff
/// visible; abilityId iff the source is identified (face-down source: withheld unless the
/// viewer controls it or knows it through `add_known`).
#[test]
fn events_row_a_trigger_put_on_stack() {
    let fx = Fixture::new();
    let tp = |src: Option<String>, st: Option<String>, ab: Option<&str>| E::TriggerPutOnStack {
        controller_id: pstr(P1),
        source_id: src,
        stack_object_id: st,
        announcement: None,
        ability_id: ab.map(str::to_string),
    };
    // Face-down source controlled by P1.
    per_viewer(
        &fx,
        O::TriggerPutOnStack {
            controller: P1,
            source: fx.bf1_down,
            stack_object: fx.st,
            announcement: None,
            ability_id: "test.abil_fd1".into(),
        },
        [
            tp(so(fx.bf1_down), so(fx.st), Some("test.abil_fd1")),
            tp(so(fx.bf1_down), so(fx.st), None),
            tp(so(fx.bf1_down), so(fx.st), None),
        ],
    );
    // Source in P1's hand, stack object id hidden (a library object).
    per_viewer(
        &fx,
        O::TriggerPutOnStack {
            controller: P1,
            source: fx.h1,
            stack_object: fx.l2,
            announcement: None,
            ability_id: "test.abil_hand".into(),
        },
        [
            tp(so(fx.h1), None, Some("test.abil_hand")),
            tp(None, None, None),
            tp(None, None, None),
        ],
    );
    // P2's face-down permanent, known to P1 through add_known.
    per_viewer(
        &fx,
        O::TriggerPutOnStack {
            controller: P1,
            source: fx.bf2_down,
            stack_object: fx.st,
            announcement: None,
            ability_id: "test.abil_fd2".into(),
        },
        [
            tp(so(fx.bf2_down), so(fx.st), Some("test.abil_fd2")),
            tp(so(fx.bf2_down), so(fx.st), Some("test.abil_fd2")),
            tp(so(fx.bf2_down), so(fx.st), None),
        ],
    );
    // A face-up public source: everyone.
    per_viewer(
        &fx,
        O::TriggerPutOnStack {
            controller: P1,
            source: fx.gy,
            stack_object: fx.st,
            announcement: None,
            ability_id: "test.abil_gy".into(),
        },
        [
            tp(so(fx.gy), so(fx.st), Some("test.abil_gy")),
            tp(so(fx.gy), so(fx.st), Some("test.abil_gy")),
            tp(so(fx.gy), so(fx.st), Some("test.abil_gy")),
        ],
    );
    // A card of P2's hand P1 knows (add_known) is still not visible to P1.
    per_viewer(
        &fx,
        O::TriggerPutOnStack {
            controller: P1,
            source: fx.h2,
            stack_object: UNKNOWN_A,
            announcement: None,
            ability_id: "test.abil_h2".into(),
        },
        [
            tp(None, None, None),
            tp(so(fx.h2), None, Some("test.abil_h2")),
            tp(None, None, None),
        ],
    );
}

/// REQ-NET-004 row a: TriggerRemoved, both reasons; a face-down exile source identified only
/// by the player granted a look (`grant_look`).
#[test]
fn events_row_a_trigger_removed() {
    let fx = Fixture::new();
    let tr = |src: Option<String>, ab: Option<&str>, reason: &str| E::TriggerRemoved {
        controller_id: pstr(P2),
        source_id: src,
        ability_id: ab.map(str::to_string),
        reason: reason.to_string(),
    };
    per_viewer(
        &fx,
        O::TriggerRemoved {
            controller: P2,
            source: fx.ex_down,
            ability_id: "test.abil_exd".into(),
            reason: TriggerRemovedReason::NoLegalTargets,
        },
        [
            tr(so(fx.ex_down), None, "NO_LEGAL_TARGETS"),
            tr(so(fx.ex_down), Some("test.abil_exd"), "NO_LEGAL_TARGETS"),
            tr(so(fx.ex_down), None, "NO_LEGAL_TARGETS"),
        ],
    );
    per_viewer(
        &fx,
        O::TriggerRemoved {
            controller: P2,
            source: fx.bf2_up,
            ability_id: "test.abil_up".into(),
            reason: TriggerRemovedReason::InterveningIfFalse,
        },
        [
            tr(so(fx.bf2_up), Some("test.abil_up"), "INTERVENING_IF_FALSE"),
            tr(so(fx.bf2_up), Some("test.abil_up"), "INTERVENING_IF_FALSE"),
            tr(so(fx.bf2_up), Some("test.abil_up"), "INTERVENING_IF_FALSE"),
        ],
    );
    per_viewer(
        &fx,
        O::TriggerRemoved {
            controller: P2,
            source: fx.l1,
            ability_id: "test.abil_lib".into(),
            reason: TriggerRemovedReason::InterveningIfFalse,
        },
        [
            tr(None, None, "INTERVENING_IF_FALSE"),
            tr(None, None, "INTERVENING_IF_FALSE"),
            tr(None, None, "INTERVENING_IF_FALSE"),
        ],
    );
}

/// REQ-NET-004 row b: CostPaid. playerId and costKinds always; sourceId iff visible; objectIds
/// the visible ones in input order; withheldObjectCount the rest.
#[test]
fn events_row_b_cost_paid() {
    let fx = Fixture::new();
    let kinds = vec!["TEST_COST_TAP".to_string(), "TEST_COST_DISCARD".to_string()];
    let cp = |src: Option<String>, ids: Vec<ObjectId>, withheld: u64| E::CostPaid {
        player_id: pstr(P1),
        source_id: src,
        cost_kinds: kinds.clone(),
        object_ids: ids.into_iter().map(ostr).collect(),
        withheld_object_count: withheld,
    };
    per_viewer(
        &fx,
        O::CostPaid {
            player: P1,
            source: fx.h1,
            cost_kinds: kinds.clone(),
            objects: vec![
                fx.gy,
                fx.h1b,
                fx.l1,
                fx.h2,
                fx.bf1_down,
                UNKNOWN_A,
                fx.bf1_up,
            ],
        },
        [
            cp(so(fx.h1), vec![fx.gy, fx.h1b, fx.bf1_down, fx.bf1_up], 3),
            // P2 sees its own hand card h2.
            cp(None, vec![fx.gy, fx.h2, fx.bf1_down, fx.bf1_up], 3),
            cp(None, vec![fx.gy, fx.bf1_down, fx.bf1_up], 4),
        ],
    );
    per_viewer(
        &fx,
        O::CostPaid {
            player: P1,
            source: fx.bf1_up,
            cost_kinds: kinds.clone(),
            objects: vec![],
        },
        [
            cp(so(fx.bf1_up), vec![], 0),
            cp(so(fx.bf1_up), vec![], 0),
            cp(so(fx.bf1_up), vec![], 0),
        ],
    );
}

/// REQ-NET-004 row c: DesignationChanged. Player holder: all shown. Visible object holder:
/// all shown (a face-down permanent's existence is public). Hidden object holder: designation
/// and value null, holder `{kind: OBJECT, id: null}`.
#[test]
fn events_row_c_designation_changed() {
    let fx = Fixture::new();
    let shown = |d: &str, h: HolderView, v: Option<DesignationValueView>| E::DesignationChanged {
        designation: Some(d.to_string()),
        holder: h,
        value: v,
    };
    let hidden = E::DesignationChanged {
        designation: None,
        holder: obj_holder(None),
        value: None,
    };
    let flag = Some(DesignationValueView::Flag(true));
    per_viewer(
        &fx,
        O::DesignationChanged {
            designation: "TEST_DESIG_P".into(),
            holder: Holder::Player(P2),
            value: flag.clone(),
        },
        [
            shown("TEST_DESIG_P", player_holder(P2), flag.clone()),
            shown("TEST_DESIG_P", player_holder(P2), flag.clone()),
            shown("TEST_DESIG_P", player_holder(P2), flag.clone()),
        ],
    );
    let three = Some(DesignationValueView::Int(3));
    per_viewer(
        &fx,
        O::DesignationChanged {
            designation: "TEST_DESIG_O".into(),
            holder: Holder::Object(fx.bf1_down),
            value: three.clone(),
        },
        [
            shown("TEST_DESIG_O", obj_holder(so(fx.bf1_down)), three.clone()),
            shown("TEST_DESIG_O", obj_holder(so(fx.bf1_down)), three.clone()),
            shown("TEST_DESIG_O", obj_holder(so(fx.bf1_down)), three.clone()),
        ],
    );
    let text = Some(DesignationValueView::Text("test.dval_hand".into()));
    per_viewer(
        &fx,
        O::DesignationChanged {
            designation: "TEST_DESIG_H".into(),
            holder: Holder::Object(fx.h1),
            value: text.clone(),
        },
        [
            shown("TEST_DESIG_H", obj_holder(so(fx.h1)), text.clone()),
            hidden.clone(),
            hidden.clone(),
        ],
    );
    per_viewer(
        &fx,
        O::DesignationChanged {
            designation: "TEST_DESIG_L".into(),
            holder: Holder::Object(fx.l2),
            value: None,
        },
        [hidden.clone(), hidden.clone(), hidden.clone()],
    );
    per_viewer(
        &fx,
        O::DesignationChanged {
            designation: "TEST_DESIG_N".into(),
            holder: Holder::Object(fx.gy),
            value: None,
        },
        [
            shown("TEST_DESIG_N", obj_holder(so(fx.gy)), None),
            shown("TEST_DESIG_N", obj_holder(so(fx.gy)), None),
            shown("TEST_DESIG_N", obj_holder(so(fx.gy)), None),
        ],
    );
}

/// REQ-NET-004 row d: Transform. objectId iff visible; faceIndex iff identified (face-down
/// object the viewer cannot identify: null).
#[test]
fn events_row_d_transform() {
    let fx = Fixture::new();
    let t = |o: Option<String>, f: Option<u32>| E::Transform {
        object_id: o,
        face_index: f,
    };
    per_viewer(
        &fx,
        O::Transform {
            object: fx.bf1_down,
            face_index: 1,
        },
        [
            t(so(fx.bf1_down), Some(1)),
            t(so(fx.bf1_down), None),
            t(so(fx.bf1_down), None),
        ],
    );
    per_viewer(
        &fx,
        O::Transform {
            object: fx.bf2_up,
            face_index: 0,
        },
        [
            t(so(fx.bf2_up), Some(0)),
            t(so(fx.bf2_up), Some(0)),
            t(so(fx.bf2_up), Some(0)),
        ],
    );
    per_viewer(
        &fx,
        O::Transform {
            object: fx.ex_down,
            face_index: 2,
        },
        [
            t(so(fx.ex_down), None),
            t(so(fx.ex_down), Some(2)),
            t(so(fx.ex_down), None),
        ],
    );
    per_viewer(
        &fx,
        O::Transform {
            object: fx.l1,
            face_index: 1,
        },
        [t(None, None), t(None, None), t(None, None)],
    );
    per_viewer(
        &fx,
        O::Transform {
            object: fx.h2,
            face_index: 1,
        },
        [t(None, None), t(so(fx.h2), Some(1)), t(None, None)],
    );
}

/// REQ-NET-004 row e: Merge and Meld. resultId iff visible; list the visible ids in input
/// order; withheldCount the rest.
#[test]
fn events_row_e_merge_meld() {
    let fx = Fixture::new();
    let mg = |r: Option<String>, ids: Vec<ObjectId>, w: u64| E::Merge {
        result_id: r,
        merged_ids: ids.into_iter().map(ostr).collect(),
        withheld_count: w,
    };
    per_viewer(
        &fx,
        O::Merge {
            result: fx.bf1_up,
            merged: vec![fx.h1, fx.bf2_down, fx.l2, fx.bf1_up],
        },
        [
            mg(so(fx.bf1_up), vec![fx.h1, fx.bf2_down, fx.bf1_up], 1),
            mg(so(fx.bf1_up), vec![fx.bf2_down, fx.bf1_up], 2),
            mg(so(fx.bf1_up), vec![fx.bf2_down, fx.bf1_up], 2),
        ],
    );
    let ml = |r: Option<String>, ids: Vec<ObjectId>, w: u64| E::Meld {
        result_id: r,
        part_ids: ids.into_iter().map(ostr).collect(),
        withheld_count: w,
    };
    per_viewer(
        &fx,
        O::Meld {
            result: UNKNOWN_A,
            parts: vec![fx.bf2_up, fx.bf1_up],
        },
        [
            ml(None, vec![fx.bf2_up, fx.bf1_up], 0),
            ml(None, vec![fx.bf2_up, fx.bf1_up], 0),
            ml(None, vec![fx.bf2_up, fx.bf1_up], 0),
        ],
    );
    per_viewer(
        &fx,
        O::Meld {
            result: fx.h2,
            parts: vec![fx.h2b, fx.ex_down, UNKNOWN_B],
        },
        [
            ml(None, vec![fx.ex_down], 2),
            ml(so(fx.h2), vec![fx.h2b, fx.ex_down], 1),
            ml(None, vec![fx.ex_down], 2),
        ],
    );
}

/// REQ-NET-004 row f: ControlChanged. objectId iff visible; both players always.
#[test]
fn events_row_f_control_changed() {
    let fx = Fixture::new();
    let cc = |o: Option<String>| E::ControlChanged {
        object_id: o,
        from_player_id: pstr(P2),
        to_player_id: pstr(P1),
    };
    per_viewer(
        &fx,
        O::ControlChanged {
            object: fx.bf2_down,
            from: P2,
            to: P1,
        },
        [
            cc(so(fx.bf2_down)),
            cc(so(fx.bf2_down)),
            cc(so(fx.bf2_down)),
        ],
    );
    per_viewer(
        &fx,
        O::ControlChanged {
            object: fx.l1b,
            from: P2,
            to: P1,
        },
        [cc(None), cc(None), cc(None)],
    );
    per_viewer(
        &fx,
        O::ControlChanged {
            object: fx.h1b,
            from: P2,
            to: P1,
        },
        [cc(so(fx.h1b)), cc(None), cc(None)],
    );
}

/// REQ-NET-004 row g: AttachmentChanged. attachmentId iff visible; None stays null; a player
/// holder is shown; an object holder shows its id iff visible, else `{kind: OBJECT, id: null}`.
#[test]
fn events_row_g_attachment_changed() {
    let fx = Fixture::new();
    let ac =
        |a: Option<String>, f: Option<HolderView>, t: Option<HolderView>| E::AttachmentChanged {
            attachment_id: a,
            from: f,
            to: t,
        };
    per_viewer(
        &fx,
        O::AttachmentChanged {
            attachment: fx.bf1_up,
            from: None,
            to: Some(Holder::Object(fx.bf2_down)),
        },
        [
            ac(so(fx.bf1_up), None, Some(obj_holder(so(fx.bf2_down)))),
            ac(so(fx.bf1_up), None, Some(obj_holder(so(fx.bf2_down)))),
            ac(so(fx.bf1_up), None, Some(obj_holder(so(fx.bf2_down)))),
        ],
    );
    per_viewer(
        &fx,
        O::AttachmentChanged {
            attachment: fx.h1,
            from: Some(Holder::Player(P2)),
            to: Some(Holder::Object(fx.l2)),
        },
        [
            ac(so(fx.h1), Some(player_holder(P2)), Some(obj_holder(None))),
            ac(None, Some(player_holder(P2)), Some(obj_holder(None))),
            ac(None, Some(player_holder(P2)), Some(obj_holder(None))),
        ],
    );
    per_viewer(
        &fx,
        O::AttachmentChanged {
            attachment: fx.ex,
            from: Some(Holder::Object(fx.h2)),
            to: None,
        },
        [
            ac(so(fx.ex), Some(obj_holder(None)), None),
            ac(so(fx.ex), Some(obj_holder(so(fx.h2))), None),
            ac(so(fx.ex), Some(obj_holder(None)), None),
        ],
    );
}

/// REQ-NET-004 row h: PlayerLeftGame (each reason) and ShortcutApplied: all fields always.
#[test]
fn events_row_h_player_left_and_shortcut() {
    let fx = Fixture::new();
    for (r, s) in [
        (PlayerLeftReason::Conceded, "CONCEDED"),
        (PlayerLeftReason::TimedOut, "TIMED_OUT"),
        (PlayerLeftReason::LostTheGame, "LOST_THE_GAME"),
    ] {
        let e = E::PlayerLeftGame {
            player_id: pstr(P2),
            reason: s.to_string(),
        };
        per_viewer(
            &fx,
            O::PlayerLeftGame {
                player: P2,
                reason: r,
            },
            [e.clone(), e.clone(), e],
        );
    }
    let e = E::ShortcutApplied {
        player_id: pstr(P1),
        iterations: 1_000_000_007,
    };
    per_viewer(
        &fx,
        O::ShortcutApplied {
            player: P1,
            iterations: 1_000_000_007,
        },
        [e.clone(), e.clone(), e],
    );
}

/// REQ-NET-004, REQ-CORE-004 row i: EngineFault. kind always; details ALWAYS null; the
/// details marker appears in neither encoding for any viewer.
#[test]
fn events_row_i_engine_fault() {
    let fx = Fixture::new();
    let marker = "test.SECRET_FAULT_MARKER_81";
    let details = format!("{marker} {} {}", ostr(fx.l1), ostr(fx.h2));
    let e = E::EngineFault {
        kind: "TEST_FAULT_KIND".to_string(),
        details: None,
    };
    let ev = O::EngineFault {
        kind: "TEST_FAULT_KIND".into(),
        details: details.clone(),
    };
    per_viewer(&fx, ev.clone(), [e.clone(), e.clone(), e]);
    for v in Fixture::viewers() {
        let out = rd(&fx, std::slice::from_ref(&ev), v);
        let json = events_to_json(&out).expect("json");
        let mp = events_to_msgpack(&out).expect("msgpack");
        assert!(!json.contains(marker), "{v:?}: marker in JSON");
        assert!(
            !contains_bytes(&mp, marker.as_bytes()),
            "{v:?}: marker in MessagePack"
        );
        assert!(!json.contains(&ostr(fx.l1)), "{v:?}: hidden id in JSON");
        assert!(
            !contains_bytes(&mp, ostr(fx.l1).as_bytes()),
            "{v:?}: hidden id in MessagePack"
        );
        let val: serde_json::Value = serde_json::from_str(&json).expect("json");
        assert!(val[0]["details"].is_null());
    }
}

/// REQ-NET-004, REQ-NET-001 row j: CardsDrawn. The drawing player sees the count and its
/// visible ids in input order; every other viewer sees playerId and count only (objectIds
/// empty, even for an object that is public by now).
#[test]
fn events_row_j_cards_drawn() {
    let fx = Fixture::new();
    let cd = |ids: Vec<ObjectId>| E::CardsDrawn {
        player_id: pstr(P1),
        count: 4,
        object_ids: ids.into_iter().map(ostr).collect(),
    };
    per_viewer(
        &fx,
        O::CardsDrawn {
            player: P1,
            objects: vec![fx.h1b, fx.gy, fx.l1, fx.h1],
        },
        [cd(vec![fx.h1b, fx.gy, fx.h1]), cd(vec![]), cd(vec![])],
    );
    let cd2 = |ids: Vec<ObjectId>| E::CardsDrawn {
        player_id: pstr(P2),
        count: 2,
        object_ids: ids.into_iter().map(ostr).collect(),
    };
    per_viewer(
        &fx,
        O::CardsDrawn {
            player: P2,
            objects: vec![fx.h2, fx.h2b],
        },
        [cd2(vec![]), cd2(vec![fx.h2, fx.h2b]), cd2(vec![])],
    );
    per_viewer(
        &fx,
        O::CardsDrawn {
            player: P2,
            objects: vec![],
        },
        [
            E::CardsDrawn {
                player_id: pstr(P2),
                count: 0,
                object_ids: vec![],
            },
            E::CardsDrawn {
                player_id: pstr(P2),
                count: 0,
                object_ids: vec![],
            },
            E::CardsDrawn {
                player_id: pstr(P2),
                count: 0,
                object_ids: vec![],
            },
        ],
    );
}

/// REQ-NET-004, REQ-NET-001, REQ-CORE-004 row k: LookedAtCards, the "P1 looked at a card"
/// case. The looker sees count, zone and its visible ids; everyone else sees playerId, count
/// and zone with no ids, and their bytes contain neither the card's OBJ id nor any identity.
#[test]
fn events_row_k_looked_at_cards() {
    let fx = Fixture::new();
    let la = |p: PlayerId, n: u64, z: &str, ids: Vec<ObjectId>| E::LookedAtCards {
        player_id: pstr(p),
        count: n,
        zone: z.to_string(),
        object_ids: ids.into_iter().map(ostr).collect(),
    };
    // P1 looks at the top of its own library: a library object is never visible.
    let top = O::LookedAtCards {
        player: P1,
        objects: vec![fx.l1],
        zone: EventZone::Library,
    };
    per_viewer(
        &fx,
        top.clone(),
        [
            la(P1, 1, "LIBRARY", vec![]),
            la(P1, 1, "LIBRARY", vec![]),
            la(P1, 1, "LIBRARY", vec![]),
        ],
    );
    // P1 looks at a card of P2's hand.
    let hand = O::LookedAtCards {
        player: P1,
        objects: vec![fx.h2],
        zone: EventZone::Hand,
    };
    per_viewer(
        &fx,
        hand.clone(),
        [
            la(P1, 1, "HAND", vec![]),
            la(P1, 1, "HAND", vec![]),
            la(P1, 1, "HAND", vec![]),
        ],
    );
    // The other viewers' bytes contain neither the OBJ id nor any identity of the card.
    for (ev, id) in [(&top, fx.l1), (&hand, fx.h2)] {
        let r = *fx.w.zones.object(id).expect("object");
        let d = &fx.w.defs[&r.card];
        let mut needles = vec![
            ostr(id),
            cstr(r.card),
            d.card_def_id.clone(),
            d.definition_hash.clone(),
        ];
        needles.extend(d.faces.iter().map(|f| f.name.clone()));
        if let Some(m) = fx.w.memo.get(&id) {
            needles.push(m.clone());
        }
        for v in [Viewer::Player(P2), Viewer::Spectator] {
            let out = rd(&fx, std::slice::from_ref(ev), v);
            let json = events_to_json(&out).expect("json");
            let mp = events_to_msgpack(&out).expect("msgpack");
            for n in &needles {
                assert!(!json.contains(n.as_str()), "{v:?}: {n} in JSON");
                assert!(
                    !contains_bytes(&mp, n.as_bytes()),
                    "{v:?}: {n} in MessagePack"
                );
            }
        }
    }
    // The looker sees the visible ids it looked at; nobody else does.
    per_viewer(
        &fx,
        O::LookedAtCards {
            player: P2,
            objects: vec![fx.ex_down, fx.l2, fx.bf1_down],
            zone: EventZone::Exile,
        },
        [
            la(P2, 3, "EXILE", vec![]),
            la(P2, 3, "EXILE", vec![fx.ex_down, fx.bf1_down]),
            la(P2, 3, "EXILE", vec![]),
        ],
    );
    for (z, s) in [
        (EventZone::Battlefield, "BATTLEFIELD"),
        (EventZone::Graveyard, "GRAVEYARD"),
        (EventZone::Stack, "STACK"),
        (EventZone::Command, "COMMAND"),
    ] {
        per_viewer(
            &fx,
            O::LookedAtCards {
                player: P1,
                objects: vec![fx.gy],
                zone: z,
            },
            [
                la(P1, 1, s, vec![fx.gy]),
                la(P1, 1, s, vec![]),
                la(P1, 1, s, vec![]),
            ],
        );
    }
}

/// One event of each of the 14 non-trace types.
fn mixed_batch(fx: &Fixture) -> Vec<O> {
    vec![
        O::LookedAtCards {
            player: P2,
            objects: vec![fx.h2, fx.l2],
            zone: EventZone::Library,
        },
        O::TriggerPutOnStack {
            controller: P1,
            source: fx.bf1_down,
            stack_object: fx.st,
            announcement: None,
            ability_id: "test.abil_mx1".into(),
        },
        O::EngineFault {
            kind: "TEST_FAULT".into(),
            details: "test.SECRET_mixed".into(),
        },
        O::TriggerRemoved {
            controller: P2,
            source: fx.bf2_up,
            ability_id: "test.abil_mx2".into(),
            reason: TriggerRemovedReason::NoLegalTargets,
        },
        O::CostPaid {
            player: P1,
            source: fx.bf1_up,
            cost_kinds: vec!["TEST_COST".into()],
            objects: vec![fx.h1, fx.l1],
        },
        O::DesignationChanged {
            designation: "TEST_DESIG".into(),
            holder: Holder::Object(fx.h2),
            value: Some(DesignationValueView::Int(2)),
        },
        O::Transform {
            object: fx.bf2_down,
            face_index: 1,
        },
        O::Merge {
            result: fx.bf1_up,
            merged: vec![fx.h1b],
        },
        O::Meld {
            result: fx.bf2_up,
            parts: vec![fx.gy, fx.l2b],
        },
        O::ControlChanged {
            object: fx.ex,
            from: P1,
            to: P2,
        },
        O::AttachmentChanged {
            attachment: fx.bf1_up,
            from: Some(Holder::Player(P1)),
            to: Some(Holder::Object(fx.bf2_up)),
        },
        O::ShortcutApplied {
            player: P2,
            iterations: 3,
        },
        O::CardsDrawn {
            player: P1,
            objects: vec![fx.h1],
        },
        O::PlayerLeftGame {
            player: P2,
            reason: PlayerLeftReason::TimedOut,
        },
        // A repeated type keeps its position too.
        O::Transform {
            object: fx.l1,
            face_index: 0,
        },
    ]
}

/// REQ-NET-004: every non-trace event type in one mixed batch; the output has the input's
/// length and order (never dropped or merged), equals the model, is the same when redacted
/// twice, and the input is unchanged.
#[test]
fn events_mixed_batch_order_and_purity() {
    let fx = Fixture::new();
    let batch = mixed_batch(&fx);
    let types: std::collections::BTreeSet<&str> = batch.iter().map(wire_type).collect();
    assert_eq!(types.len(), 14, "all 14 non-trace types are present");
    let before = batch.clone();
    for v in Fixture::viewers() {
        let a = rd(&fx, &batch, v);
        let b = rd(&fx, &batch, v);
        assert_eq!(a, b, "{v:?}: deterministic");
        assert_eq!(batch, before, "the input is unchanged");
        assert_eq!(a.len(), batch.len(), "{v:?}: one entry per input");
        let o = ev_oracle(&fx.w, v);
        for (i, (inp, out)) in batch.iter().zip(&a).enumerate() {
            assert_eq!(out_type(out), wire_type(inp), "{v:?}: event {i} order");
            assert_eq!(out, &model(&o, inp), "{v:?}: event {i}");
        }
        // A separately built identical world gives the same result.
        let fx2 = Fixture::new();
        assert_eq!(rd(&fx2, &batch, v), a, "{v:?}: same inputs, same output");
    }
}

/// REQ-NET-004: `Viewer::Player(99)` is refused with `UnknownPlayer`, even for an empty slice;
/// a spectator is always valid.
#[test]
fn events_unknown_player_is_refused() {
    let fx = Fixture::new();
    let batch = mixed_batch(&fx);
    let bad = PlayerId::new(99);
    assert_eq!(
        redact_events(&fx.w.source(), &batch, Viewer::Player(bad)),
        Err(ViewError::UnknownPlayer(bad))
    );
    assert_eq!(
        redact_events(&fx.w.source(), &[], Viewer::Player(bad)),
        Err(ViewError::UnknownPlayer(bad))
    );
    let err = redact_events(&fx.w.source(), &batch, Viewer::Player(bad)).unwrap_err();
    let msg = err.to_string();
    assert!(
        !msg.contains("SECRET"),
        "the error names no hidden input: {msg}"
    );
    assert!(!msg.contains(&ostr(fx.l1)) && !msg.contains(&ostr(fx.h2)));
    assert!(redact_events(&fx.w.source(), &batch, Viewer::Spectator).is_ok());
    // A spectator is valid even in a world without objects.
    let empty = World::new(3);
    assert!(redact_events(&empty.source(), &batch, Viewer::Spectator).is_ok());
}

/// REQ-NET-004: an empty event slice gives an empty vector for every viewer.
#[test]
fn events_empty_slice_gives_empty_vector() {
    let fx = Fixture::new();
    for v in Fixture::viewers() {
        assert_eq!(rd(&fx, &[], v), Vec::<E>::new(), "{v:?}");
    }
}

/// REQ-NET-004, REQ-CORE-004: object ids unknown to the zones never panic and are treated as
/// not visible, in every field that carries an object id.
#[test]
fn events_unknown_object_ids_are_not_visible() {
    let fx = Fixture::new();
    let u = UNKNOWN_A;
    let batch = vec![
        O::TriggerPutOnStack {
            controller: P1,
            source: u,
            stack_object: UNKNOWN_B,
            announcement: None,
            ability_id: "test.abil_unk".into(),
        },
        O::TriggerRemoved {
            controller: P1,
            source: u,
            ability_id: "test.abil_unk2".into(),
            reason: TriggerRemovedReason::InterveningIfFalse,
        },
        O::CostPaid {
            player: P1,
            source: u,
            cost_kinds: vec![],
            objects: vec![u, UNKNOWN_B],
        },
        O::DesignationChanged {
            designation: "TEST_D".into(),
            holder: Holder::Object(u),
            value: Some(DesignationValueView::Flag(false)),
        },
        O::Transform {
            object: u,
            face_index: 4,
        },
        O::Merge {
            result: u,
            merged: vec![u],
        },
        O::Meld {
            result: u,
            parts: vec![UNKNOWN_B],
        },
        O::ControlChanged {
            object: u,
            from: P1,
            to: P2,
        },
        O::AttachmentChanged {
            attachment: u,
            from: Some(Holder::Object(UNKNOWN_B)),
            to: Some(Holder::Object(u)),
        },
        O::CardsDrawn {
            player: P1,
            objects: vec![u],
        },
        O::LookedAtCards {
            player: P1,
            objects: vec![u],
            zone: EventZone::Hand,
        },
        O::Transform {
            object: ObjectId::new(u64::MAX),
            face_index: u32::MAX,
        },
    ];
    for v in Fixture::viewers() {
        let out = rd(&fx, &batch, v);
        let o = ev_oracle(&fx.w, v);
        assert_eq!(out.len(), batch.len());
        for (inp, got) in batch.iter().zip(&out) {
            assert_eq!(got, &model(&o, inp), "{v:?}");
        }
        let json = events_to_json(&out).expect("json");
        assert!(!json.contains("OBJ_"), "{v:?}: no unknown id shown: {json}");
        assert!(!json.contains("test.abil_unk"), "{v:?}: no ability id");
    }
}
