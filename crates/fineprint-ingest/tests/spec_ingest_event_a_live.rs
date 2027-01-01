// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-005, REQ-ING-008, REQ-ING-010a, REQ-DSL-013, REQ-DSL-014, R11: the whole-clause
//! shapes of clauses.pest, from invented rules text through registration to their effect in a
//! match. Every card costs {0} or is arranged, so nobody ever has mana.

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::{
    api::{IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine},
    choice::{
        AllowedValues, ChoicePayload, ChoiceResponse, ChoiceTarget, ChoiceValue,
        PendingChoiceRequest,
    },
    format::{DeckEntry, DeckSubmission, preset},
    sandbox::{PermanentMutation, SandboxCommand, SandboxRequest},
    view::Viewer,
    zones::{Position, ZoneId},
};
use fineprint_dsl::{
    card::{CardDefinitionDSL, SupportStatus},
    vocab::RulesVocabulary,
};
use fineprint_ingest::{
    grammar::Grammar,
    import::normalize::normalize_card,
    status::{Overrides, build},
    tokenize::TokenizerConfig,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ME: PlayerId = PlayerId::new(1);
const FOE: PlayerId = PlayerId::new(2);
const DECK: u32 = 40;
const FIELD: ZoneId = ZoneId::Battlefield;
const NAMES: [&str; 5] = [
    "Alpha Sample",
    "Beta Sample",
    "Gamma Sample",
    "Delta Sample",
    "Epsilon Sample",
];
/// A vanilla 2/2 that satisfies "if you control a Bear".
const BEAR: (&str, &str, &str) = ("Creature — Bear", "{1}", "");

fn id(n: usize) -> String {
    format!("00000000-0000-0000-0000-{:012}", n + 1)
}

fn card(n: usize, (type_line, cost, text): (&str, &str, &str)) -> CardDefinitionDSL {
    let mut raw = json!({"oracle_id":id(n),"name":NAMES[n],"layout":"normal",
        "type_line":type_line,"mana_cost":cost,"oracle_text":text});
    if type_line.contains("Creature") {
        raw["power"] = json!("2");
        raw["toughness"] = json!("2");
    }
    let config = TokenizerConfig::default();
    let grammar = Grammar::new(RulesVocabulary::bundled().unwrap(), &config);
    let records = [normalize_card(&raw).unwrap()];
    let mut out = build(&records, &grammar, &Overrides::default(), &BTreeMap::new()).unwrap();
    let def = out.definitions.remove(&id(n)).unwrap();
    assert_eq!(def.support_status, SupportStatus::AutoParsed, "{text}");
    def
}

/// A match stopped at the first player's priority in their first main phase, and how that
/// player answers.
struct Table {
    engine: RulesEngine,
    session: MatchSessionId,
    /// How many objects to select, up to the maximum.
    take: usize,
    /// Preferred targets. A slot that needs a target and finds none takes its first one.
    aim: Vec<ChoiceTarget>,
    /// The answer to a request for a number.
    number: i64,
    /// Whether offers are accepted.
    accept: bool,
}

impl Table {
    /// Both decks are copies of the first card. The others are arranged with [`Table::spawn`].
    fn new(cards: &[(&str, &str, &str)]) -> Table {
        let mut engine = RulesEngine::new();
        let defs = cards.iter().enumerate().map(|(n, c)| card(n, *c)).collect();
        let report = engine.register_card_definitions(defs);
        assert!(report.rejected.is_empty(), "{report:?}");
        let mut format = preset("core-duel").unwrap();
        format.format_id = "test.clauses".into();
        format.deck.min_main = DECK;
        format.deck.max_main = Some(DECK);
        format.deck.max_copies = DECK;
        format.deck.max_sideboard = 0;
        format.banlist_ref = None;
        let deck = DeckSubmission {
            leader_colors: Default::default(),
            card_colors: Default::default(),
            sticker_sheets: Vec::new(),
            command_zone: vec![],
            main: vec![DeckEntry {
                card_def_id: id(0),
                count: DECK,
            }],
            sideboard: vec![],
        };
        let config = MatchConfig {
            format,
            decks: vec![deck.clone(), deck],
            starting_player: Some(ME),
        };
        let session = engine.create_match(config, 7).unwrap();
        let mut table = Table {
            engine,
            session,
            take: 0,
            aim: vec![],
            number: 0,
            accept: false,
        };
        for _ in 0..40 {
            let req = table.pending();
            let main = table.view()["turnInfo"]["phase"] == "PRECOMBAT_MAIN";
            if main
                && req.chooser == ME
                && matches!(req.payload, ChoicePayload::PriorityAction { .. })
            {
                return table;
            }
            table.respond(&req);
        }
        panic!("no main phase");
    }

    fn pending(&self) -> PendingChoiceRequest {
        self.engine
            .get_pending_choice(self.session)
            .unwrap()
            .unwrap()
    }

    fn view(&self) -> Value {
        json!(
            self.engine
                .get_player_view(self.session, Viewer::Player(ME))
                .unwrap()
        )
    }

    fn submit(&mut self, req: &PendingChoiceRequest, response: ChoiceResponse) {
        let action = PlayerAction::Respond {
            request_id: req.request_id,
            response,
        };
        self.engine
            .submit_action(self.session, req.chooser, action)
            .unwrap();
    }

    fn answer(&self, req: &PendingChoiceRequest) -> ChoiceResponse {
        match &req.payload {
            ChoicePayload::PriorityAction { .. } => ChoiceResponse::PassPriority,
            ChoicePayload::MulliganDecision { .. } => ChoiceResponse::KeepHand { bottom: vec![] },
            ChoicePayload::SelectObjectsFromZone { candidates } => {
                let n = self
                    .take
                    .clamp(req.min.try_into().unwrap(), req.max.try_into().unwrap());
                ChoiceResponse::SubmitObjectSelection {
                    objects: candidates.iter().copied().take(n).collect(),
                }
            }
            ChoicePayload::ChooseTargets { slots, .. } => ChoiceResponse::SelectTargets {
                targets: slots
                    .iter()
                    .map(|slot| {
                        let mut chosen: Vec<_> = slot
                            .legal
                            .iter()
                            .copied()
                            .filter(|t| self.aim.contains(t))
                            .collect();
                        if chosen.is_empty() && slot.min > 0 {
                            chosen.extend(slot.legal.first().copied());
                        }
                        chosen
                    })
                    .collect(),
            },
            ChoicePayload::ChooseOptionOrValue { allowed, .. } => {
                ChoiceResponse::SubmitChoiceValue {
                    value: match allowed {
                        AllowedValues::Range => ChoiceValue::Number(self.number),
                        AllowedValues::Texts(list) => ChoiceValue::Text(
                            list.iter()
                                .find(|t| *t == "Swamp")
                                .unwrap_or(&list[0])
                                .clone(),
                        ),
                    },
                }
            }
            _ => [ChoiceResponse::Yes, ChoiceResponse::No]
                .into_iter()
                .find(|a| (*a == ChoiceResponse::Yes) == self.accept && req.validate(a).is_ok())
                .unwrap_or_else(|| req.default_on_timeout.clone()),
        }
    }

    fn respond(&mut self, req: &PendingChoiceRequest) {
        let response = self.answer(req);
        self.submit(req, response);
    }

    /// Answers every request until the first player has priority and the stack is empty.
    fn settle(&mut self) {
        for _ in 0..100 {
            let req = self.pending();
            let empty = self.view()["zones"]["stack"] == json!([]);
            if empty && matches!(req.payload, ChoicePayload::PriorityAction { .. }) {
                assert_eq!(req.chooser, ME);
                return;
            }
            self.respond(&req);
        }
        panic!("the stack never emptied");
    }

    fn arrange(&mut self, command: SandboxCommand) {
        let request = SandboxRequest {
            command,
            run_sba_and_triggers_after: false,
        };
        self.engine
            .execute_sandbox_command(self.session, &request)
            .unwrap();
    }

    fn spawn(&mut self, n: usize, zone: ZoneId, player: PlayerId) {
        self.arrange(SandboxCommand::SpawnCard {
            card_def_id: id(n),
            zone,
            position: Position::Top,
            owner: player,
            controller: player,
            face_down: false,
        });
    }

    /// The visible objects of card `n` in a zone (a JSON pointer below `zones`).
    fn objects(&self, n: usize, zone: &str) -> Vec<Value> {
        let view = self.view();
        let list = view["zones"].pointer(zone).and_then(Value::as_array);
        list.into_iter()
            .flatten()
            .filter(|o| o["cardDefId"] == json!(id(n)))
            .cloned()
            .collect()
    }

    fn count(&self, n: usize, zone: &str) -> usize {
        self.objects(n, zone).len()
    }

    fn hand(&self) -> i64 {
        self.view()["players"][0]["handCount"].as_i64().unwrap()
    }

    /// The action that casts a card `n` from `zone`, if it is offered now.
    fn offer(&self, n: usize, zone: &str) -> Option<ChoiceResponse> {
        let ids: Vec<_> = self.objects(n, zone).iter().map(handle).collect();
        let ChoicePayload::PriorityAction { actions, .. } = self.pending().payload else {
            panic!("no priority")
        };
        actions.into_iter().find(|a| {
            matches!(a, ChoiceResponse::InitiateCast { object, .. }
                | ChoiceResponse::PlayLand { object, .. } if ids.contains(object))
        })
    }

    /// Plays one card `n` from `zone` without resolving it.
    fn start(&mut self, n: usize, zone: &str) {
        let offer = self.offer(n, zone).expect("the card can be played");
        let req = self.pending();
        self.submit(&req, offer);
    }

    fn play(&mut self, n: usize, zone: &str) {
        self.start(n, zone);
        self.settle();
    }
}

fn handle(object: &Value) -> ObjectId {
    let text = object["objectId"].as_str().unwrap();
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    ObjectId::new(digits.parse().unwrap())
}

const HAND: &str = "/hands/PLAYER_1";
const YARD: &str = "/graveyards/PLAYER_1";
const FOE_YARD: &str = "/graveyards/PLAYER_2";
const FIELD_VIEW: &str = "/battlefield";
const EXILE: &str = "/exile";

/// REQ-ING-005. CR 121.2: the cards put away are counted, and the printed bonus is added.
#[test]
fn req_ing_005_hand_bottom_draws_that_many_and_more() {
    let text = "Put any number of cards from your hand on the bottom of your library, then draw \
                that many cards plus three.";
    for take in [0, 2] {
        let mut t = Table::new(&[("Sorcery", "{0}", text)]);
        let before = t.hand();
        t.take = take;
        t.play(0, HAND);
        assert_eq!(t.hand(), before - 1 + 3, "{take}");
    }
}

/// REQ-ING-005, REQ-DSL-014. The exiled hand is replaced card for card and stays playable.
#[test]
fn req_ing_005_exchanged_hand_is_playable_from_exile() {
    let text = "Exile all cards from your hand, then draw that many cards. Until the end of \
                your next turn, you may play cards exiled this way.";
    let mut t = Table::new(&[("Sorcery", "{0}", text)]);
    let before = t.hand();
    t.play(0, HAND);
    assert_eq!(t.hand(), before - 1);
    assert_eq!(i64::try_from(t.count(0, EXILE)).unwrap(), before - 1);
    assert!(t.offer(0, EXILE).is_some());
}

/// REQ-ING-005. A spell cast from its owner's hand draws nothing; from a graveyard it draws.
#[test]
fn req_ing_005_cast_origin_is_read_on_resolution() {
    let text = "If this spell wasn't cast from your hand, draw a card.\nFlashback {0}";
    let mut t = Table::new(&[("Sorcery", "{0}", text)]);
    let before = t.hand();
    t.play(0, HAND);
    assert_eq!(t.hand(), before - 1);
    t.play(0, YARD);
    assert_eq!(t.hand(), before);
}

/// REQ-ING-005. CR 107.3: two to the power of zero is one.
#[test]
fn req_ing_005_power_draw_starts_at_one_card() {
    let mut t = Table::new(&[("Sorcery", "{X}", "Target opponent draws 2ˣ cards.")]);
    let held = |t: &Table| t.view()["players"][1]["handCount"].as_i64().unwrap();
    let before = held(&t);
    t.aim = vec![ChoiceTarget::Player(FOE)];
    t.play(0, HAND);
    assert_eq!(held(&t), before + 1);
}

/// REQ-ING-005, REQ-DSL-014. CR 608.2c: "instead" keeps two cards, not one and two more.
#[test]
fn req_ing_005_graded_look_keeps_the_better_amount_only() {
    let text = "Look at the top four cards of your library. Put one of them into your hand and \
                the rest on the bottom of your library in any order. If you control a Bear, \
                instead put two of them into your hand and the rest on the bottom of your \
                library in any order.";
    for (bear, gained) in [(false, 1), (true, 2)] {
        let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR]);
        if bear {
            t.spawn(1, FIELD, ME);
        }
        let before = t.hand();
        t.play(0, HAND);
        assert_eq!(t.hand(), before - 1 + gained, "{bear}");
    }
}

