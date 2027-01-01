// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Twin matches (REQ-API-004, REQ-CORE-004, REQ-CORE-001; #494).
//!
//! Two matches begin with other hidden cards, another order of the libraries and another definition
//! of the cards that nobody has seen. They are played in lockstep: the same public actions, but
//! other secret choices of player 2. As long as player 1 has seen the same in both, every
//! determinized fork for player 1 is the same: refused with the same error or equal in its whole
//! state, hashed or not, with the same save, views, question and legal actions, and it goes on
//! alike. Nothing is listed as an exception.
//!
//! What player 1 has seen isn't only the view, which waits for the end of a resolution: it is also
//! what the zones of the unfinished resolution show them.
use super::super::*;
use crate::api::test_support::{P1, P2, config, deck_of, defs, engine};
use crate::choice::ChoicePayload;
use crate::fork::{UnknownCardPrior, identifies_card};
use crate::format::TimeoutPolicy;
use crate::sandbox::{PlayerMutation, SandboxCommand, SandboxRequest};
use crate::zones::{ZoneId, ZoneKind};
use fineprint_base::ids::{CardId, ObjectId};
use fineprint_base::prng::Pcg64Dxsm;
use fineprint_dsl::mana::ManaCostDSL;
use serde_json::{Value, json};
use std::fmt::Write as _;

type R = ChoiceResponse;

fn you() -> Value {
    json!({"ref": "CONTROLLER"})
}
fn foe() -> Value {
    json!({"ref": "EACH_OPPONENT"})
}
fn lit(n: i64) -> Value {
    json!({"LITERAL": n})
}
fn hand(player: Value) -> Value {
    json!({"zones": ["HAND"], "pred": "OWNED_BY", "player": player})
}
fn top(player: Value, n: i64) -> Value {
    json!({"zones": ["LIBRARY"], "pred": "OWNED_BY", "player": player, "count": lit(n),
        "ordering": {"by": "ZONE_POSITION", "direction": "ASC"}})
}
fn chosen(mut op: Value, chooser: Value, n: i64) -> Value {
    op["choice"] = json!({"kind": "OBJECTS", "chooser": chooser, "min": lit(n), "max": lit(n)});
    op
}
fn may() -> Value {
    json!({"op": "MAY", "player": you(), "body": [
        {"op": "GAIN_LIFE", "player": you(), "amount": lit(1)}]})
}
fn draw(player: Value, n: i64) -> Value {
    json!({"op": "DRAW", "player": player, "count": lit(n)})
}

fn card(id: &str, kind: &str, cost: &str, abilities: Value) -> CardDefinitionDSL {
    let mut d = defs().remove(0);
    d.card_def_id = id.into();
    let f = &mut d.faces[0];
    f.name = id.into();
    f.card_types = vec![kind.into()];
    f.subtypes.clear();
    let body = (kind == "Creature").then_some(fineprint_dsl::expr::ValueExpressionAST::Literal(1));
    (f.power, f.toughness) = (body.clone(), body);
    f.mana_cost = ManaCostDSL::parse(cost).ok();
    f.abilities = serde_json::from_value(abilities).unwrap();
    d.seal().unwrap()
}
fn spell(id: &str, effect: Value) -> CardDefinitionDSL {
    let ability = json!([{"kind": "SPELL", "abilityId": "run", "effect": effect}]);
    card(id, "Instant", "{0}", ability)
}

/// The names of the cards that nobody can cast. The two matches give the last three to different
/// cards.
const PLAIN: [&str; 6] = [
    "test.twin_plain_a",
    "test.twin_plain_b",
    "test.twin_plain_c",
    "test.twin_plain_d",
    "test.twin_plain_e",
    "test.twin_plain_f",
];

/// What else a pair of matches has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Extra {
    Nothing,
    /// A card that starts a child game after a secret pick.
    Child,
    /// Leaders. The one of player 2 is in the library or in the hand.
    Leader,
}

const LEADER: &str = "test.twin_leader";
const CHILD: &str = "test.twin_child";

fn named(w: &World, card: CardId, name: &str) -> bool {
    w.defs[&card].card_def_id.as_str() == name
}

