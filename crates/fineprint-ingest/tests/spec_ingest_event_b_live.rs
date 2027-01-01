// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! REQ-ING-005, REQ-ING-008, REQ-ING-010a, REQ-DSL-013, REQ-DSL-014, R11: the shapes of
//! compound.pest and of the trigger subjects, from invented rules text through registration to
//! their effect in a match. Every card costs {0} or is arranged.

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_core::{
    api::{IRulesEngine, MatchConfig, MatchSessionId, PlayerAction, RulesEngine},
    choice::{
        AllowedValues, ChoicePayload, ChoiceResponse, ChoiceTarget, ChoiceValue,
        PendingChoiceRequest,
    },
    format::{DeckEntry, DeckSubmission, preset},
    sandbox::{SandboxCommand, SandboxRequest},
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
/// A vanilla 2/2.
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
        format.format_id = "test.compound".into();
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
            ChoicePayload::PayManaAndCosts { .. } if self.accept => ChoiceResponse::PayCosts {
                auto_pay: true,
                methods: vec![],
                mana_abilities: vec![],
            },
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

    /// The activation of an ability of the first permanent `n`, if it is offered now.
    fn ability(&self, n: usize) -> Option<ChoiceResponse> {
        let ids: Vec<_> = self.objects(n, FIELD_VIEW).iter().map(handle).collect();
        let ChoicePayload::PriorityAction { actions, .. } = self.pending().payload else {
            panic!("no priority")
        };
        actions
            .into_iter()
            .find(|a| matches!(a, ChoiceResponse::Activate { object, .. } if ids.contains(object)))
    }

    fn activate(&mut self, n: usize) {
        let offer = self.ability(n).expect("the ability can be activated");
        let req = self.pending();
        self.submit(&req, offer);
        self.settle();
    }

    fn life(&self, player: usize) -> i64 {
        self.view()["players"][player]["life"].as_i64().unwrap()
    }

    fn library(&self, player: usize) -> i64 {
        let view = self.view();
        view["players"][player]["libraryCount"].as_i64().unwrap()
    }

    /// Everything on the battlefield, tokens included.
    fn field(&self) -> Vec<Value> {
        self.view()["zones"]["battlefield"]
            .as_array()
            .unwrap()
            .clone()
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
const FIELD_VIEW: &str = "/battlefield";
const EXILE: &str = "/exile";

/// REQ-ING-005. CR 603.4, 707.10: only another spell counts, and the copy becomes a token.
#[test]
fn req_ing_005_second_spell_copies_itself() {
    let text = "When you cast this spell, if you've cast another spell this turn, copy it.";
    let mut t = Table::new(&[("Creature — Bear", "{0}", text)]);
    t.play(0, HAND);
    assert_eq!(t.field().len(), 1);
    t.play(0, HAND);
    assert_eq!(t.field().len(), 3);
}

/// REQ-ING-005. CR 109.2: a creature spell is not a creature you control unless the text names it.
#[test]
fn req_ing_005_targeted_spell_counts_only_when_named() {
    for (subject, gain) in [
        ("a creature you control", 0),
        ("a creature you control or a creature spell you control", 1),
    ] {
        let text = format!(
            "Whenever {subject} becomes the target of a spell or ability you control, you gain 1 life."
        );
        let mut t = Table::new(&[
            ("Instant", "{0}", "Counter target creature spell."),
            ("Creature — Bear", "{0}", ""),
            ("Enchantment", "{0}", &text),
        ]);
        t.spawn(1, ZoneId::Hand(ME), ME);
        t.spawn(2, FIELD, ME);
        let life = t.life(0);
        t.start(1, HAND);
        for _ in 0..20 {
            let req = t.pending();
            if matches!(req.payload, ChoicePayload::PriorityAction { .. }) {
                break;
            }
            t.respond(&req);
        }
        t.play(0, HAND);
        assert_eq!(t.count(1, YARD), 1, "{subject}");
        assert_eq!(t.life(0), life + gain, "{subject}");
    }
}

/// REQ-ING-005. CR 603.2c: the group of opponents that is dealt damage is one occurrence.
#[test]
fn req_ing_005_grouped_damage_triggers_once() {
    let text = "Whenever one or more opponents are dealt noncombat damage, you gain 1 life.";
    let mut t = Table::new(&[
        ("Sorcery", "{0}", "~ deals 2 damage to each opponent."),
        ("Enchantment", "{0}", text),
    ]);
    t.spawn(1, FIELD, ME);
    let before = (t.life(0), t.life(1));
    t.play(0, HAND);
    assert_eq!((t.life(0), t.life(1)), (before.0 + 1, before.1 - 2));
}

/// REQ-ING-005. CR 603.4: a spell with mana value 0 is not underpaid, a free recast is.
#[test]
fn req_ing_005_underpaid_spells_trigger() {
    let text = "Whenever a player casts a spell, if the amount of mana spent to cast it was less \
                than its mana value, you gain 1 life.";
    let mut t = Table::new(&[
        ("Sorcery", "{0}", "You lose 3 life."),
        ("Sorcery", "{3}", "You lose 3 life.\nFlashback {0}"),
        ("Enchantment", "{0}", text),
    ]);
    t.spawn(1, ZoneId::Graveyard(ME), ME);
    t.spawn(2, FIELD, ME);
    let life = t.life(0);
    t.play(0, HAND);
    assert_eq!(t.life(0), life - 3);
    t.play(1, YARD);
    assert_eq!(t.life(0), life - 3 - 3 + 1);
}

/// REQ-ING-005, REQ-DSL-014. CR 607.2d: the trigger stores the name, and the static ability of
/// the same object reads it only from then on.
#[test]
fn req_ing_005_entry_trigger_stores_the_name() {
    let text = "When ~ enters, choose a land card name.\nLands with the chosen name have \
                \"{T}: Add {R}.\"";
    let mut t = Table::new(&[("Land", "", text)]);
    t.start(0, HAND);
    assert_ne!(t.view()["zones"]["stack"], json!([]));
    assert!(t.ability(0).is_none());
    t.settle();
    assert_eq!(
        t.objects(0, FIELD_VIEW)[0]["memory"]
            .to_string()
            .matches(NAMES[0])
            .count(),
        1
    );
    assert!(t.ability(0).is_some());
}

/// REQ-ING-005, REQ-DSL-014. CR 702.186b, 701.64a: the ability is there once harnessed.
#[test]
fn req_ing_005_harnessed_permanent_has_its_ability() {
    let text = "{T}: Harness ~.\n∞ — Whenever you draw a card, you gain 1 life.";
    let mut t = Table::new(&[
        ("Sorcery", "{0}", "Draw a card."),
        ("Artifact", "{0}", text),
    ]);
    t.spawn(1, FIELD, ME);
    let life = t.life(0);
    t.play(0, HAND);
    assert_eq!(t.life(0), life);
    t.activate(1);
    t.play(0, HAND);
    assert_eq!(t.life(0), life + 1);
}

/// REQ-ING-005. CR 106.6: the mana needs both qualities, colorless and the printed subtype.
#[test]
fn req_ing_005_mana_for_colorless_bears_only() {
    let text = "{T}: Add {C}{C}. Spend this mana only to cast colorless Bear spells or activate \
                abilities of colorless Bears.";
    let mut t = Table::new(&[
        ("Land", "", text),
        ("Artifact Creature — Bear", "{2}", ""),
        ("Artifact Creature — Elf", "{2}", ""),
        ("Creature — Bear", "{2/G}", ""),
    ]);
    for n in 1..4 {
        t.spawn(n, ZoneId::Hand(ME), ME);
    }
    t.play(0, HAND);
    t.activate(0);
    assert!(t.offer(1, HAND).is_some());
    assert!(t.offer(2, HAND).is_none());
    assert!(t.offer(3, HAND).is_none());
}

/// REQ-ING-005. CR 603.12a, 107.3: the cards really discarded bound the targets.
#[test]
fn req_ing_005_discarded_cards_bound_the_reflexive_targets() {
    let text = "Draw two cards, then discard two cards. When you discard one or more nonland \
                cards this way, tap up to that many target creatures and put a stun counter on \
                each of them.";
    let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR]);
    for _ in 0..3 {
        t.spawn(1, FIELD, FOE);
    }
    let bears = t.objects(1, FIELD_VIEW);
    t.aim = bears[..2]
        .iter()
        .map(|o| ChoiceTarget::Object(handle(o)))
        .collect();
    t.play(0, HAND);
    let stunned = t.objects(1, FIELD_VIEW);
    let stunned = stunned
        .iter()
        .filter(|o| o["counters"]["stun"] == 1)
        .count();
    assert_eq!(stunned, 2);
}