/// REQ-ING-005, REQ-DSL-014. One card is kept, one is exiled and playable, one is put away.
#[test]
fn req_ing_005_three_ways_splits_the_cards_seen() {
    let text = "Look at the top three cards of your library. Put one of them into your hand, put \
                one of them on the bottom of your library, and exile one of them. You may play \
                the exiled card until end of turn.";
    let mut t = Table::new(&[("Sorcery", "{0}", text)]);
    let before = t.hand();
    t.play(0, HAND);
    assert_eq!(t.hand(), before);
    assert_eq!(t.count(0, EXILE), 1);
    assert!(t.offer(0, EXILE).is_some());
}

/// REQ-ING-005. CR 107.14, 608.2d: the energy paid is spent and bounds what is destroyed.
#[test]
fn req_ing_005_energy_paid_measures_the_sweep() {
    let text = "You get {E}{E}{E}, then you may pay any amount of {E}. Destroy each creature \
                with mana value less than or equal to the amount of {E} paid this way.";
    for (paid, left) in [(0, 1), (1, 0)] {
        let mut t = Table::new(&[
            ("Sorcery", "{0}", text),
            BEAR,
            ("Creature — Bear", "{3}", ""),
        ]);
        t.spawn(1, FIELD, FOE);
        t.spawn(2, FIELD, FOE);
        t.number = paid;
        t.play(0, HAND);
        assert_eq!(t.count(1, FIELD_VIEW), left, "{paid}");
        assert_eq!(t.count(2, FIELD_VIEW), 1, "{paid}");
        let energy = t.view()["players"][0]["counters"]["energy"].as_i64();
        assert_eq!(energy, Some(3 - paid));
    }
}