/// Cards that hide, show, move and remember cards in every way the engine has.
fn cards(extra: Extra) -> Vec<CardDefinitionDSL> {
    let secret = json!({"op": "MOVE", "objects": hand(you()), "toZone": "LIBRARY",
        "position": "TOP"});
    let bottom = json!({"op": "MOVE", "objects": hand(you()), "toZone": "LIBRARY",
        "position": "BOTTOM"});
    let aside = json!({"op": "MOVE", "objects": hand(you()), "toZone": "EXILE",
        "faceDown": true});
    let hold = json!({"op": "REMEMBER", "key": "kept", "into": "MEMORY",
        "objects": hand(you())});
    let kept = json!({"ref": "REMEMBERED", "key": "kept"});
    let at_end = |effect: Value| {
        json!({"op": "CREATE_DELAYED_TRIGGER", "oneShot": true, "effect": effect,
            "trigger": {"mode": "PHASE_STEP", "step": "END",
                "whose": {"players": "ALL_PLAYERS"}}})
    };
    let find = |to: &str, extra: Value| {
        let mut op = json!({"op": "SEARCH_LIBRARY", "player": you(),
            "selector": {"zones": ["LIBRARY"]}, "count": lit(1), "toZone": to});
        if let (Some(op), Value::Object(extra)) = (op.as_object_mut(), extra) {
            op.extend(extra);
        }
        op
    };
    let shuffle = json!({"op": "SHUFFLE", "player": you()});
    let scripts = [
        (
            "arrange",
            json!([
            {"op": "PUT_ON_TOP_OR_BOTTOM", "objects": top(you(), 3), "player": you()}, may()]),
        ),
        (
            "tutor",
            json!([find("HAND", json!({})), shuffle.clone(), may()]),
        ),
        (
            "stack_top",
            json!([draw(you(), 1), chosen(secret.clone(), you(), 1), may()]),
        ),
        (
            "stack_bottom",
            json!([draw(you(), 2), chosen(bottom, you(), 2), may()]),
        ),
        (
            "peek_hand",
            json!([{"op": "REVEAL", "to": you(), "objects": hand(foe())}, may()]),
        ),
        (
            "show_hand",
            json!([{"op": "REVEAL", "to": foe(), "objects": hand(you())}, may()]),
        ),
        (
            "peek_top",
            json!([{"op": "REVEAL", "to": you(), "objects": top(foe(), 2)}, may()]),
        ),
        (
            "throw",
            json!([{"op": "DISCARD", "player": foe(), "count": lit(1)}, may()]),
        ),
        ("aside", json!([chosen(aside.clone(), you(), 1), may()])),
        (
            "borrow",
            json!([
                hold,
                draw(you(), 1),
                may(),
                chosen(
                    json!({"op": "MOVE", "objects": kept, "toZone": "LIBRARY",
                "position": "TOP"}),
                    you(),
                    1
                ),
                may()
            ]),
        ),
        (
            "later",
            json!([
                hold,
                at_end(json!([{"op": "REVEAL", "to": foe(), "objects": top(you(), 1)}])),
                chosen(aside, you(), 1),
                may(),
                at_end(json!([{"op": "MOVE", "toZone": "HAND",
                "objects": {"zones": ["EXILE"], "pred": "OWNED_BY", "player": you()}}]))
            ]),
        ),
        (
            "impulse",
            json!([
            {"op": "REMEMBER", "key": "imp", "into": "MEMORY", "objects": top(you(), 1)},
            {"op": "MOVE", "objects": {"ref": "REMEMBERED", "key": "imp"}, "toZone": "EXILE"},
            {"op": "PLAY_PERMISSION_GRANT", "duration": {"kind": "UNTIL_END_OF_TURN"},
                "who": you(), "objects": {"zones": ["EXILE"], "pred": "SAME_AS",
                "ref": "REMEMBERED", "key": "imp"}}]),
        ),
        (
            "dig",
            json!([{"op": "MANIFEST", "objects": top(you(), 1)}, may()]),
        ),
        (
            "wheel",
            json!([draw(json!({"players": "ALL_PLAYERS"}), 1), may()]),
        ),
        (
            "mill",
            json!([{"op": "MILL", "player": foe(), "count": lit(1)}, may()]),
        ),
        ("mix", json!([shuffle, may()])),
    ];
    let mut all: Vec<_> = scripts
        .into_iter()
        .map(|(id, effect)| spell(&format!("test.twin_{id}"), effect))
        .collect();
    all.push(card(
        "test.twin_lens",
        "Artifact",
        "{0}",
        json!([{"kind": "TRIGGERED",
        "abilityId": "end", "effect": [chosen(secret, you(), 1)],
        "trigger": {"mode": "PHASE_STEP", "step": "END", "whose": you()}}]),
    ));
    let lamp = json!([{"kind": "STATIC", "abilityId": "lamp", "effects": [{"type": "RULE",
        "kind": "ZONE_RULE", "action": "REVEAL_TOP", "zone": "LIBRARY", "players": you()}]}]);
    all.push(card("test.twin_lamp", "Artifact", "{0}", lamp));
    match extra {
        Extra::Nothing => (),
        Extra::Child => {
            let start = json!({"op": "NATIVE_EFFECT", "id": "native.subgame.start",
                "version": 1, "params": {}});
            let effect = json!([
                chosen(json!({"op": "MOVE", "objects": hand(foe()), "toZone": "LIBRARY",
                    "position": "TOP"}), foe(), 1),
                start,
                {"op": "GAIN_LIFE", "player": you(), "amount": lit(1)}
            ]);
            all.push(spell(CHILD, effect));
        }
        Extra::Leader => {
            let mut leader = card(LEADER, "Creature", "{0}", json!([]));
            leader.faces[0].supertypes = vec!["Legendary".into()];
            leader.leader_eligibility = Some(fineprint_dsl::card::LeaderEligibilityDSL {
                eligible: true,
                partner_abilities: vec![],
            });
            all.push(leader.seal().unwrap());
            let more = |n| {
                card(
                    &format!("test.twin_extra_{n}"),
                    "Creature",
                    "{9}",
                    json!([]),
                )
            };
            all.extend((0..30).map(more));
        }
    }
    all.push(card("test.twin_walker", "Creature", "{0}", json!([])));
    all.extend(PLAIN.map(|id| card(id, "Creature", "{9}", json!([]))));
    all
}

