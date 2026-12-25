// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! A replaced state-based action that repeats and changes a number each time (REQ-LOOP-001,
//! REQ-TURN-003, REQ-CORE-006, REQ-API-002; CR 104.4b, 704.3, 704.5g; issue #422). It is a draw
//! when nothing reads the number; a chain that can end by itself is played to its end. Black-box:
//! written from the brief, through the public API, with synthetic cards.
//!
//! The subject is a creature with "if this would be put into a graveyard, ... instead". An instant
//! deals damage to it; every check of state-based actions then replaces its destruction. The chain
//! runs in the checks before a player gets priority, or in those made while an effect ends the
//! turn or the combat phase.

#[path = "spec_api_work_limit_support.rs"]
mod support;

use fineprint_core::api::{GameOver, GameOverReason, MatchSessionId};
use fineprint_core::sandbox::SandboxCommand;
use fineprint_core::view::EngineDomainEvent;
use support::*;

const BODY: &str = "test.body";
const HIT: &str = "test.hit";
const PAWN: &str = "test.pawn";
const PAWN_TYPE: &str = "Scout";

/// Where the checks of state-based actions run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Path {
    /// Before a player gets priority.
    Priority,
    /// While an effect ends the turn.
    EndTurn,
    /// While an effect ends the combat phase.
    EndCombat,
}
use Path::{EndCombat, EndTurn, Priority};
const PATHS: [Path; 3] = [Priority, EndTurn, EndCombat];

// ---------------------------------------------------------------------------------------------
// Cards.

fn life() -> Value {
    json!({"PLAYER_ATTR": {"ref": "CONTROLLER", "attr": "LIFE"}})
}
fn compare(lhs: Value, cmp: &str, n: i64) -> Value {
    json!({"pred": "COMPARE", "cmp": cmp, "lhs": lhs, "rhs": lit(n)})
}
fn charges() -> Value {
    json!({"ATTR": {"ref": "SELF", "attr": {"COUNTERS": "charge"}}})
}
/// "Put a counter of this kind on this."
fn counter(kind: &str) -> Value {
    json!({"op": "PUT_COUNTERS", "objects": itself(), "kind": kind, "count": lit(1)})
}
fn exile_it() -> Value {
    json!({"op": "MOVE", "objects": itself(), "toZone": "EXILE"})
}
/// "If `affected` would be put into a graveyard, `instructions` instead."
fn replacing(affected: Value, instructions: Value) -> Value {
    json!({"kind": "REPLACEMENT", "abilityId": "stay",
        "match": {"event": "ZONE_CHANGE", "affected": affected, "filters": {"to": "GRAVEYARD"}},
        "replaceWith": [{"op": "INSTEAD", "instructions": instructions}]})
}
/// "If this would be put into a graveyard, `instruction` instead."
fn stays(instruction: Value) -> Value {
    replacing(itself(), json!([instruction]))
}
/// `stays`, as long as `condition` holds.
fn stays_while(condition: Value, instruction: Value) -> Value {
    let mut r = stays(instruction);
    r["condition"] = condition;
    r
}
fn modify(power: Value, toughness: Value, affected: Value) -> Value {
    json!({"type": "CHAR", "layer": "7c", "affected": affected,
        "modification": {"op": "MODIFY_PT", "power": power, "toughness": toughness}})
}
/// This, or any creature, while it has five or more charge counters.
fn charged(who: &[Value]) -> Value {
    let mut all = who.to_vec();
    all.push(json!({"pred": "HAS_COUNTER", "kind": "charge", "cmp": "GE", "value": lit(5)}));
    within("BATTLEFIELD", both(&all))
}
/// "Creatures have +0/+`toughness` for as long as `condition`."
fn live_effect(condition: Value, toughness: i64) -> Value {
    json!({"op": "CREATE_CONTINUOUS_EFFECT",
        "duration": {"kind": "FOR_AS_LONG_AS", "predicate": condition},
        "effects": [modify(lit(0), lit(toughness), of_type("Creature"))]})
}
/// This has +0/+`more`.
fn tough(more: i64) -> Value {
    fixed("tough", json!([modify(lit(0), lit(more), itself())]))
}
/// The subject, a 2/2.
fn body(abilities: &[Value]) -> CardDefinitionDSL {
    card(BODY, "Creature", &[], "{0}", json!(abilities))
}
/// A free instant that deals `damage` to each creature and then ends the turn or the combat phase
/// if `path` says so.
fn hit(path: Path, damage: i64) -> CardDefinitionDSL {
    let mut effect = vec![json!({"op": "DEAL_DAMAGE", "source": itself(),
        "recipients": of_type("Creature"), "amount": lit(damage)})];
    let native = match path {
        Priority => None,
        EndTurn => Some("native.turn.end_turn"),
        EndCombat => Some("native.turn.end_combat"),
    };
    effect.extend(
        native.map(|id| json!({"op": "NATIVE_EFFECT", "id": id, "version": 1, "params": {}})),
    );
    spell_of(HIT, "Instant", "{0}", json!({ "effect": effect }))
}

