// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Wire format and codecs of the domain events (REQ-NET-004; R12): exact `type` strings and
//! camelCase members (absent values are `null`, never omitted; no floats), byte-stable
//! encodings, JSON / MessagePack round trips, strict decoders (unknown members, unknown or
//! missing `type`, oversize input, trailing bytes, deep nesting), a bounded deterministic
//! random-bytes run that never panics, and error texts free of hidden information.
//! Black-box: written from the FP-079 brief only (requirement T-4). No timing is asserted (R7).

#[path = "spec_view_events_support.rs"]
mod esupport;

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

use esupport::*;
use fineprint_core::view::{
    DesignationValueView, EngineDomainEvent, EventZone, Holder, MAX_VIEW_BYTES, MAX_VIEW_DEPTH,
    OmniscientEvent as O, PlayerLeftReason, TriggerRemovedReason, ViewError, Viewer,
    events_from_json, events_from_msgpack, events_to_json, events_to_msgpack, redact_events,
};
use serde_json::{Value, json};

const MARKER: &str = "test.SECRET_WIRE_MARKER_79";

/// One event of each non-trace type, with hidden objects so that a non-owner sees nulls.
fn batch(fx: &Fixture) -> Vec<O> {
    vec![
        O::TriggerPutOnStack {
            controller: P1,
            source: fx.h1,
            stack_object: fx.l1,
            ability_id: "test.abil_w1".into(),
            announcement: None,
        },
        O::TriggerRemoved {
            controller: P1,
            source: fx.l1,
            ability_id: "test.abil_w2".into(),
            reason: TriggerRemovedReason::InterveningIfFalse,
        },
        O::CostPaid {
            player: P1,
            source: fx.h1,
            cost_kinds: vec!["TEST_COST".into()],
            objects: vec![fx.h1b, fx.gy],
        },
        O::DesignationChanged {
            designation: "TEST_DESIG".into(),
            holder: Holder::Object(fx.h1),
            value: Some(DesignationValueView::Int(1)),
        },
        O::Transform {
            object: fx.bf1_down,
            face_index: 1,
        },
        O::Merge {
            result: fx.h1,
            merged: vec![fx.h1b, fx.bf1_up],
        },
        O::Meld {
            result: fx.l1,
            parts: vec![fx.bf1_up],
        },
        O::ControlChanged {
            object: fx.h1,
            from: P1,
            to: P2,
        },
        O::AttachmentChanged {
            attachment: fx.h1,
            from: None,
            to: Some(Holder::Object(fx.l1)),
        },
        O::PlayerLeftGame {
            player: P1,
            reason: PlayerLeftReason::LostTheGame,
        },
        O::ShortcutApplied {
            player: P1,
            iterations: 42,
        },
        O::EngineFault {
            kind: "TEST_FAULT".into(),
            details: format!("{MARKER} {}", ostr(fx.l2)),
        },
        O::CardsDrawn {
            player: P1,
            objects: vec![fx.h1],
        },
        O::LookedAtCards {
            player: P1,
            objects: vec![fx.l1],
            zone: EventZone::Library,
        },
    ]
}

/// The expected `type` and members (besides `type`) of each event of [`batch`], in order.
const SHAPES: [(&str, &[&str]); 14] = [
    (
        "TriggerPutOnStackEvent",
        &[
            "controllerId",
            "sourceId",
            "stackObjectId",
            "abilityId",
            "announcement",
        ],
    ),
    (
        "TriggerRemovedEvent",
        &["controllerId", "sourceId", "abilityId", "reason"],
    ),
    (
        "CostPaidEvent",
        &[
            "playerId",
            "sourceId",
            "costKinds",
            "objectIds",
            "withheldObjectCount",
        ],
    ),
    (
        "DesignationChangedEvent",
        &["designation", "holder", "value"],
    ),
    ("TransformEvent", &["objectId", "faceIndex"]),
    ("MergeEvent", &["resultId", "mergedIds", "withheldCount"]),
    ("MeldEvent", &["resultId", "partIds", "withheldCount"]),
    (
        "ControlChangedEvent",
        &["objectId", "fromPlayerId", "toPlayerId"],
    ),
    ("AttachmentChangedEvent", &["attachmentId", "from", "to"]),
    ("PlayerLeftGameEvent", &["playerId", "reason"]),
    ("ShortcutAppliedEvent", &["playerId", "iterations"]),
    ("EngineFaultEvent", &["kind", "details"]),
    ("CardsDrawnEvent", &["playerId", "count", "objectIds"]),
    (
        "LookedAtCardsEvent",
        &["playerId", "count", "zone", "objectIds"],
    ),
];