/// How the two matches of a pair are set up.
#[derive(Clone, Copy, Debug)]
struct Setup {
    /// Whether the players know each other's deck lists.
    open: bool,
    /// Whether the match starts with a rearrangement of the hidden cards.
    arranged: bool,
    seed: u64,
    /// Whether some sandbox edits are made between and inside actions.
    edits: bool,
    extra: Extra,
}

struct Twin {
    e: RulesEngine,
    id: MatchSessionId,
}

/// What player 1 sees of an object: where it is, and which card it is if they know it.
type Seen = (ZoneId, Option<usize>, Option<(ObjectId, CardId, String)>);

impl Twin {
    fn new(setup: Setup, second: bool) -> Twin {
        let mut e = engine();
        let all = cards(setup.extra);
        let report = e.register_card_definitions(all.clone());
        assert!(report.rejected.is_empty(), "{report:?}");
        let faults: Vec<_> = e.get_card_support_report();
        let faults: Vec<_> = faults.iter().filter(|f| !f.faults.is_empty()).collect();
        assert!(faults.is_empty(), "{faults:?}");
        let mut c = config(TimeoutPolicy::AutoPass);
        c.format.deck.max_copies = 60;
        c.format.deck_lists_open = setup.open;
        c.format.starting_hand_size = 7;
        c.format.starting_life = 60;
        c.starting_player = Some(P1);
        if setup.extra == Extra::Child {
            c.format.format_id = "subgame".into();
        }
        let playable: Vec<_> = all
            .iter()
            .filter(|d| !PLAIN.contains(&&*d.card_def_id) && d.card_def_id != LEADER)
            .collect();
        let deck = |last: [&str; 3]| {
            // Such a deck has one card of each name.
            let [some, many] = if setup.extra == Extra::Leader {
                [1, 1]
            } else {
                [2, 3]
            };
            let mut deck = deck_of(&playable[0].card_def_id, some);
            for d in &playable[1..] {
                deck.main.extend(deck_of(&d.card_def_id, some).main);
            }
            for name in PLAIN[..3].iter().chain(&last) {
                deck.main.extend(deck_of(name, many).main);
            }
            deck
        };
        let [d, e1, f] = [PLAIN[3], PLAIN[4], PLAIN[5]];
        // An open list tells the names, and the ids follow its order.
        let other = if second && !setup.open {
            [f, d, e1]
        } else {
            [d, e1, f]
        };
        c.decks = vec![deck([d, e1, f]), deck(other)];
        if setup.extra == Extra::Leader {
            c.format.leader = crate::format::preset("leader").unwrap().leader;
            for deck in &mut c.decks {
                deck.command_zone = vec![LEADER.into()];
                deck.main.extend(deck_of(LEADER, 1).main);
            }
        }
        let id = e.create_match(c, setup.seed).unwrap();
        let mut t = Twin { e, id };
        if setup.arranged {
            for _ in 0..20 {
                let q = t.question();
                if matches!(q.payload, ChoicePayload::PriorityAction { .. }) {
                    break;
                }
                t.answer(usual(&q)).unwrap();
            }
            t.arrange(second, setup.extra);
        }
        t
    }