/// REQ-ING-005, REQ-DSL-014. The form takes its size from the mana value.
#[test]
fn req_ing_005_mirrored_form_uses_the_mana_value() {
    let text = "Until your next turn, up to one target noncreature artifact becomes an artifact \
                creature with power and toughness each equal to its mana value.";
    let mut t = Table::new(&[("Sorcery", "{0}", text), ("Artifact", "{5}", "")]);
    t.spawn(1, FIELD, ME);
    t.aim = vec![ChoiceTarget::Object(handle(&t.objects(1, FIELD_VIEW)[0]))];
    t.play(0, HAND);
    let form = &t.objects(1, FIELD_VIEW)[0]["evaluatedCharacteristics"];
    assert_eq!((&form["power"], &form["toughness"]), (&json!(5), &json!(5)));
}

/// REQ-ING-005. The process repeats while a card is put, and ends when none is.
#[test]
fn req_ing_005_entry_process_repeats_until_declined() {
    let text = "You may put a creature card from your hand onto the battlefield tapped. If you \
                do, draw a card and repeat this process.";
    for (take, put) in [(0, 0), (1, 3)] {
        let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR]);
        for _ in 0..3 {
            t.spawn(1, ZoneId::Hand(ME), ME);
        }
        let before = t.hand();
        t.take = take;
        t.accept = take > 0;
        t.play(0, HAND);
        assert_eq!(t.count(1, FIELD_VIEW), put, "{take}");
        assert_eq!(t.hand(), before - 1, "{take}");
    }
}