fn redacted(fx: &Fixture, v: Viewer) -> Vec<EngineDomainEvent> {
    redact_events(&fx.w.source(), &batch(fx), v).expect("redact_events")
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object()
        .expect("event object")
        .keys()
        .cloned()
        .collect()
}

/// Every number of `v` is an integer (no floats on the wire).
fn no_floats(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.is_u64() || n.is_i64(),
        Value::Array(a) => a.iter().all(no_floats),
        Value::Object(m) => m.values().all(no_floats),
        _ => true,
    }
}

/// REQ-NET-004: exact `type` strings and camelCase member sets for each event, for every
/// viewer; absent values are present as `null` (P2 and the spectator see nulls everywhere a
/// hidden object is named); integers only; the encoding is a plain array.
#[test]
fn events_wire_types_and_members() {
    let fx = Fixture::new();
    for v in Fixture::viewers() {
        let out = redacted(&fx, v);
        let text = events_to_json(&out).expect("json");
        let val: Value = serde_json::from_str(&text).expect("parse");
        let arr = val.as_array().expect("a plain JSON array");
        assert_eq!(arr.len(), SHAPES.len());
        for (e, (ty, members)) in arr.iter().zip(SHAPES) {
            assert_eq!(e["type"], json!(ty), "{v:?}");
            let mut want: BTreeSet<String> = members.iter().map(|s| s.to_string()).collect();
            want.insert("type".to_string());
            assert_eq!(keys(e), want, "{v:?}: members of {ty}");
        }
        assert!(no_floats(&val), "{v:?}: no floats");
        // The MessagePack encoding is the same array of maps.
        let mp = events_to_msgpack(&out).expect("msgpack");
        let mv: Value = rmp_serde::from_slice(&mp).expect("msgpack value");
        assert_eq!(mv, val, "{v:?}: MessagePack carries the same named members");
    }
    // P2 sees nulls where P1's hidden objects are named: present as null, not omitted.
    let val: Value =
        serde_json::from_str(&events_to_json(&redacted(&fx, Viewer::Player(P2))).expect("json"))
            .expect("parse");
    for (i, k) in [
        (0, "sourceId"),
        (0, "stackObjectId"),
        (0, "abilityId"),
        (1, "sourceId"),
        (1, "abilityId"),
        (2, "sourceId"),
        (3, "designation"),
        (3, "value"),
        (4, "faceIndex"),
        (5, "resultId"),
        (6, "resultId"),
        (7, "objectId"),
        (8, "attachmentId"),
        (8, "from"),
        (11, "details"),
    ] {
        assert!(
            val[i].as_object().expect("obj").get(k) == Some(&Value::Null),
            "P2: event {i} member {k} is present and null: {}",
            val[i]
        );
    }
    assert_eq!(val[3]["holder"], json!({"kind": "OBJECT", "id": null}));
    assert_eq!(val[8]["to"], json!({"kind": "OBJECT", "id": null}));
    assert_eq!(val[1]["reason"], json!("INTERVENING_IF_FALSE"));
    assert_eq!(val[9]["reason"], json!("LOST_THE_GAME"));
    assert_eq!(val[13]["zone"], json!("LIBRARY"));
    assert_eq!(val[12]["objectIds"], json!([]));
    assert_eq!(val[12]["count"], json!(1));
    assert_eq!(val[2]["withheldObjectCount"], json!(1));
    assert_eq!(val[2]["objectIds"], json!([ostr(fx.gy)]));
    assert_eq!(val[10]["iterations"], json!(42));
    // P1 sees the player holder kind and its own objects.
    let p1: Value =
        serde_json::from_str(&events_to_json(&redacted(&fx, Viewer::Player(P1))).expect("json"))
            .expect("parse");
    assert_eq!(
        p1[3]["holder"],
        json!({"kind": "OBJECT", "id": ostr(fx.h1)})
    );
    assert_eq!(p1[3]["value"], json!(1));
    assert_eq!(p1[4]["faceIndex"], json!(1));
    assert_eq!(p1[12]["objectIds"], json!([ostr(fx.h1)]));
    let ph = redact_events(
        &fx.w.source(),
        &[O::DesignationChanged {
            designation: "TEST_DESIG".into(),
            holder: Holder::Player(P2),
            value: None,
        }],
        Viewer::Spectator,
    )
    .expect("redact");
    let pv: Value = serde_json::from_str(&events_to_json(&ph).expect("json")).expect("parse");
    assert_eq!(
        pv,
        json!([{"type": "DesignationChangedEvent", "designation": "TEST_DESIG",
                "holder": {"kind": "PLAYER", "id": pstr(P2)}, "value": null}])
    );
}