    fn session(&self) -> &Session {
        self.e.session(self.id).unwrap()
    }
    fn live(&self) -> &World {
        &self.session().live
    }
    fn question(&self) -> PendingChoiceRequest {
        self.e.get_pending_choice(self.id).unwrap().unwrap()
    }
    fn over(&self) -> bool {
        self.e.get_pending_choice(self.id).unwrap().is_none()
    }
    fn answer(&mut self, response: R) -> Result<(), ApiError> {
        let q = self.question();
        let action = PlayerAction::Respond {
            request_id: q.request_id,
            response,
        };
        self.e.submit_action(self.id, q.chooser, action).map(drop)
    }
    fn edit(&mut self, command: SandboxCommand) {
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: false,
        };
        self.e.execute_sandbox_command(self.id, &request).unwrap();
    }

    /// Two cards of the hand of player 2 change places with library cards, other ones in each
    /// match, and the libraries get another order below the first cards of player 1.
    fn arrange(&mut self, second: bool, extra: Extra) {
        let all = self.live().zones.contents(ZoneId::Command);
        let lead = all.into_iter().find(|&id| {
            let o = self.live().zones.object(id).unwrap();
            o.owner == P2 && self.live().defs[&o.card].card_def_id == LEADER
        });
        let hide = |object, to| SandboxCommand::MoveObject {
            object,
            to,
            position: crate::zones::Position::Bottom,
            bypass_replacements: true,
            bypass_triggers: true,
        };
        if extra == Extra::Child {
            self.edit(SandboxCommand::SpawnCard {
                card_def_id: CHILD.into(),
                zone: ZoneId::Hand(P1),
                position: crate::zones::Position::Bottom,
                owner: P1,
                controller: P1,
                face_down: false,
            });
        }
        if let Some(object) = lead {
            self.edit(hide(object, ZoneId::Library(P2)));
        }
        for _ in 0..2 {
            let w = self.live();
            let plain = |id: &ObjectId| {
                let name = &w.defs[&w.zones.object(*id).unwrap().card].card_def_id;
                PLAIN.contains(&&**name)
            };
            let leads = |id: &ObjectId| {
                second && w.defs[&w.zones.object(*id).unwrap().card].card_def_id == LEADER
            };
            let pick = |zone| {
                let mut ids = w.zones.contents(zone);
                ids.retain(|&id| !named(w, w.zones.object(id).unwrap().card, LEADER));
                // A hand without a plain card gives another one: the counts are public.
                if ids.iter().any(plain) {
                    ids.retain(plain);
                }
                ids.sort_unstable();
                let lead = w
                    .zones
                    .contents(ZoneId::Library(P2))
                    .into_iter()
                    .find(leads);
                if let Some(lead) = lead.filter(|_| zone == ZoneId::Library(P2)) {
                    Some(lead)
                } else if second {
                    ids.pop()
                } else {
                    ids.first().copied()
                }
            };
            let moves = [
                (pick(ZoneId::Hand(P2)), ZoneId::Library(P2)),
                (pick(ZoneId::Library(P2)), ZoneId::Hand(P2)),
            ];
            for (object, to) in moves {
                let Some(object) = object else { continue };
                self.edit(hide(object, to));
            }
        }
        // A child game deals the library cards of player 1 again.
        let kept = if extra == Extra::Child { 60 } else { 12 };
        for (player, kept) in [(P1, kept), (P2, 0)] {
            let mut order = self.live().zones.contents(ZoneId::Library(player));
            if second {
                let kept = kept.min(order.len());
                order[kept..].reverse();
            }
            self.edit(SandboxCommand::SetLibraryOrder { player, order });
        }
    }

    /// The zones and the knowledge at the open question.
    fn now(&self) -> (Zones, Permanents, crate::knowledge::Knowledge) {
        let w = self.live();
        let now = self.session().chunk.as_ref().and_then(Chunk::pending);
        now.and_then(|r| w.unfinished(r)).map_or_else(
            || {
                (
                    w.zones.clone(),
                    w.permanents.clone(),
                    w.play.knowledge.clone(),
                )
            },
            |u| (u.zones, u.permanents, u.knowledge),
        )
    }

    fn known(&self, id: ObjectId) -> bool {
        let (zones, permanents, knowledge) = self.now();
        zones.object(id).is_none_or(|&record| {
            identifies_card(
                &knowledge,
                &permanents,
                record,
                record.card,
                &BTreeSet::from([P1]),
            )
        })
    }

    /// What player 1 sees now.
    fn seen(&self, before: &BTreeMap<CardId, u64>) -> (Vec<Seen>, BTreeMap<CardId, u64>, Value) {
        let (zones, permanents, knowledge) = self.now();
        let w = self.live();
        let me = BTreeSet::from([P1]);
        let mut out = Vec::new();
        let mut shown = BTreeMap::new();
        let mut ids = zones.all_object_ids();
        ids.sort_unstable();
        for id in ids {
            let &record = zones.object(id).unwrap();
            let count = knowledge.showings(&me, record.card);
            shown.insert(record.card, count);
            if !identifies_card(&knowledge, &permanents, record, record.card, &me) {
                // The number of cards in a hidden zone, and every face-down object, are public.
                let place = (!record.zone.kind().is_public()).then_some(0);
                out.push((record.zone, place, None));
                continue;
            }
            // A look at library cards in place shows their order.
            let looked = count > before.get(&record.card).copied().unwrap_or_default();
            let place = (record.zone.kind() == ZoneKind::Library && looked)
                .then(|| zones.contents(record.zone).iter().position(|&o| o == id))
                .flatten();
            let name = w.printed_card(record.card).map(|d| d.card_def_id.clone());
            out.push((
                record.zone,
                place,
                Some((id, record.card, name.unwrap_or_default())),
            ));
        }
        out.sort();
        shown.retain(|_, n| *n > 0);
        (out, shown, self.view(self.id))
    }

    fn view(&self, id: MatchSessionId) -> Value {
        let mut view = self.e.get_player_view(id, Viewer::Player(P1)).unwrap();
        // They belong to the session and its generator (REQ-NET-001).
        view.match_id.clear();
        view.state_hash.clear();
        let mut view = serde_json::to_value(view).unwrap();
        let q = self.e.get_pending_choice(id).unwrap();
        let own = q.filter(|q| q.chooser == P1).map(|q| format!("{q:?}"));
        view["question"] = json!(own);
        view
    }

    /// Everything that a fork for player 1 has.
    fn fork(&mut self, salt: u64) -> Result<Outputs, String> {
        let options = ForkOptions {
            determinize_for: Some(P1),
            fork_salt: Some(salt),
            unknown_card_prior: UnknownCardPrior {
                lists: BTreeMap::from([(
                    P2,
                    self.e
                        .cards
                        .keys()
                        .filter(|k| k.contains("twin"))
                        .map(|k| (k.clone(), 4))
                        .collect(),
                )]),
            },
        };
        let id = self
            .e
            .fork_match(self.id, options)
            .map_err(|e| format!("{e:?}"))?;
        let view = self.view(id);
        let session = self.e.session(id).unwrap();
        let root = session.root.clone().unwrap();
        let mut worlds: Vec<_> = root.parents.iter().map(|(w, a)| (w, a)).collect();
        worlds.push((&root.world, &root.prefix));
        let mut text = String::new();
        for (world, answers) in worlds {
            describe(world, &mut text);
            let _ = writeln!(text, "{answers:#?}");
        }
        describe(&session.live, &mut text);
        let _ = writeln!(text, "{} {:?} {:?}", root.key, root.shortcut, root.excluded);
        let _ = writeln!(text, "{:#?}", self.e.get_pending_choice(id));
        let _ = writeln!(
            text,
            "{:#?}",
            self.e.get_omniscient_state(id).map(|mut o| {
                o.match_id.clear();
                o
            })
        );
        let save = self.e.serialize_state(id).unwrap();
        self.e.sessions.remove(&id);
        Ok(Outputs { view, text, save })
    }
}

