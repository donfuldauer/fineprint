// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A sandbox command with a deeply nested node is refused before anything recurses over it
//! (REQ-API-003, R12; issue #514).

#[path = "spec_api_support.rs"]
mod support;

use fineprint_core::api::{IRulesEngine, RulesEngine};
use fineprint_core::replay::ReplayRecorder;
use fineprint_core::sandbox::{SandboxCommand, SandboxRequest};
use fineprint_dsl::canonical::MAX_DEPTH;
use serde_json::{Map, Value};
use support::*;

const P1: fineprint_base::ids::PlayerId = fineprint_base::ids::PlayerId::new(1);
/// Far more levels than a recursion can take on the stack of the test thread.
const DEEP: usize = 200_000;
const STACK: usize = 2 * 1024 * 1024;

/// `levels` arrays or (`objects`) objects, one inside the other.
fn nested(levels: usize, objects: bool) -> Value {
    let mut node = Value::Null;
    for _ in 0..levels {
        node = if objects {
            Value::Object(Map::from_iter([("op".to_owned(), node)]))
        } else {
            Value::Array(vec![node])
        };
    }
    node
}

/// Drops `node` level by level. The drop of a `Value` recurses.
fn dismantle(node: Value) {
    let mut open = vec![node];
    while let Some(value) = open.pop() {
        match value {
            Value::Array(items) => open.extend(items),
            Value::Object(map) => open.extend(map.into_iter().map(|(_, v)| v)),
            _ => {}
        }
    }
}

fn command(which: usize, node: Value) -> SandboxCommand {
    let (controller, source) = (P1, None);
    match which {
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

fn node_of(command: SandboxCommand) -> Value {
    match command {
        SandboxCommand::InjectContinuousEffect { node, .. }
        | SandboxCommand::InjectReplacementEffect { node, .. }
        | SandboxCommand::InjectTrigger { node, .. } => node,
        _ => unreachable!("only the commands with a node"),
    }
}

/// The error for every command with a node of `levels` levels, which changes nothing.
fn errors(engine: &mut dyn IRulesEngine, levels: usize) -> Vec<String> {
    engine.register_card_definitions(library());
    let session = start(engine, cfg(), 7);
    let saved = bytes(engine, session);
    let mut out = vec![];
    for (which, objects) in (0..3).flat_map(|w| [(w, false), (w, true)]) {
        let request = SandboxRequest {
            command: command(which, nested(levels, objects)),
            run_sba_and_triggers_after: false,
        };
        let result = engine.execute_sandbox_command(session, &request);
        dismantle(node_of(request.command));
        out.push(result.expect_err("refused").to_string());
        if levels > MAX_DEPTH {
            assert_eq!(bytes(engine, session), saved, "nothing changed");
        }
    }
    out
}

fn on_a_small_stack(test: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(STACK);
    thread.spawn(test).unwrap().join().unwrap();
}

/// REQ-API-003, R12: all three commands with a node, through the engine and the recorder.
#[test]
fn req_api_003_deep_nodes_are_refused_without_recursion() {
    on_a_small_stack(|| {
        for levels in [MAX_DEPTH + 1, DEEP] {
            let plain = errors(&mut RulesEngine::new(), levels);
            let recorded = errors(&mut ReplayRecorder::new(RulesEngine::new()), levels);
            for error in plain.iter().chain(&recorded) {
                assert!(
                    error.contains("nesting depth of the node"),
                    "{levels}: {error}"
                );
            }
        }
    });
}

/// REQ-API-003, R12: a node at the limit isn't refused for its depth by this check.
#[test]
fn req_api_003_the_limit_is_that_of_a_definition() {
    on_a_small_stack(|| {
        for error in errors(&mut RulesEngine::new(), MAX_DEPTH) {
            assert!(!error.contains("nesting depth of the node"), "{error}");
        }
    });
}