/// REQ-NET-004: encodings are byte-stable and round-trip through both decoders; an empty
/// batch encodes as an empty array.
#[test]
fn events_wire_stable_and_round_trips() {
    let fx = Fixture::new();
    for v in Fixture::viewers() {
        let out = redacted(&fx, v);
        let j1 = events_to_json(&out).expect("json");
        let j2 = events_to_json(&redacted(&fx, v)).expect("json");
        assert_eq!(j1, j2, "{v:?}: JSON byte-stable");
        let m1 = events_to_msgpack(&out).expect("msgpack");
        let m2 = events_to_msgpack(&redacted(&fx, v)).expect("msgpack");
        assert_eq!(m1, m2, "{v:?}: MessagePack byte-stable");
        assert_eq!(events_from_json(&j1).expect("from_json"), out);
        assert_eq!(events_from_msgpack(&m1).expect("from_msgpack"), out);
    }
    assert_eq!(events_to_json(&[]).expect("json"), "[]");
    assert_eq!(events_from_json("[]").expect("empty"), Vec::new());
    let mp = events_to_msgpack(&[]).expect("msgpack");
    assert_eq!(events_from_msgpack(&mp).expect("empty"), Vec::new());
}

/// Both decoders on `bytes`; panics (failing the test) if either decoder panics. Returns
/// whether each succeeded, and asserts error texts carry no marker or hidden id.
fn decode_both(label: &str, bytes: &[u8], forbidden: &[String]) -> [bool; 2] {
    let r = catch_unwind(AssertUnwindSafe(|| {
        let j = std::str::from_utf8(bytes).ok().map(events_from_json);
        let m = events_from_msgpack(bytes);
        (j, m)
    }));
    let Ok((j, m)) = r else {
        panic!(
            "{label}: a decoder panicked on {} bytes starting {:?}",
            bytes.len(),
            &bytes[..bytes.len().min(32)]
        );
    };
    for e in [j.clone().and_then(Result::err), m.clone().err()]
        .into_iter()
        .flatten()
    {
        let msg = e.to_string();
        for f in forbidden {
            assert!(
                !msg.contains(f.as_str()),
                "{label}: error text names {f}: {msg}"
            );
        }
    }
    // An accepted input decodes to a value that round-trips.
    if let Some(Ok(v)) = &j {
        let t = events_to_json(v).expect("json");
        assert_eq!(&events_from_json(&t).expect("again"), v, "{label}");
    }
    if let Ok(v) = &m {
        let b = events_to_msgpack(v).expect("msgpack");
        assert_eq!(&events_from_msgpack(&b).expect("again"), v, "{label}");
    }
    [matches!(j, Some(Ok(_))), m.is_ok()]
}

fn is_decode_err<T: std::fmt::Debug>(r: &Result<T, ViewError>) -> bool {
    matches!(
        r,
        Err(ViewError::Decode(_)) | Err(ViewError::TooLarge { .. })
    )
}