/// REQ-ING-005. The caster and their permanents are not in the opposing group.
#[test]
fn req_ing_005_burn_reaches_the_opposition_only() {
    let text = "~ deals 2 damage to each opponent and each creature they control.";
    let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR]);
    t.spawn(1, FIELD, ME);
    t.spawn(1, FIELD, FOE);
    let life = |t: &Table| {
        let view = t.view();
        [0, 1].map(|p| view["players"][p]["life"].as_i64().unwrap())
    };
    let [mine, theirs] = life(&t);
    t.play(0, HAND);
    assert_eq!(life(&t), [mine, theirs - 2]);
    assert_eq!(t.count(1, FIELD_VIEW), 1);
    assert_eq!(t.count(1, FOE_YARD), 1);
}

/// REQ-ING-005. CR 113.9, 115.5: the spell arm of the mixed target counters a spell.
#[test]
fn req_ing_005_mixed_counter_stops_a_named_spell() {
    let mut t = Table::new(&[
        ("Sorcery", "{0}", "You gain 5 life."),
        (
            "Instant",
            "{0}",
            "Counter target creature spell, sorcery spell, or triggered ability.",
        ),
    ]);
    t.spawn(1, ZoneId::Hand(ME), ME);
    let life = t.view()["players"][0]["life"].clone();
    t.start(0, HAND);
    while t.offer_on_stack(1).is_none() {
        let req = t.pending();
        t.respond(&req);
    }
    t.play(1, HAND);
    assert_eq!(t.view()["players"][0]["life"], life);
    assert_eq!(t.count(0, YARD), 1);
}