#[derive(PartialEq)]
struct Outputs {
    view: Value,
    text: String,
    save: Vec<u8>,
}

/// Every field of `world` but the vocabulary, which is the same static data for every match.
fn describe(world: &World, out: &mut String) {
    let World {
        catalog,
        play,
        game,
        zones,
        ids,
        permanents,
        memories,
        lki,
        events,
        replacements,
        sba_env,
        defs,
        texts: _,
        live: _,
        format,
        start,
        starting_player,
        turn_state,
        scheduler,
        game_over,
        vocabulary: _,
    } = world;
    let names: BTreeMap<_, _> = defs.iter().map(|(c, d)| (c, &d.card_def_id)).collect();
    let mut part = |name: &str, value: &dyn std::fmt::Debug| {
        let _ = writeln!(out, "{PART}{name}\n{value:#?}");
    };
    part("catalog", &catalog.keys().collect::<Vec<_>>());
    part("defs", &names);
    part("zones", zones);
    part("knowledge", &play.knowledge);
    part("game", game);
    part("ids", ids);
    part("permanents", permanents);
    part("memories", memories);
    part("lki", lki);
    part("events", events);
    part("replacements", replacements);
    part("rules", &(sba_env, format, start, starting_player));
    part("turn", &(turn_state, scheduler, game_over));
    part("play", play);
}

/// Begins a part of a description.
const PART: &str = "\u{1}";

/// The first difference of each part.
fn differences(a: &str, b: &str) -> String {
    let parts = a.split(PART).zip(b.split(PART)).filter(|(x, y)| x != y);
    let all: Vec<_> = parts
        .map(|(x, y)| {
            let name = x.lines().next().unwrap_or_default();
            format!("[{name}] {}", difference(x, y))
        })
        .collect();
    all.join("\n")
}