// ---------------------------------------------------------------------------------------------
// The match.

/// What became of a match after the instant resolved.
#[derive(Debug)]
struct End {
    over: Option<GameOver>,
    life: i64,
    hash: String,
    /// The questions asked other than priority.
    asked: Vec<PendingChoiceRequest>,
}

struct Chain {
    t: Table,
    path: Path,
}

impl Chain {
    /// Player 1 has the subject with `abilities` and every card of `others` on the battlefield,
    /// and the instant in hand.
    fn with(path: Path, damage: i64, abilities: &[Value], others: &[CardDefinitionDSL]) -> Chain {
        let mut cards = vec![body(abilities), hit(path, damage)];
        cards.extend_from_slice(others);
        let mut t = game(cards);
        for o in others {
            field(&mut t, &o.card_def_id);
        }
        field(&mut t, BODY);
        in_hand(&mut t, HIT);
        if path == EndCombat {
            until(&mut t, 1, "COMBAT", None, P1);
        }
        Chain { t, path }
    }
    /// [`Chain::with`] and 2 damage, exactly lethal (CR 704.5g).
    fn new(path: Path, abilities: &[Value]) -> Chain {
        Chain::with(path, 2, abilities, &[])
    }
    /// Casts the instant and passes once: the next pass resolves it.
    fn poise(&mut self) {
        let it = found(&self.t, "hands", HIT);
        cast(&mut self.t, it, "NORMAL");
        finish(&mut self.t);
        assert_eq!(stack(&self.t), 1);
        submit(&mut self.t, R::PassPriority);
        assert_eq!(self.t.request().chooser, P2);
    }
    /// Whether the chain is over: the match waits for a player after the instant, with an empty
    /// stack (in a later phase or turn if the effect ended this one).
    fn settled(&self) -> bool {
        has_priority(&self.t) && stack(&self.t) == 0
    }
    /// Resolves the instant and everything after it. `accept` answers the n-th yes or no
    /// question.
    fn resolve(&mut self, accept: impl Fn(usize) -> bool) -> End {
        let mut asked: Vec<PendingChoiceRequest> = vec![];
        let mut answer = R::PassPriority;
        for _ in 0..400 {
            let r = submit(&mut self.t, answer);
            if r.game_over.is_some() {
                return self.end(r.game_over, asked);
            }
            // A paused match offers no choice and is not over.
            let faults = faults(&self.t);
            assert!(r.pending.is_some(), "{:?}: paused: {faults:?}", self.path);
            assert!(faults.is_empty(), "{:?}: {faults:?}", self.path);
            if self.settled() {
                return self.end(None, asked);
            }
            answer = if has_priority(&self.t) {
                R::PassPriority
            } else {
                let q = self.t.request();
                let a = reply(&q, accept(asked.len()));
                asked.push(q);
                a
            };
        }
        panic!("{:?}: no end", self.path);
    }
    fn end(&self, over: Option<GameOver>, asked: Vec<PendingChoiceRequest>) -> End {
        End {
            over,
            life: self.t.life(1),
            hash: hash(&self.t, self.t.session),
            asked,
        }
    }
    /// Casts and resolves the instant; nobody may be asked anything.
    fn play(&mut self) -> End {
        self.poise();
        let end = self.resolve(|_| true);
        assert!(end.asked.is_empty(), "{:?}: {:?}", self.path, end.asked);
        end
    }
    fn toughness(&self) -> i64 {
        let it = &self.t.objects("battlefield", BODY)[0];
        it["evaluatedCharacteristics"]["toughness"]
            .as_i64()
            .unwrap_or_else(|| panic!("{it}"))
    }
    fn subject(&self) -> (usize, usize) {
        (
            self.t.count("battlefield", BODY),
            self.t.count("graveyards", BODY),
        )
    }
}