impl Table {
    /// The offer of a card in hand once the current proposal is finished.
    fn offer_on_stack(&self, n: usize) -> Option<ChoiceResponse> {
        matches!(self.pending().payload, ChoicePayload::PriorityAction { .. })
            .then(|| self.offer(n, HAND))
            .flatten()
    }
}

/// REQ-ING-005. The second card must fit into what the first one left of the limit.
#[test]
fn req_ing_005_total_return_respects_the_shared_limit() {
    let text = "Return up to two creature cards with total mana value 4 or less from your \
                graveyard to the battlefield.";
    for (second, returned) in [("{3}", 2), ("{4}", 1)] {
        let mut t = Table::new(&[
            ("Sorcery", "{0}", text),
            BEAR,
            ("Creature — Bear", second, ""),
        ]);
        t.spawn(1, ZoneId::Graveyard(ME), ME);
        t.spawn(2, ZoneId::Graveyard(ME), ME);
        t.take = 1;
        t.play(0, HAND);
        let back = t.count(1, FIELD_VIEW) + t.count(2, FIELD_VIEW);
        assert_eq!(back, returned, "{second}");
    }
}

/// REQ-ING-005, REQ-DSL-013. CR 121.2: the addition applies to the whole instruction.
#[test]
fn req_dsl_013_whole_draw_adds_to_one_instruction() {
    let more = "As long as you have seven or fewer cards in hand, if you would draw one or more \
                cards, you draw that many cards plus one instead.";
    for (held, gained) in [(false, 2), (true, 3)] {
        let mut t = Table::new(&[
            ("Sorcery", "{0}", "Draw two cards."),
            ("Artifact", "{0}", more),
        ]);
        if held {
            t.spawn(1, FIELD, ME);
        }
        let before = t.hand();
        t.play(0, HAND);
        assert_eq!(t.hand(), before - 1 + gained, "{held}");
    }
}