/// The first lines that differ, each with the lines around it.
fn difference(a: &str, b: &str) -> String {
    let (a, b): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
    let at = a
        .iter()
        .zip(&b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let mut path = Vec::new();
    let mut indent = usize::MAX;
    for line in a[..(at + 1).min(a.len())].iter().rev() {
        let own = line.len() - line.trim_start().len();
        if own < indent {
            indent = own;
            path.push(line.trim());
        }
    }
    path.reverse();
    let near = |x: &[&str]| x[at.min(x.len())..(at + 6).min(x.len())].join("\n");
    format!(
        "{}\n--- first\n{}\n--- second\n{}",
        path.join(" / "),
        near(&a),
        near(&b)
    )
}

fn usual(q: &PendingChoiceRequest) -> R {
    match &q.payload {
        ChoicePayload::PriorityAction { .. } => R::PassPriority,
        ChoicePayload::MulliganDecision { .. } => R::KeepHand { bottom: vec![] },
        _ => q.default_on_timeout.clone(),
    }
}

/// `answer` with the card for each object, which is the same in both matches.
fn by_card(w: &World, answer: &R) -> String {
    let text = format!("{answer:?}");
    let mut parts = text.split("ObjectId(");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (id, rest) = part.split_once(')').unwrap();
        let card = w
            .zones
            .object(ObjectId::new(id.parse().unwrap()))
            .map(|o| o.card);
        let _ = write!(out, "{card:?}{rest}");
    }
    out
}

fn below(prng: &mut Pcg64Dxsm, n: usize) -> usize {
    usize::try_from(prng.next_bounded(n.max(1) as u64).unwrap_or(0)).unwrap()
}

/// The next answer in both matches. `None` if player 1 is asked something else in each.
fn answers(twins: &[Twin; 2], prng: &mut Pcg64Dxsm) -> Option<[R; 2]> {
    let [a, b] = twins;
    let (q, r) = (a.question(), b.question());
    if (q.chooser, q.choice_type) != (r.chooser, r.choice_type) {
        return None;
    }
    if let (
        ChoicePayload::PriorityAction { actions, .. },
        ChoicePayload::PriorityAction {
            actions: others, ..
        },
    ) = (&q.payload, &r.payload)
    {
        let theirs: BTreeMap<_, _> = others.iter().map(|x| (by_card(b.live(), x), x)).collect();
        let both: Vec<_> = actions
            .iter()
            .filter_map(|x| Some((x, *theirs.get(&by_card(a.live(), x))?)))
            .collect();
        // The first child game starts as soon as it can.
        let starts = |x: &R| match x {
            R::InitiateCast { object, .. } => {
                a.session().parents.is_empty() && {
                    let w = a.live();
                    let card = w.zones.object(*object).map(|o| o.card);
                    card.is_some_and(|c| named(w, c, CHILD))
                }
            }
            _ => false,
        };
        if let Some((x, y)) = both.iter().find(|(x, _)| starts(x)) {
            return Some([(*x).clone(), (*y).clone()]);
        }
        let w = a.live();
        let starting = w.zones.contents(ZoneId::Stack).into_iter().any(|id| {
            let card = w.zones.object(id).unwrap().card;
            w.printed_card(card).is_some_and(|d| d.card_def_id == CHILD)
        });
        if both.is_empty() || starting || below(prng, 5) == 0 {
            return Some([R::PassPriority, R::PassPriority]);
        }
        let (x, y) = both[below(prng, both.len())];
        return Some([x.clone(), y.clone()]);
    }
    let secret = |t: &Twin, ids: &[ObjectId]| ids.iter().any(|&id| !t.known(id));
    if q.chooser == P2 {
        if let (
            ChoicePayload::SelectObjectsFromZone { candidates: x },
            ChoicePayload::SelectObjectsFromZone { candidates: y },
        ) = (&q.payload, &r.payload)
            && (secret(a, x) || secret(b, y))
        {
            let most = usize::try_from(q.max.min(r.max))
                .unwrap()
                .min(x.len())
                .min(y.len());
            let least = usize::try_from(q.min.max(r.min)).unwrap().min(most);
            let n = least + below(prng, most - least + 1);
            let mut pick = |ids: &[ObjectId]| {
                let mut ids = ids.to_vec();
                prng.shuffle(&mut ids);
                ids.truncate(n);
                R::SubmitObjectSelection { objects: ids }
            };
            let both = [pick(x), pick(y)];
            let fits = q.validate(&both[0]).is_ok() && r.validate(&both[1]).is_ok();
            return Some(if fits { both } else { [usual(&q), usual(&r)] });
        }
        if let (
            ChoicePayload::OrderCards { cards: x, .. },
            ChoicePayload::OrderCards { cards: y, .. },
        ) = (&q.payload, &r.payload)
            && x.len() == y.len()
        {
            let mut order = |ids: &[ObjectId]| {
                let mut top = ids.to_vec();
                prng.shuffle(&mut top);
                R::SubmitOrdering {
                    top,
                    bottom: vec![],
                    graveyard: vec![],
                }
            };
            let both = [order(x), order(y)];
            let fits = q.validate(&both[0]).is_ok() && r.validate(&both[1]).is_ok();
            return Some(if fits { both } else { [usual(&q), usual(&r)] });
        }
    }
    let same = [R::Yes, R::No, R::Accept];
    if let Some(yes) = same
        .iter()
        .find(|x| q.validate(x).is_ok() && r.validate(x).is_ok())
    {
        let answer = if below(prng, 2) == 0 {
            yes.clone()
        } else {
            usual(&q)
        };
        if r.validate(&answer).is_ok() {
            return Some([answer.clone(), answer]);
        }
    }
    if let ChoicePayload::SelectObjectsFromZone { candidates } = &q.payload {
        let most = usize::try_from(q.max).unwrap().min(candidates.len());
        let least = usize::try_from(q.min).unwrap().min(most);
        let mut objects = candidates.clone();
        prng.shuffle(&mut objects);
        objects.truncate(least + below(prng, most - least + 1));
        let answer = R::SubmitObjectSelection { objects };
        if q.validate(&answer).is_ok() && r.validate(&answer).is_ok() {
            return Some([answer.clone(), answer]);
        }
    }
    let both = [usual(&q), usual(&r)];
    (by_card(a.live(), &both[0]) == by_card(b.live(), &both[1])).then_some(both)
}