fn hash(t: &Table, session: MatchSessionId) -> String {
    json!(t.engine.get_omniscient_state(session).unwrap())["stateHash"]
        .as_str()
        .unwrap()
        .to_owned()
}
fn faults(t: &Table) -> Vec<String> {
    let events = t.engine.get_domain_events(t.session, Viewer::Player(P1));
    let kinds = events.unwrap().into_iter().filter_map(|e| match e {
        EngineDomainEvent::EngineFault { kind, .. } => Some(kind),
        _ => None,
    });
    kinds.collect()
}

const ALIVE: (usize, usize) = (1, 0);
const DEAD: (usize, usize) = (0, 1);

fn draw_game() -> Option<GameOver> {
    Some(GameOver {
        winners: vec![],
        losers: vec![],
        reason: GameOverReason::Draw,
    })
}
/// CR 104.4b, 733.4: the match is a draw, soon after the chain began.
fn assert_draw(path: Path, abilities: &[Value]) {
    let end = Chain::new(path, abilities).play();
    assert_eq!(end.over, draw_game(), "{path:?}");
    assert!((20..=30).contains(&end.life), "{path:?}: life {}", end.life);
}
/// The chain ends by itself: the match goes on, with this life total and subject.
fn assert_ends(mut c: Chain, life: i64, subject: (usize, usize)) {
    let end = c.play();
    assert_eq!(end.over, None, "{:?}", c.path);
    assert_eq!((end.life, c.subject()), (life, subject), "{:?}", c.path);
}

// ---------------------------------------------------------------------------------------------
// 1 and 2. A mandatory loop.

/// REQ-LOOP-001; CR 104.4b, 704.3, 733.4: "you gain 1 life instead", and nothing reads life.
fn gain_life_is_a_draw(path: Path) {
    assert_draw(path, &[stays(gain(1))]);
}
#[test]
fn req_loop_001_gain_1_life_is_a_draw_before_priority() {
    gain_life_is_a_draw(Priority);
}
#[test]
fn req_loop_001_req_turn_003_gain_1_life_is_a_draw_ending_the_turn() {
    gain_life_is_a_draw(EndTurn);
}
#[test]
fn req_loop_001_req_turn_003_gain_1_life_is_a_draw_ending_combat() {
    gain_life_is_a_draw(EndCombat);
}

/// REQ-LOOP-001; CR 104.4b, 122.1, 704.3, 733.4: "put a charge counter on it instead", and
/// nothing reads those counters.
fn charge_counter_is_a_draw(path: Path) {
    assert_draw(path, &[stays(counter("charge"))]);
}
#[test]
fn req_loop_001_charge_counter_is_a_draw_before_priority() {
    charge_counter_is_a_draw(Priority);
}
#[test]
fn req_loop_001_req_turn_003_charge_counter_is_a_draw_ending_the_turn() {
    charge_counter_is_a_draw(EndTurn);
}
#[test]
fn req_loop_001_req_turn_003_charge_counter_is_a_draw_ending_combat() {
    charge_counter_is_a_draw(EndCombat);
}

/// REQ-LOOP-001; CR 104.4b, 603.3b, 704.3, 733.4: a "whenever you gain life" trigger waits until
/// a check performs nothing, so it never stops the chain. One more waits after each check.
fn waiting_trigger_is_a_draw(path: Path) {
    let event = json!({"kind": "LIFE_GAINED", "subject": you()});
    let whenever = triggered("whenever", event, json!([gain(1)]));
    assert_draw(path, &[stays(gain(1)), whenever]);
}
#[test]
fn req_loop_001_waiting_life_gain_trigger_is_a_draw_before_priority() {
    waiting_trigger_is_a_draw(Priority);
}
#[test]
fn req_loop_001_req_turn_003_waiting_life_gain_trigger_is_a_draw_ending_the_turn() {
    waiting_trigger_is_a_draw(EndTurn);
}
#[test]
fn req_loop_001_req_turn_003_waiting_life_gain_trigger_is_a_draw_ending_combat() {
    waiting_trigger_is_a_draw(EndCombat);
}