/// REQ-ING-005, REQ-DSL-013. The colors are checked as the permanent would leave.
#[test]
fn req_dsl_013_color_exile_replaces_the_graveyard() {
    let text = "If a white permanent, spell, or card not on the battlefield would be put into a \
                graveyard, exile it instead.";
    let mut t = Table::new(&[
        ("Sorcery", "{0}", "Destroy all creatures."),
        ("Artifact", "{0}", text),
        ("Creature — Bear", "{W}", ""),
        ("Creature — Bear", "{R}", ""),
    ]);
    t.spawn(1, FIELD, ME);
    t.spawn(2, FIELD, FOE);
    t.spawn(3, FIELD, FOE);
    t.play(0, HAND);
    assert_eq!(t.count(2, EXILE), 1);
    assert_eq!(t.count(3, FOE_YARD), 1);
    assert_eq!(t.count(0, YARD), 1);
}

/// REQ-ING-005. The abilities are gone before "destroy" is carried out.
#[test]
fn req_ing_005_strip_destroy_beats_indestructible() {
    let text = "Each creature with power 2 or less loses all abilities until end of turn. \
                Destroy those creatures.";
    let mut t = Table::new(&[
        ("Sorcery", "{0}", text),
        ("Creature — Bear", "{1}", "Indestructible"),
    ]);
    t.spawn(1, FIELD, FOE);
    t.play(0, HAND);
    assert_eq!(t.count(1, FOE_YARD), 1);
}

/// REQ-ING-005. CR 608.2c: only the limit in force is tested.
#[test]
fn req_ing_005_tiered_removal_uses_one_limit() {
    let text = "Destroy target artifact if it has mana value 1 or less.\nDestroy that artifact \
                if it has mana value 3 or less instead if you control a Bear.";
    for (bear, left) in [(false, 1), (true, 0)] {
        let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR, ("Artifact", "{3}", "")]);
        if bear {
            t.spawn(1, FIELD, ME);
        }
        t.spawn(2, FIELD, FOE);
        t.play(0, HAND);
        assert_eq!(t.count(2, FIELD_VIEW), left, "{bear}");
    }
}

/// REQ-ING-005. The larger damage replaces the smaller, and the rider comes with it.
#[test]
fn req_ing_005_rescaled_damage_is_dealt_once() {
    let text = "~ deals 1 damage to target creature. If you control an artifact, instead ~ deals \
                2 damage to that creature and you gain 3 life.";
    for (artifact, left, gain) in [(false, 1, 0), (true, 0, 3)] {
        let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR, ("Artifact", "{3}", "")]);
        if artifact {
            t.spawn(2, FIELD, ME);
        }
        t.spawn(1, FIELD, FOE);
        let life = t.view()["players"][0]["life"].as_i64().unwrap();
        t.play(0, HAND);
        assert_eq!(t.count(1, FIELD_VIEW), left, "{artifact}");
        assert_eq!(t.view()["players"][0]["life"], json!(life + gain));
    }
}

