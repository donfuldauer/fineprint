// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A shield, stun or finality counter that the sandbox sets works like one that an effect puts on
//! (REQ-API-003, REQ-NFR-006; CR 122.1c, 122.1d, 122.1h; issue #498).

#[path = "spec_api_checkpoint_live_support.rs"]
mod live;

use fineprint_core::sandbox::PermanentMutation;
use live::*;

const BEAR: &str = "test.bear";

fn tap(action: &str) -> Value {
    json!([{"op": "TAP_OR_UNTAP", "objects": of_type("Creature"), "action": action}])
}
/// A 2/2 on the battlefield and buttons for what can happen to it. A put counter makes its
/// controller gain 100 life.
fn table() -> Table {
    let put = |kind: &str| {
        json!([{"op": "PUT_COUNTERS", "objects": of_type("Creature"), "kind": kind,
            "count": lit(1)}])
    };
    let hurt = json!([{"op": "DEAL_DAMAGE", "source": {"ref": "SELF"},
        "recipients": of_type("Creature"), "amount": lit(2)}]);
    let abilities = vec![
        button("shield", put("shield")),
        button("stun", put("stun")),
        button("finality", put("finality")),
        button(
            "destroy",
            json!([{"op": "DESTROY", "objects": of_type("Creature")}]),
        ),
        button("hurt", hurt),
        button("tap", tap("TAP")),
        button("untap", tap("UNTAP")),
        triggered(
            "put",
            on_event("COUNTERS_PUT", of_type("Creature")),
            json!([gain(100)]),
        ),
    ];
    let bear = card(BEAR, "Creature", &[], "{0}", json!([]));
    let mut t = staged_with(2, abilities, vec![bear]);
    t.act(BEAR, None);
    t
}
fn set(t: &mut Table, kind: &str, amount: i64, settle: bool) {
    let id = t.objects("battlefield", BEAR)[0]["objectId"].clone();
    let id = id.as_str().unwrap().strip_prefix("OBJ_").unwrap().parse();
    let request = SandboxRequest {
        command: SandboxCommand::MutatePermanent {
            object: ObjectId::new(id.unwrap()),
            mutations: vec![PermanentMutation::SetCounter {
                kind: kind.into(),
                amount,
            }],
        },
        run_sba_and_triggers_after: settle,
    };
    t.engine
        .execute_sandbox_command(t.session, &request)
        .unwrap();
}

/// Where the creature is, with its counters of `kind`, and whether it is tapped.
#[derive(Debug, PartialEq)]
enum Fate {
    Stays { counters: i64, tapped: bool },
    Dies,
    Exiled,
}
fn fate(t: &Table, kind: &str) -> Fate {
    if let Some(o) = t.objects("battlefield", BEAR).first() {
        return Fate::Stays {
            counters: o["counters"][kind].as_i64().unwrap_or(0),
            tapped: o["status"]["tapped"].as_bool().unwrap(),
        };
    }
    match (t.count("graveyards", BEAR), t.count("exile", BEAR)) {
        (1, 0) => Fate::Dies,
        (0, 1) => Fate::Exiled,
        other => panic!("{other:?}"),
    }
}

/// What the `events` make of the creature after each of them, with a counter of `kind`: put by an
/// effect, or set by the sandbox in every way.
fn check(kind: &str, events: &[&str], want: &[Fate]) {
    let run = |t: &mut Table| -> Vec<Fate> {
        let fates = events.iter().map(|event| {
            press(t, event, &[]);
            fate(t, kind)
        });
        fates.collect()
    };
    let mut t = table();
    press(&mut t, kind, &[]);
    assert_eq!(t.life(1), 120, "setup: the counter triggers");
    assert_eq!(run(&mut t), want, "{kind} put by an effect");
    for settle in [false, true] {
        for saved in [false, true] {
            let mut t = table();
            set(&mut t, kind, 1, settle);
            if saved {
                t.session = t.restored();
            }
            assert_eq!(
                run(&mut t),
                want,
                "{kind} set by the sandbox, settle {settle}, saved {saved}"
            );
            assert_eq!(t.life(1), 20, "the edit triggers nothing");
        }
    }
}

const fn stays(counters: i64, tapped: bool) -> Fate {
    Fate::Stays { counters, tapped }
}

/// REQ-API-003, CR 122.1c: it replaces one destruction.
#[test]
fn req_api_003_shield_counter_and_destruction() {
    check(
        "shield",
        &["destroy", "destroy"],
        &[stays(0, false), Fate::Dies],
    );
}

/// REQ-API-003, CR 122.1c: it prevents damage once.
#[test]
fn req_api_003_shield_counter_and_damage() {
    check("shield", &["hurt", "hurt"], &[stays(0, false), Fate::Dies]);
}

/// REQ-API-003, CR 122.1d: it replaces one untapping.
#[test]
fn req_api_003_stun_counter() {
    check(
        "stun",
        &["tap", "untap", "untap"],
        &[stays(1, true), stays(0, true), stays(0, false)],
    );
}

/// REQ-API-003, CR 122.1h: the permanent is exiled instead.
#[test]
fn req_api_003_finality_counter() {
    check("finality", &["destroy"], &[Fate::Exiled]);
}

/// REQ-API-003: a counter that the sandbox took off again does nothing.
#[test]
fn req_api_003_a_counter_taken_off_does_nothing() {
    for kind in ["shield", "finality"] {
        let mut t = table();
        set(&mut t, kind, 1, false);
        set(&mut t, kind, 0, false);
        press(&mut t, "destroy", &[]);
        assert_eq!(fate(&t, kind), Fate::Dies, "{kind}");
    }
}