/// REQ-LOOP-001; CR 104.4b, 733.4. Control: "you gain 0 life instead" repeats the position.
#[test]
fn req_loop_001_gain_0_life_is_a_draw() {
    for path in PATHS {
        assert_draw(path, &[stays(gain(0))]);
    }
}

// ---------------------------------------------------------------------------------------------
// 3. Played to its end.

/// REQ-LOOP-001; CR 104.4b, 704.5a: "you lose 1 life instead" ends when the player has 0 life:
/// that player loses, and it is no draw.
#[test]
fn req_loop_001_lose_1_life_is_played_until_the_player_loses() {
    let lose = json!({"op": "LOSE_LIFE", "player": you(), "amount": lit(1)});
    for path in PATHS {
        let end = Chain::new(path, &[stays(lose.clone())]).play();
        let over = end.over.unwrap_or_else(|| panic!("{path:?}: goes on"));
        assert_eq!(over.reason, GameOverReason::StateBasedAction, "{path:?}");
        assert_eq!((over.winners, over.losers), (vec![P2], vec![P1]));
        assert_eq!(end.life, 0, "{path:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// 4. No draw: something ends the chain.

/// [`Chain::with`], after player 1 created `effects` with an artifact.
fn with_effects(path: Path, damage: i64, abilities: &[Value], effects: &[Value]) -> Chain {
    let make = activated("make", json!([mana("{0}")]), json!(effects));
    let device = card(DEVICE, "Artifact", &[], "{0}", json!([make]));
    let mut c = Chain::with(path, damage, abilities, &[device]);
    let it = found(&c.t, "battlefield", DEVICE);
    activate(&mut c.t, it, "make");
    complete(&mut c.t);
    assert_eq!(c.t.request().chooser, P1);
    c
}

/// REQ-LOOP-001; CR 104.4b, 704.5g: with toughness equal to the life total, 22 damage is lethal
/// at 20, 21 and 22 life. At 23 life the creature survives. A static ability cannot give a
/// toughness that reads life, so five live effects do, from 20 to 25 life: the 2/25 has -0/-1
/// for each of 21, 22, 23, 24 and 25 that the life total is less than.
#[test]
fn req_loop_001_toughness_equal_to_the_life_total_ends_the_chain() {
    let less: Vec<Value> = (21..=25)
        .map(|n| live_effect(compare(life(), "LT", n), -1))
        .collect();
    for path in PATHS {
        let mut c = with_effects(path, 22, &[stays(gain(1)), tough(23)], &less);
        assert_eq!(c.toughness(), 20, "{path:?}");
        let end = c.play();
        assert_eq!(end.over, None, "{path:?}");
        let seen = (end.life, c.subject(), c.toughness());
        assert_eq!(seen, (23, ALIVE, 23), "{path:?}");
    }
}

/// REQ-LOOP-001; CR 104.4b: a replacement that applies only below 50 life stops applying.
#[test]
fn req_loop_001_replacement_below_50_life_ends_the_chain() {
    for path in PATHS {
        let below = stays_while(compare(life(), "LT", 50), gain(1));
        assert_ends(Chain::new(path, &[below]), 50, DEAD);
    }
}

/// REQ-LOOP-001; CR 104.4b: a replacement that applies only until 50 life was gained this turn
/// stops applying.
#[test]
fn req_loop_001_replacement_until_50_life_gained_ends_the_chain() {
    let gained = json!({"HISTORY": {"LIFE_GAINED_THIS_TURN": {"player": you()}}});
    for path in PATHS {
        let until = stays_while(compare(gained.clone(), "LT", 50), gain(1));
        assert_ends(Chain::new(path, &[until]), 70, DEAD);
    }
}

/// Player 1 also has a 2/2 pawn and `n` equal live replacement effects, each "the next `uses`
/// times the pawn would be put into a graveyard, nothing happens instead". The subject has
/// `abilities`. Every check uses up one of the forty; then the pawn dies. Gives the number of
/// questions.
fn forty_uses(path: Path, n: usize, uses: usize, abilities: &[Value], life: i64) -> usize {
    assert_eq!(n * uses, 40);
    let pawn = card(PAWN, "Creature", &[PAWN_TYPE], "{0}", json!([]));
    let mut c = Chain::with(path, 2, abilities, &[pawn]);
    let mut node = replacing(pawns(), json!([gain(1)]));
    node["replaceWith"] = json!([{"op": "SKIP"}]);
    node["shield"] = json!({"uses": uses});
    for _ in 0..n {
        let command = SandboxCommand::InjectReplacementEffect {
            node: node.clone(),
            controller: P1,
            source: None,
        };
        arrange(&mut c.t, command);
    }
    c.poise();
    let end = c.resolve(|_| true);
    assert_eq!(end.over, None, "{path:?}, {n} effects: drawn");
    let seen = (end.life, c.subject(), c.t.count("graveyards", PAWN));
    assert_eq!(seen, (life, DEAD, 1), "{path:?}, {n} effects");
    end.asked.len()
}
fn pawns() -> Value {
    json!({"zones": ["BATTLEFIELD"], "pred": "HAS_SUBTYPE", "value": {"name": PAWN_TYPE}})
}
/// REQ-LOOP-001; CR 104.4b: life grows by 1 in every check while forty one-use replacements are
/// used up. The subject gains 1 life instead of dying while player 1 has the pawn, so it dies in
/// the check after the pawn: 41 life is gained.
#[test]
fn req_loop_001_forty_one_use_replacements_end_the_chain() {
    let has = json!({"pred": "COMPARE", "cmp": "GE", "lhs": {"COUNT": pawns()}, "rhs": lit(1)});
    for path in PATHS {
        for (n, uses) in [(1, 40), (40, 1)] {
            forty_uses(path, n, uses, &[stays_while(has.clone(), gain(1))], 61);
        }
    }
}

/// REQ-LOOP-001; CR 104.4b: an optional replacement is asked about every time. It is accepted
/// `yes` times and then declined, and the creature dies.
#[test]
fn req_loop_001_optional_replacement_is_no_draw() {
    const YES: usize = 6;
    for path in PATHS {
        for amount in [0, 1] {
            let mut may = stays(gain(amount));
            may["optional"] = json!(true);
            let mut c = Chain::new(path, &[may]);
            c.poise();
            let end = c.resolve(|n| n < YES);
            assert_eq!(end.over, None, "{path:?}: gain {amount}");
            assert_eq!(end.asked.len(), YES + 1, "{path:?}: gain {amount}");
            assert!(end.asked.iter().all(|q| q.chooser == P1));
            let life = 20 + amount * i64::try_from(YES).unwrap();
            assert_eq!((end.life, c.subject()), (life, DEAD), "{path:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 5. No draw: something else reads the number.

/// REQ-LOOP-001; CR 104.4b, 122.1, 704.5g: a static ability reads the counters, in which
/// creatures it affects or in how much it gives: +0/+3 for a creature with five charge counters.
#[test]
fn req_loop_001_static_ability_that_reads_the_counters_ends_the_chain() {
    let me = json!({"pred": "SAME_AS", "ref": "SELF"});
    let three = |who: Value| fixed("sturdy", json!([modify(lit(0), lit(3), who)]));
    let own = three(charged(std::slice::from_ref(&me)));
    let count = fixed(
        "sturdy",
        json!([modify(lit(0), json!({"COUNT": charged(&[me])}), itself())]),
    );
    let all = three(charged(&[json!({"pred": "IS_CREATURE"})]));
    let watch = card(DEVICE, "Artifact", &[], "{0}", json!([all]));
    let grow = stays(counter("charge"));
    for path in PATHS {
        for ability in [&own, &count] {
            assert_ends(
                Chain::new(path, &[grow.clone(), ability.clone()]),
                20,
                ALIVE,
            );
        }
        let c = Chain::with(
            path,
            2,
            std::slice::from_ref(&grow),
            std::slice::from_ref(&watch),
        );
        assert_ends(c, 20, ALIVE);
    }
}

/// REQ-LOOP-001; CR 104.4b, 704.5g: a live continuous effect gives -0/-3 for as long as its
/// controller has less than 25 life, or gained less than 5 this turn. 2 damage is lethal for the
/// 2/5 until then.
#[test]
fn req_loop_001_live_effect_that_reads_the_number_ends_the_chain() {
    let gained = json!({"HISTORY": {"LIFE_GAINED_THIS_TURN": {"player": you()}}});
    for path in PATHS {
        for condition in [compare(life(), "LT", 25), compare(gained.clone(), "LT", 5)] {
            let shrink = live_effect(condition, -3);
            assert_ends(
                with_effects(path, 2, &[stays(gain(1)), tough(3)], &[shrink]),
                25,
                ALIVE,
            );
        }
    }
}

/// REQ-LOOP-001; CR 104.4b: the "instead" part itself reads life, as a condition or as an
/// amount.
#[test]
fn req_loop_001_instead_part_that_reads_life_ends_the_chain() {
    let branch = json!({"op": "IF", "cond": compare(life(), "LT", 25), "then": [gain(1)],
        "else": [exile_it()]});
    // Exiles as many of "the creature" as player 1 has life above 24: none, then one.
    let above = math("MAX", lit(0), math("SUB", life(), lit(24)));
    let times = json!([gain(1), repeat(above, json!([exile_it()]))]);
    for path in PATHS {
        for instead in [json!([branch]), times.clone()] {
            let c = Chain::new(path, &[replacing(itself(), instead)]);
            assert_ends(c, 25, (0, 0));
        }
    }
}

/// REQ-LOOP-001; CR 104.4b, 122.1: the condition of the replacement or its "instead" part reads
/// the kind of counter that is put on the creature.
#[test]
fn req_loop_001_counters_that_the_replacement_reads_end_the_chain() {
    let has = |cmp: &str| compare(charges(), cmp, 5);
    let branch = json!({"op": "IF", "cond": has("LT"), "then": [counter("charge")],
        "else": [exile_it()]});
    let cases = [
        (vec![stays_while(has("LT"), counter("charge"))], DEAD),
        (vec![stays(branch)], (0, 0)),
    ];
    for path in PATHS {
        for (abilities, subject) in &cases {
            assert_ends(Chain::new(path, abilities), 20, *subject);
        }
    }
}

/// REQ-LOOP-001; CR 104.4b, 122.1a, 704.5g: +1/+1 counters raise the toughness of the 2/2 above
/// 6 damage.
#[test]
fn req_loop_001_counters_that_change_toughness_end_the_chain() {
    for path in PATHS {
        let mut c = Chain::with(path, 6, &[stays(counter("+1/+1"))], &[]);
        let end = c.play();
        assert_eq!((end.over, c.subject()), (None, ALIVE), "{path:?}");
        let it = &c.t.objects("battlefield", BODY)[0];
        assert_eq!(it["counters"]["+1/+1"], 5, "{path:?}: {it}");
    }
}

// ---------------------------------------------------------------------------------------------
// 6. More than 32 equal limited effects.

/// REQ-LOOP-001; CR 104.4b: nothing changes from check to check but how much is left of forty
/// uses: of one effect, or of forty equal effects.
fn forty_equal_uses(path: Path) {
    // One effect: nobody is asked anything.
    assert_eq!(forty_uses(path, 1, 40, &[], 20), 0, "{path:?}");
    // Player 1 chooses among the equal effects while there are two or more.
    assert_eq!(forty_uses(path, 40, 1, &[], 20), 39, "{path:?}");
}
#[test]
fn req_loop_001_forty_equal_shields_are_used_up_before_priority() {
    forty_equal_uses(Priority);
}
#[test]
fn req_loop_001_req_turn_003_forty_equal_shields_are_used_up_ending_the_turn() {
    forty_equal_uses(EndTurn);
}
#[test]
fn req_loop_001_req_turn_003_forty_equal_shields_are_used_up_ending_combat() {
    forty_equal_uses(EndCombat);
}

/// REQ-LOOP-001; CR 104.4b, 603.7b: forty equal one-shot delayed triggers ("the next time a
/// player gains life, you gain 0 life") all trigger on the same event and resolve one by one.
/// Equal triggers have the same trigger event, so they are never used up one at a time.
#[test]
fn req_loop_001_forty_equal_delayed_triggers_are_used_up() {
    let next = json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": [gain(0)],
        "trigger": {"mode": "EVENT", "event": {"kind": "LIFE_GAINED",
            "subject": {"players": "ALL_PLAYERS"}}}});
    let effect = json!([repeat(lit(40), json!([next])), gain(1)]);
    let mut c = Chain::with(Priority, 2, &[], &[plain("{0}", effect)]);
    let it = in_hand(&mut c.t, SPELL);
    cast(&mut c.t, it, "NORMAL");
    finish(&mut c.t);
    submit(&mut c.t, R::PassPriority);
    let mut deepest = 0;
    for _ in 0..200 {
        let answer = if has_priority(&c.t) {
            R::PassPriority
        } else {
            reply(&c.t.request(), true)
        };
        let r = submit(&mut c.t, answer);
        assert_eq!(r.game_over, None, "after {deepest} waiting");
        assert!(r.pending.is_some(), "paused: {:?}", faults(&c.t));
        deepest = deepest.max(stack(&c.t));
        if c.settled() {
            break;
        }
    }
    assert!(c.settled());
    assert_eq!((deepest, c.t.life(1)), (40, 21));
}

// ---------------------------------------------------------------------------------------------
// 7. Saves.

/// REQ-CORE-006, REQ-API-002, REQ-LOOP-001; CR 104.4b: a match saved before the answer that
/// begins the chain and restored reaches the same verdict and state hash.
fn restored_match_agrees(path: Path, instead: Value, draw: bool) {
    let mut c = Chain::new(path, &[stays(instead)]);
    c.poise();
    let restored = c.t.restored();
    let played = c.resolve(|_| true);
    assert_eq!(played.over == draw_game(), draw, "{path:?}: {played:?}");
    c.t.session = restored;
    let again = c.resolve(|_| true);
    assert_eq!(again.over, played.over, "{path:?}");
    assert_eq!(
        (again.life, again.hash),
        (played.life, played.hash),
        "{path:?}"
    );
}
#[test]
fn req_core_006_req_api_002_restored_match_draws_before_priority() {
    restored_match_agrees(Priority, gain(1), true);
}
#[test]
fn req_core_006_req_api_002_restored_match_draws_ending_the_turn() {
    restored_match_agrees(EndTurn, gain(1), true);
}
#[test]
fn req_core_006_req_api_002_restored_match_draws_ending_combat() {
    restored_match_agrees(EndCombat, counter("charge"), true);
}
/// Control: chains whose verdict does not depend on a growing number.
#[test]
fn req_core_006_req_api_002_restored_match_ends_the_same_way() {
    let lose = json!({"op": "LOSE_LIFE", "player": you(), "amount": lit(1)});
    for path in PATHS {
        restored_match_agrees(path, gain(0), true);
        restored_match_agrees(path, lose.clone(), false);
    }
}

// ---------------------------------------------------------------------------------------------
// A trigger that the checks themselves wait for.

/// REQ-LOOP-001, REQ-SBA-001; CR 104.4b, 704.3, 704.5v, 310.7: a Siege with defense 0 isn't put
/// into a graveyard while an ability of its own that triggered hasn't left the stack. "Whenever you
/// gain life, if you have 30 or more life, exile this" therefore ends the chain. Control: without
/// that ability nothing does.
#[test]
fn req_loop_001_a_siege_that_its_own_trigger_spares_ends_the_chain() {
    const SIEGE: &str = "test.siege";
    let event = json!({"kind": "LIFE_GAINED", "subject": you()});
    let mut leaves = triggered("leaves", event, json!([exile_it()]));
    leaves["interveningIf"] = compare(life(), "GE", 30);
    let abilities = json!([stays(gain(1)), leaves]);
    // CR 704.5w spares no other battle.
    for (subtypes, ends) in [(&["Siege"][..], true), (&[], false)] {
        let siege = card(SIEGE, "Battle", subtypes, "{0}", abilities.clone());
        let mut t = game(vec![siege]);
        in_hand(&mut t, SIEGE);
        let it = found(&t, "hands", SIEGE);
        cast(&mut t, it, "NORMAL");
        finish(&mut t);
        let mut over = None;
        for _ in 0..40 {
            // Its controller chooses the protector (CR 310.11).
            let answer = if has_priority(&t) {
                R::PassPriority
            } else {
                reply(&t.request(), true)
            };
            let r = submit(&mut t, answer);
            assert!(r.pending.is_some() || r.game_over.is_some(), "paused");
            over = r.game_over;
            if over.is_some() || t.count("exile", SIEGE) == 1 {
                break;
            }
        }
        if ends {
            assert_eq!(over, None);
            assert_eq!((t.life(1), t.count("exile", SIEGE)), (30, 1));
        } else {
            assert_eq!(over, draw_game());
            assert!((20..30).contains(&t.life(1)), "life {}", t.life(1));
        }
    }
}