/// REQ-ING-005. The second paragraph is about the first one's target.
#[test]
fn req_ing_005_second_paragraph_keeps_the_target() {
    let text = "Target creature gets +1/+4 until end of turn.\nIf you control an artifact, that \
                creature gains flying until end of turn.";
    let mut t = Table::new(&[("Instant", "{0}", text), BEAR, ("Artifact", "{3}", "")]);
    t.spawn(1, FIELD, ME);
    t.spawn(2, FIELD, ME);
    t.play(0, HAND);
    let bear = &t.objects(1, FIELD_VIEW)[0]["evaluatedCharacteristics"];
    assert_eq!(bear["power"], 3);
    let abilities = bear["abilities"].as_array().unwrap();
    assert!(abilities.iter().any(|a| a["keyword"] == "FLYING"));
}

/// REQ-ING-005, REQ-DSL-014. Every copy found is exiled, and only those from the hand are
/// replaced for their owner.
#[test]
fn req_ing_005_name_searches_empty_three_zones() {
    let purge = "Exile a card from an opponent's graveyard. Then search its owner's graveyard, \
                 hand, and library for any number of cards with that name and exile them. That \
                 player shuffles, then draws a card for each card exiled from their hand this \
                 way.";
    let search = "Choose target card in a graveyard other than a basic land card. Search its \
                  owner's graveyard, hand, and library for any number of cards with that \
                  name and exile them. Then that player shuffles.";
    for (text, drawn) in [(purge, 1), (search, 0)] {
        let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR]);
        for zone in [
            ZoneId::Graveyard(FOE),
            ZoneId::Hand(FOE),
            ZoneId::Library(FOE),
        ] {
            t.spawn(1, zone, FOE);
        }
        let held = |t: &Table| t.view()["players"][1]["handCount"].as_i64().unwrap();
        let before = held(&t);
        t.take = usize::MAX;
        t.play(0, HAND);
        assert_eq!(t.count(1, EXILE), 3, "{text}");
        assert_eq!(held(&t), before - 1 + drawn, "{text}");
    }
}

/// REQ-ING-005. The opponent gives up one permanent and their whole graveyard.
#[test]
fn req_ing_005_field_and_yard_leave_together() {
    let text = "Target opponent exiles an artifact they control and their graveyard.";
    let mut t = Table::new(&[("Sorcery", "{0}", text), ("Artifact", "{3}", "")]);
    t.spawn(1, FIELD, ME);
    t.spawn(1, FIELD, FOE);
    t.spawn(1, FIELD, FOE);
    t.spawn(1, ZoneId::Graveyard(FOE), FOE);
    t.spawn(1, ZoneId::Graveyard(ME), ME);
    t.play(0, HAND);
    assert_eq!(t.count(1, EXILE), 2);
    assert_eq!(t.count(1, FIELD_VIEW), 2);
    assert_eq!(t.count(1, FOE_YARD), 0);
    assert_eq!(t.count(1, YARD), 1);
}

/// REQ-ING-005. As many lands are found as were sacrificed, and they enter tapped.
#[test]
fn req_ing_005_land_exchange_counts_the_sacrifice() {
    let text = "Sacrifice any number of lands. Search your library for up to that many land \
                cards, put those cards onto the battlefield tapped, then shuffle.";
    let mut t = Table::new(&[("Sorcery", "{0}", text), ("Land", "", "")]);
    for _ in 0..3 {
        t.spawn(1, FIELD, ME);
        t.spawn(1, ZoneId::Library(ME), ME);
    }
    t.take = 2;
    t.play(0, HAND);
    assert_eq!(t.count(1, YARD), 2);
    let lands = t.objects(1, FIELD_VIEW);
    assert_eq!(lands.len(), 3);
    let tapped = lands.iter().filter(|o| o["status"]["tapped"] == true);
    assert_eq!(tapped.count(), 2);
}

/// REQ-ING-005. Each player loses their own colored permanents; colorless ones stay.
#[test]
fn req_ing_005_colored_permanents_are_sacrificed() {
    let text = "Each player sacrifices all colored permanents they control.";
    let mut t = Table::new(&[
        ("Sorcery", "{0}", text),
        ("Creature — Bear", "{W}", ""),
        ("Artifact", "{3}", ""),
    ]);
    for player in [ME, FOE] {
        t.spawn(1, FIELD, player);
        t.spawn(2, FIELD, player);
    }
    t.play(0, HAND);
    assert_eq!((t.count(1, YARD), t.count(1, FOE_YARD)), (1, 1));
    assert_eq!(t.count(2, FIELD_VIEW), 2);
}