/// REQ-NET-004, R12: the decoders refuse an unknown member (top level and inside a holder), an
/// unknown `type`, a missing `type`, a float count, a non-array top level, trailing bytes,
/// and input over `MAX_VIEW_BYTES` (`TooLarge`); each refusal is an `Err`, never a panic.
#[test]
fn events_decoders_are_strict() {
    let fx = Fixture::new();
    let out = redacted(&fx, Viewer::Player(P1));
    let base: Value = serde_json::from_str(&events_to_json(&out).expect("json")).expect("parse");
    let mut cases: Vec<(&str, Value)> = Vec::new();
    let mut m = base.clone();
    m[4]["zzUnknown"] = json!(1);
    cases.push(("unknown member", m));
    let mut m = base.clone();
    m[3]["holder"]["zzUnknown"] = json!("x");
    cases.push(("unknown member in a holder", m));
    let mut m = base.clone();
    m[4]["type"] = json!("NoSuchEvent");
    cases.push(("unknown type", m));
    let mut m = base.clone();
    m[4]["type"] = json!("Transform");
    cases.push(("type without the Event suffix", m));
    let mut m = base.clone();
    m[4].as_object_mut().expect("obj").remove("type");
    cases.push(("missing type", m));
    let mut m = base.clone();
    m[12]["count"] = json!(1.5);
    cases.push(("float count", m));
    let mut m = base.clone();
    m[12]["count"] = json!(-1);
    cases.push(("negative count", m));
    let mut m = base.clone();
    m[2]["objectIds"] = json!("OBJ_1");
    cases.push(("wrong member type", m));
    cases.push(("an object, not an array", base[0].clone()));
    cases.push(("a bare number", json!(7)));
    for (label, v) in &cases {
        let text = serde_json::to_string(v).expect("json");
        let r = events_from_json(&text);
        assert!(is_decode_err(&r), "JSON {label}: refused, got {r:?}");
        let mp = rmp_serde::to_vec_named(v).expect("msgpack");
        let r = events_from_msgpack(&mp);
        assert!(is_decode_err(&r), "MessagePack {label}: refused, got {r:?}");
        decode_both(label, text.as_bytes(), &[]);
        decode_both(label, &mp, &[]);
    }
    // Trailing bytes.
    let text = events_to_json(&out).expect("json");
    for tail in ["[]", "x", "{}", "0"] {
        let r = events_from_json(&format!("{text}{tail}"));
        assert!(is_decode_err(&r), "JSON trailing {tail:?}: {r:?}");
    }
    let mp = events_to_msgpack(&out).expect("msgpack");
    for tail in [&[0xc0u8][..], &[0x90], &[0x00, 0x01]] {
        let mut b = mp.clone();
        b.extend_from_slice(tail);
        let r = events_from_msgpack(&b);
        assert!(is_decode_err(&r), "MessagePack trailing {tail:?}: {r:?}");
    }
    // Over MAX_VIEW_BYTES.
    let big = " ".repeat(MAX_VIEW_BYTES + 1);
    assert_eq!(
        events_from_json(&big),
        Err(ViewError::TooLarge {
            len: MAX_VIEW_BYTES + 1,
            max: MAX_VIEW_BYTES
        })
    );
    let big = vec![0x90u8; MAX_VIEW_BYTES + 1];
    assert_eq!(
        events_from_msgpack(&big),
        Err(ViewError::TooLarge {
            len: MAX_VIEW_BYTES + 1,
            max: MAX_VIEW_BYTES
        })
    );
    // Truncated and empty input.
    assert!(is_decode_err(&events_from_json("")));
    assert!(is_decode_err(&events_from_msgpack(&[])));
    assert!(is_decode_err(&events_from_json(&text[..text.len() - 1])));
    assert!(is_decode_err(&events_from_msgpack(&mp[..mp.len() - 1])));
}

/// REQ-NET-004, R12: MessagePack nested deeper than `MAX_VIEW_DEPTH` (arrays, maps, and under
/// a real member) and JSON nested 10,000 levels are refused without a panic or overflow.
#[test]
fn events_decoders_refuse_deep_nesting() {
    for depth in [MAX_VIEW_DEPTH + 1, MAX_VIEW_DEPTH + 8, 10_000] {
        let mut arrays = vec![0x91u8; depth];
        arrays.push(0x90);
        assert!(
            is_decode_err(&events_from_msgpack(&arrays)),
            "msgpack arrays depth {depth}"
        );
        let mut maps = Vec::new();
        for _ in 0..depth {
            maps.extend_from_slice(&[0x81, 0xa1, b'a']);
        }
        maps.push(0xc0);
        assert!(
            is_decode_err(&events_from_msgpack(&maps)),
            "msgpack maps depth {depth}"
        );
        // [ {"type": "RulesTraceEvent", "dependencyLoopsResolved": [[[[...]]]] } ]
        let mut under = vec![0x91, 0x82, 0xa4];
        under.extend_from_slice(b"type");
        under.push(0xaf);
        under.extend_from_slice(b"RulesTraceEvent");
        under.push(0xb7);
        under.extend_from_slice(b"dependencyLoopsResolved");
        under.extend(std::iter::repeat_n(0x91u8, depth));
        under.push(0x90);
        assert!(
            is_decode_err(&events_from_msgpack(&under)),
            "msgpack under a member depth {depth}"
        );
        decode_both("deep msgpack", &arrays, &[]);
        decode_both("deep msgpack", &maps, &[]);
        decode_both("deep msgpack", &under, &[]);
    }
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    assert!(is_decode_err(&events_from_json(&deep)));
    let objs = format!("[{}1{}]", "{\"a\":".repeat(10_000), "}".repeat(10_000));
    assert!(is_decode_err(&events_from_json(&objs)));
}