/// Plays one pair. How often the forks were compared, how many of the comparisons were refusals, and
/// how many were in a child game.
fn compare(setup: Setup, steps: usize) -> Result<[usize; 3], String> {
    let mut twins = [false, true].map(|second| Twin::new(setup, second));
    let mut prng = Pcg64Dxsm::from_u64_seed(setup.seed ^ 0x7477_696e);
    let mut shown = [BTreeMap::new(), BTreeMap::new()];
    let mut history = Vec::new();
    let (mut compared, mut refused, mut nested) = (0, 0, 0);
    for step in 0..steps {
        if twins.iter().any(Twin::over) {
            break;
        }
        let [a, b] = [0, 1].map(|i| {
            let (seen, counts, view) = twins[i].seen(&shown[i]);
            shown[i] = counts;
            (seen, view)
        });
        if a != b || shown[0] != shown[1] {
            break;
        }
        nested += usize::from(!twins[0].session().parents.is_empty());
        for salt in [0, 1] {
            let at = || format!("{setup:?} step {step} salt {salt}: {}", history.join("; "));
            let [x, y] = twins.each_mut().map(|t| t.fork(salt));
            compared += 1;
            match (x, y) {
                (Ok(x), Ok(y)) => {
                    if x.text != y.text {
                        return Err(format!("{}\n{}", at(), differences(&x.text, &y.text)));
                    }
                    if x != y {
                        return Err(format!("{}: the outputs differ", at()));
                    }
                    // No fork contradicts the player.
                    let q = twins[0].question();
                    let ours = &a.1;
                    if q.chooser == P1 && x.view != *ours {
                        let (x, y) = (format!("{:#}", x.view), format!("{ours:#}"));
                        return Err(format!("{}: another view\n{}", at(), difference(&x, &y)));
                    }
                }
                (Err(x), Err(y)) if x == y => refused += 1,
                (x, y) => {
                    let of =
                        |x: Result<Outputs, String>| x.err().unwrap_or_else(|| "a fork".into());
                    return Err(format!("{}: {} against {}", at(), of(x), of(y)));
                }
            }
        }
        // In the middle of a resolution, too.
        let inside = !matches!(
            twins[0].question().payload,
            ChoicePayload::PriorityAction { .. }
        );
        if setup.edits && (step % 7 == 6 || inside && step % 2 == 0) {
            let mutations = vec![PlayerMutation::SetLife(40)];
            for t in &mut twins {
                t.edit(SandboxCommand::MutatePlayer {
                    player: P1,
                    mutations: mutations.clone(),
                });
            }
            history.push("edit".into());
            continue;
        }
        let Some(both) = answers(&twins, &mut prng) else {
            break;
        };
        history.push(by_card(twins[0].live(), &both[0]));
        for (t, answer) in twins.iter_mut().zip(both) {
            t.answer(answer).unwrap();
        }
    }
    Ok([compared, refused, nested])
}