/// REQ-ING-005. The chosen creature is spared; with no target every creature goes.
#[test]
fn req_ing_005_spared_creature_stays() {
    let text = "Choose up to one target creature, then airbend each other creature.";
    for (spare, exiled) in [(true, 2), (false, 3)] {
        let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR]);
        t.spawn(1, FIELD, ME);
        t.spawn(1, FIELD, FOE);
        t.spawn(1, FIELD, FOE);
        if spare {
            t.aim = vec![ChoiceTarget::Object(handle(&t.objects(1, FIELD_VIEW)[0]))];
        }
        t.play(0, HAND);
        assert_eq!(t.count(1, EXILE), exiled, "{spare}");
    }
}

/// REQ-ING-005, REQ-DSL-013. CR 601.2f: the price counts the caster's own spells.
#[test]
fn req_dsl_013_each_earlier_spell_raises_the_price() {
    let text = "Each spell a player casts costs {2} more to cast for each other spell that player \
                has cast this turn.";
    for priced in [true, false] {
        let mut t = Table::new(&[
            ("Sorcery", "{0}", "You gain 1 life."),
            ("Artifact", "{0}", text),
        ]);
        if priced {
            t.spawn(1, FIELD, ME);
        }
        t.play(0, HAND);
        assert_eq!(t.offer(0, HAND).is_none(), priced);
    }
}

/// REQ-ING-005, REQ-DSL-013. CR 601.2f: the floor holds only while its source is untapped.
#[test]
fn req_dsl_013_price_floor_needs_an_untapped_source() {
    let text = "As long as ~ is untapped, each spell that would cost less than three mana to \
                cast costs three mana to cast.";
    let mut t = Table::new(&[
        ("Sorcery", "{0}", "You gain 1 life."),
        ("Artifact", "{0}", text),
    ]);
    t.spawn(1, FIELD, FOE);
    assert!(t.offer(0, HAND).is_none());
    let object = handle(&t.objects(1, FIELD_VIEW)[0]);
    t.arrange(SandboxCommand::MutatePermanent {
        object,
        mutations: vec![PermanentMutation::SetTapped(true)],
    });
    assert!(t.offer(0, HAND).is_some());
}

/// REQ-ING-005, REQ-DSL-013. CR 307.5: an opponent's instants wait for their own main phase,
/// and spells outside their controller's turn cost more.
#[test]
fn req_dsl_013_opponents_cannot_respond_freely() {
    for (text, bound) in [
        (
            "Your opponents can cast spells only any time they could cast a sorcery.",
            true,
        ),
        (
            "Each spell costs {1} more to cast except during its controller's turn.",
            true,
        ),
        ("Creatures you control get +1/+4.", false),
    ] {
        let mut t = Table::new(&[
            ("Instant", "{0}", "You gain 1 life."),
            ("Artifact", "{0}", text),
        ]);
        t.spawn(1, FIELD, ME);
        assert!(t.offer(0, HAND).is_some(), "{text}");
        let req = t.pending();
        t.submit(&req, ChoiceResponse::PassPriority);
        let req = t.pending();
        assert_eq!(req.chooser, FOE);
        let ChoicePayload::PriorityAction { actions, .. } = req.payload else {
            panic!("no priority")
        };
        let offered = actions
            .iter()
            .any(|a| matches!(a, ChoiceResponse::InitiateCast { .. }));
        assert_eq!(offered, !bound, "{text}");
    }
}

/// REQ-ING-005. The first turn is one of the first three.
#[test]
fn req_ing_005_early_entry_is_untapped_on_turn_one() {
    let text = "~ enters tapped unless it's your first, second, or third turn of the game.";
    let mut t = Table::new(&[("Land", "", text)]);
    t.play(0, HAND);
    assert_eq!(t.objects(0, FIELD_VIEW)[0]["status"]["tapped"], false);
}