/// REQ-NET-004, R12, REQ-CORE-004: a bounded deterministic random-bytes run (literal seeds,
/// SplitMix64; 3,000 inputs: random bytes, truncations and byte mutations of valid JSON and
/// MessagePack encodings, and random JSON-ish text) never panics either decoder; error texts
/// never contain the engine-fault marker or the OBJ id of a hidden object.
#[test]
fn events_decoders_random_bytes_never_panic() {
    let fx = Fixture::new();
    let forbidden = |viewer| -> Vec<String> {
        let o = ev_oracle(&fx.w, viewer);
        let hidden = o.all.difference(&o.visible).map(|id| ostr(*id));
        std::iter::once(MARKER.to_string()).chain(hidden).collect()
    };
    // An error may quote its input, so the text of a viewer is held against what that viewer may
    // not see.
    let mut samples: Vec<(Vec<u8>, Vec<String>)> = Vec::new();
    for v in Fixture::viewers() {
        let out = redacted(&fx, v);
        let json = events_to_json(&out).expect("json").into_bytes();
        samples.push((json, forbidden(v)));
        samples.push((events_to_msgpack(&out).expect("msgpack"), forbidden(v)));
    }
    let mut g = Gen::new(0x00FB_0790);
    let mut n = 0usize;
    let spectator = forbidden(Viewer::Spectator);
    for i in 0..3_000usize {
        let mut hidden = &spectator;
        let bytes = match i % 6 {
            0 => {
                let len = g.range(0, 96);
                g.bytes(len)
            }
            1 | 2 => {
                // Byte mutations of a valid encoding.
                let (sample, own) = &samples[g.below(samples.len())];
                hidden = own;
                let mut b = sample.clone();
                for _ in 0..g.range(1, 4) {
                    let k = g.below(b.len());
                    b[k] = (g.next_u64() >> 24) as u8;
                }
                b
            }
            3 => {
                // Truncation.
                let (b, own) = &samples[g.below(samples.len())];
                hidden = own;
                b[..g.below(b.len())].to_vec()
            }
            4 => {
                // Insertion / deletion.
                let (sample, own) = &samples[g.below(samples.len())];
                hidden = own;
                let mut b = sample.clone();
                let k = g.below(b.len());
                if g.flip() {
                    b.remove(k);
                } else {
                    b.insert(k, (g.next_u64() >> 40) as u8);
                }
                b
            }
            _ => {
                // JSON-ish text from a small alphabet.
                const ALPHA: &[u8] = b"[]{}\":,0123456789-.eE typeObjectIdnull truefalse";
                let len = g.range(0, 80);
                (0..len).map(|_| ALPHA[g.below(ALPHA.len())]).collect()
            }
        };
        decode_both(&format!("random input {i}"), &bytes, hidden);
        n += 1;
    }
    assert!(n >= 2_000);
}

/// REQ-NET-004: the redaction's own error text (unknown player) names no hidden input.
#[test]
fn events_errors_carry_no_hidden_information() {
    let fx = Fixture::new();
    let err = redact_events(
        &fx.w.source(),
        &batch(&fx),
        Viewer::Player(fineprint_base::ids::PlayerId::new(99)),
    )
    .expect_err("unknown player");
    let msg = format!("{err} {err:?}");
    assert!(!msg.contains(MARKER), "{msg}");
    for id in fx.hidden() {
        assert!(!msg.contains(&ostr(id)), "{msg}");
    }
}