/// REQ-ING-005. Each library keeps its own bottom cards.
#[test]
fn req_ing_005_all_but_the_bottom_cards_are_exiled() {
    let text = "Each player exiles all but the bottom five cards of their library face down.";
    let mut t = Table::new(&[("Sorcery", "{0}", text)]);
    let seen = t.library(0) + t.library(1);
    t.play(0, HAND);
    assert_eq!((t.library(0), t.library(1)), (5, 5));
    let exiled = t.view()["zones"]["exile"].as_array().unwrap().len();
    assert_eq!(i64::try_from(exiled).unwrap(), seen - 10);
}

/// REQ-ING-005. The half is rounded as printed.
#[test]
fn req_ing_005_half_the_library_is_rounded_as_printed() {
    for (word, extra) in [("up", 1), ("down", 0)] {
        let text = format!(
            "Draw cards equal to half the number of cards in your library, rounded {word}."
        );
        let mut t = Table::new(&[("Sorcery", "{0}", &text), BEAR]);
        if t.library(0) % 2 == 0 {
            t.spawn(1, ZoneId::Library(ME), ME);
        }
        let (hand, library) = (t.hand(), t.library(0));
        t.play(0, HAND);
        assert_eq!(t.hand(), hand - 1 + library / 2 + extra, "{word}");
    }
}

/// REQ-ING-005, REQ-DSL-014. CR 607.2a: only the cards that this object exiled come back, and
/// each of them makes one token.
#[test]
fn req_ing_005_linked_cards_return_to_the_graveyard() {
    let text = "When ~ enters, exile target creature card from a graveyard.\n{T}: Put each card \
                exiled with ~ into its owner's graveyard, then create a 1/1 green Bear creature \
                token for each card put into a graveyard this way.";
    let mut t = Table::new(&[("Artifact", "{0}", text), BEAR]);
    t.spawn(1, ZoneId::Graveyard(ME), ME);
    t.spawn(1, ZoneId::Exile, ME);
    t.play(0, HAND);
    assert_eq!((t.count(1, YARD), t.count(1, EXILE)), (0, 2));
    t.activate(0);
    assert_eq!((t.count(1, YARD), t.count(1, EXILE)), (1, 1));
    assert_eq!(t.field().len(), 2);
}

/// REQ-ING-005. CR 603.7: the delayed trigger waits for the combat of this turn.
#[test]
fn req_ing_005_control_changes_at_the_next_combat() {
    let text = "~ deals 1 damage to target creature an opponent controls. At the beginning of \
                the next combat this turn, gain control of that creature until end of turn. \
                Untap it. It gains haste until end of turn.";
    let mut t = Table::new(&[("Sorcery", "{0}", text), BEAR]);
    t.spawn(1, FIELD, FOE);
    t.play(0, HAND);
    let controller = |t: &Table| t.objects(1, FIELD_VIEW)[0]["controllerId"].clone();
    assert_eq!(controller(&t), "PLAYER_2");
    for _ in 0..30 {
        let req = t.pending();
        t.respond(&req);
        if controller(&t) == "PLAYER_1" {
            assert_eq!(t.view()["turnInfo"]["phase"], "COMBAT");
            return;
        }
    }
    panic!("the creature never changed sides");
}

/// REQ-ING-005. CR 603.12a, 107.14: the counters and the new type come with the payment only.
#[test]
fn req_ing_005_paid_counters_change_the_type() {
    let text = "When ~ enters, you may pay {E}{E}. When you do, put a +1/+1 counter and two stun \
                counters on target creature. It becomes a Goblin in addition to its other types.";
    for paid in [false, true] {
        let mut t = Table::new(&[
            ("Sorcery", "{0}", "You get {E}{E}."),
            BEAR,
            ("Enchantment", "{0}", text),
        ]);
        t.spawn(1, FIELD, ME);
        t.spawn(2, ZoneId::Hand(ME), ME);
        t.play(0, HAND);
        t.accept = paid;
        t.play(2, HAND);
        let bear = &t.objects(1, FIELD_VIEW)[0];
        let kinds = bear["evaluatedCharacteristics"]["subtypes"].to_string();
        assert_eq!(kinds.contains("Goblin"), paid);
        assert_eq!(bear["counters"]["stun"] == 2, paid);
        assert_eq!(bear["counters"]["+1/+1"] == 1, paid);
    }
}