/// REQ-ING-005, REQ-ING-010a. CR 305.6, 614.12: the chosen type is set, and the life is offered.
#[test]
fn req_ing_010a_land_type_entry_sets_the_chosen_type() {
    let text = "As ~ enters, choose a basic land type. Then you may pay 4 life. If you don't, it \
                enters tapped.\n~ is the chosen type.";
    for pay in [true, false] {
        let mut t = Table::new(&[("Land", "", text)]);
        let life = t.view()["players"][0]["life"].as_i64().unwrap();
        t.accept = pay;
        t.play(0, HAND);
        let land = &t.objects(0, FIELD_VIEW)[0];
        assert_eq!(
            land["evaluatedCharacteristics"]["subtypes"],
            json!(["Swamp"])
        );
        assert_eq!(land["status"]["tapped"], !pay);
        let now = t.view()["players"][0]["life"].as_i64().unwrap();
        assert_eq!(life - now, if pay { 4 } else { 0 });
    }
}

/// REQ-ING-005, REQ-DSL-013. Only the named kinds of spells cast this turn are counted.
#[test]
fn req_dsl_013_entry_counters_count_the_named_spells() {
    let text = "~ enters with an additional +1/+1 counter on it for each instant spell you've \
                cast this turn.";
    let mut t = Table::new(&[
        ("Instant", "{0}", "You gain 1 life."),
        ("Creature — Bear", "{0}", text),
        ("Sorcery", "{0}", "You gain 1 life."),
    ]);
    t.spawn(1, ZoneId::Hand(ME), ME);
    t.spawn(2, ZoneId::Hand(ME), ME);
    t.play(0, HAND);
    t.play(0, HAND);
    t.play(2, HAND);
    t.play(1, HAND);
    let bear = &t.objects(1, FIELD_VIEW)[0];
    assert_eq!(bear["counters"]["+1/+1"], 2);
}

/// REQ-ING-005, REQ-ING-010a. CR 603.12, 707.9b: the copy keeps its own name and size, and the
/// copied card is exiled afterwards.
#[test]
fn req_ing_010a_named_copy_exiles_what_it_copied() {
    let text = "You may have Beta Sample enter as a copy of any artifact card in a graveyard, \
                except its name is Beta Sample and it's a 1/5 Bear in addition to its other \
                types. When you do, exile that card.";
    let mut t = Table::new(&[
        ("Sorcery", "{0}", "You gain 1 life."),
        ("Creature", "{0}", text),
        ("Artifact Creature — Elf", "{3}", "Flying"),
    ]);
    t.spawn(1, ZoneId::Hand(ME), ME);
    t.spawn(2, ZoneId::Graveyard(FOE), FOE);
    t.take = 1;
    t.accept = true;
    t.play(1, HAND);
    assert_eq!(t.count(2, EXILE), 1);
    let copy = &t.objects(1, FIELD_VIEW)[0]["evaluatedCharacteristics"];
    assert_eq!(copy["name"], "Beta Sample");
    assert_eq!((&copy["power"], &copy["toughness"]), (&json!(1), &json!(5)));
    let subtypes = copy["subtypes"].as_array().unwrap();
    assert!(subtypes.contains(&json!("Elf")) && subtypes.contains(&json!("Bear")));
}

/// REQ-ING-005, R11. The linked payment decides, not the mere presence of the cost.
#[test]
fn req_ing_005_printed_cost_is_linked_to_its_payment() {
    let text = "As an additional cost to cast this spell, you may pay 2 life.\nYou gain 5 life. \
                If this spell's additional cost was paid, draw a card.";
    let mut t = Table::new(&[("Sorcery", "{0}", text)]);
    for (paid, gain, drawn) in [(false, 5, 0), (true, 3, 1)] {
        let (hand, life) = (t.hand(), t.view()["players"][0]["life"].as_i64().unwrap());
        t.start(0, HAND);
        for _ in 0..20 {
            let req = t.pending();
            if let ChoicePayload::ChooseCostsAndX { .. } = &req.payload {
                let ChoiceResponse::ConfigureCosts {
                    alternative,
                    x,
                    symbol_options,
                    harmonize,
                    ..
                } = req.default_on_timeout.clone()
                else {
                    panic!("{:?}", req.default_on_timeout)
                };
                let response = ChoiceResponse::ConfigureCosts {
                    alternative,
                    additional: if paid { vec![0] } else { vec![] },
                    x,
                    symbol_options,
                    harmonize,
                };
                t.submit(&req, response);
                break;
            }
            t.respond(&req);
        }
        t.settle();
        assert_eq!(t.hand(), hand - 1 + drawn, "{paid}");
        assert_eq!(t.view()["players"][0]["life"], json!(life + gain));
    }
}