fn run(setup: impl Fn(u64) -> Setup, seeds: std::ops::Range<u64>, steps: usize) {
    let (mut compared, mut refused, mut nested, mut wrong) = (0, 0, 0, Vec::new());
    let child = setup(0).extra == Extra::Child;
    for seed in seeds {
        match compare(setup(seed), steps) {
            Ok([_, _, 0]) if child => wrong.push(format!("seed {seed}: no child game")),
            Ok([0, ..]) => wrong.push(format!("seed {seed}: apart from the start")),
            Ok([n, r, c]) => {
                compared += n;
                refused += r;
                nested += c;
            }
            Err(why) => wrong.push(why),
        }
    }
    assert!(
        wrong.is_empty(),
        "{} pairs differ\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
    assert_eq!(nested > 0, child, "child games");
    assert_eq!(refused, 0, "of {compared}");
}

/// REQ-API-004, REQ-CORE-004, REQ-CORE-001 (#494).
#[test]
fn req_api_004_twin_matches_have_equal_forks() {
    for open in [true, false] {
        run(
            |seed| Setup {
                open,
                arranged: true,
                seed,
                edits: false,
                extra: Extra::Nothing,
            },
            0..2,
            60,
        );
    }
}

/// REQ-API-004, REQ-CORE-004 (#494). During the opening deal too.
#[test]
fn req_api_004_twin_matches_have_equal_forks_in_the_deal() {
    run(
        |seed| Setup {
            open: false,
            arranged: false,
            seed,
            edits: false,
            extra: Extra::Nothing,
        },
        0..2,
        6,
    );
}

/// REQ-API-004, REQ-CORE-004, REQ-API-003 (#494). With sandbox edits between and inside actions.
#[test]
fn req_api_004_twin_matches_have_equal_forks_after_edits() {
    run(
        |seed| Setup {
            open: true,
            arranged: true,
            seed,
            edits: true,
            extra: Extra::Nothing,
        },
        0..2,
        60,
    );
}

/// REQ-API-004, REQ-CORE-004, CR 730.1a (#494). In child games, which show cards of the
/// library around them.
#[test]
fn req_api_004_twin_matches_have_equal_forks_in_child_games() {
    run(
        |seed| Setup {
            open: true,
            arranged: true,
            seed,
            edits: false,
            extra: Extra::Child,
        },
        0..8,
        36,
    );
}

/// REQ-API-004, REQ-CORE-004, CR 903.3 (#494). Everybody knows which card is a leader, and nobody
/// else whether it is in the library or in the hand.
#[test]
fn req_api_004_twin_matches_have_equal_forks_with_leaders() {
    run(
        |seed| Setup {
            open: true,
            arranged: true,
            seed,
            edits: false,
            extra: Extra::Leader,
        },
        0..3,
        40,
    );
}

/// REQ-CORE-001, CR 117.1. An answer after a grant of priority runs on from that grant, and the
/// match is the same as one that plays the whole turn again for every answer: its whole state, its
/// question and its events.
#[test]
fn req_core_001_runs_go_on_from_the_latest_grant_of_priority() {
    for (extra, edits) in [
        (Extra::Nothing, false),
        (Extra::Nothing, true),
        (Extra::Child, false),
        (Extra::Leader, false),
    ] {
        let mut went_on = 0;
        for seed in 0..2 {
            let setup = Setup {
                open: true,
                arranged: edits,
                seed,
                edits,
                extra,
            };
            let mut twins = [0, 1].map(|_| Twin::new(setup, false));
            let mut prng = Pcg64Dxsm::from_u64_seed(seed ^ 0x676f_206f);
            let mut history = Vec::new();
            for step in 0..60 {
                if twins[0].over() {
                    break;
                }
                let [a, b] = [0, 1].map(|i| {
                    let t: &Twin = &twins[i];
                    let mut text = String::new();
                    describe(t.live(), &mut text);
                    let _ = writeln!(text, "{PART}question\n{:#?}", t.question());
                    let _ = writeln!(text, "{PART}events\n{:#?}", t.session().delta);
                    text
                });
                let at = || format!("{setup:?} step {step}: {}", history.join("; "));
                assert!(a == b, "{}\n{}", at(), differences(&a, &b));
                if edits && step % 7 == 6 {
                    for t in &mut twins {
                        t.edit(SandboxCommand::MutatePlayer {
                            player: P1,
                            mutations: vec![PlayerMutation::SetLife(40)],
                        });
                    }
                    history.push("edit".into());
                    continue;
                }
                let chunk = |t: &mut Twin| t.e.session_mut(t.id).unwrap().chunk.take().unwrap();
                let mut old = chunk(&mut twins[1]);
                old.go_on_from_base();
                twins[1].e.session_mut(twins[1].id).unwrap().chunk = Some(old);
                went_on += usize::from(twins[0].session().chunk.as_ref().unwrap().goes_on());
                let [answer, _] = answers(&twins, &mut prng).unwrap();
                history.push(format!("{answer:?}"));
                let [x, y] = twins.each_mut().map(|t| t.answer(answer.clone()));
                assert_eq!(x, y);
            }
        }
        // A child game and its parent keep to the whole run.
        assert_eq!(went_on > 30, extra != Extra::Child, "{went_on}");
    }
}
