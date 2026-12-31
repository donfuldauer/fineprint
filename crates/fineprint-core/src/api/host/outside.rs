// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Cards that a player owns outside the game (CR 400.11, 400.11a): the sideboard, a chosen
//! companion, and what came back out of the game (REQ-ZONE-001, REQ-DSL-015).
//!
//! The sideboard is kept as definition ids, not as cards: the public sequence of card ids would
//! otherwise tell its size (REQ-CORE-004). A card gets an id when it is brought into the game. The
//! owner chooses from texts `"2. Name [cardDefId]"` in a request that nobody else can read.
use super::*;
use crate::choice::{
    AllowedValues, ChoiceOptions, ChoicePayload, ChoiceReason, ChoiceValue, PendingChoiceRequest,
    ValidatorContract, ValidatorRule,
};
use crate::effects::{EffectHost, ExpiryHook, PlayPermission};
use crate::interp::{self, EvalContext, InterpEnv, Referent};
use crate::zones::{OutsidePool, Position};
use fineprint_dsl::ability::{RuleKind, RuleModification};
use fineprint_dsl::effect::{DurationAST, Instruction};
use fineprint_dsl::expr::{ValueExpressionAST, Zone};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// The `alsoAs` of a permission that is about a card outside the game. Its object is a handle
/// that names no card.
const OUTSIDE: &str = "OUTSIDE_GAME";
/// The special action that uses such a permission.
pub(super) const PLAY_KIND: &str = "PLAY_FROM_OUTSIDE";
/// The action of a permission of a permanent for one such card on each of its controller's turns.
const PLAY_OUTSIDE: &str = "PLAY_OUTSIDE";
/// The variable that names a card brought into the game to be cast.
const BROUGHT: &str = "$outside";

fn invalid() -> Interrupt {
    broken("invalid parameter of an effect about cards outside the game")
}

/// Whether `rule` lets its players play cards from outside the game.
pub(super) fn plays_outside(rule: &RuleModification) -> bool {
    rule.kind == RuleKind::PlayPermission
        && (rule.params.get("action")).is_some_and(|v| v == PLAY_OUTSIDE)
}

/// REQ-ING-008. What keeps such a permission from being carried out.
pub(super) fn outside_fault(rule: &RuleModification) -> Option<String> {
    let me = json!({"ref":"CONTROLLER"});
    let sound = || {
        rule.cost.is_none()
            && rule.params.len() == 4
            && rule.params.get("players") == Some(&me)
            && rule.params.get("onceOnYourTurn") == Some(&Value::Bool(true))
            && (rule.params.get("objects").and_then(Value::as_object))
                .is_some_and(|o| !o.contains_key("zones") && !o.contains_key("ref"))
    };
    (plays_outside(rule) && !sound()).then(|| {
        "PLAY_PERMISSION PLAY_OUTSIDE: the players CONTROLLER, onceOnYourTurn true and objects \
         without zones, and nothing else"
            .into()
    })
}

/// Where a chosen card goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Goal {
    #[default]
    Hand,
    LibraryTop,
    LibraryShuffled,
}

/// The parameters of `native.outside.take`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct Take {
    /// Predicates that a card must match, as in a selector without zones.
    filter: Option<Map<String, Value>>,
    /// The most cards, one if omitted.
    count: Option<ValueExpressionAST>,
    /// Exactly `count` cards or none.
    exactly: bool,
    /// The player can't decline while a card is available.
    mandatory: bool,
    to: Goal,
    /// Show the chosen cards to every player.
    reveal: bool,
    /// The player's cards in these zones can be chosen too: `EXILE` (face-up ones), `GRAVEYARD`,
    /// and `LIBRARY`, which the player searches and then shuffles.
    also: Vec<Zone>,
    /// The cards must have different names.
    different_names: bool,
    /// An opponent chooses this many of the revealed cards; the others stay where they are.
    opponent_chooses: Option<usize>,
    /// The others are shuffled into the library instead.
    rest_to_library: bool,
}

/// The parameters of `native.outside.cast`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
struct CastAny {
    filter: Option<Map<String, Value>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// A sideboard card that has no card id yet.
    Submitted,
    Pool(OutsidePool, CardId),
    InGame(ObjectId),
}

/// A card that a player can choose.
#[derive(Clone, Debug)]
pub(super) struct Candidate {
    place: Place,
    pub(super) def: String,
    name: String,
    note: &'static str,
}

impl Candidate {
    fn text(&self, number: usize) -> String {
        format!("{number}. {} [{}]{}", self.name, self.def, self.note)
    }
}

fn parse<T: serde::de::DeserializeOwned>(params: &BTreeMap<String, Value>) -> Result<T, Interrupt> {
    let object = params.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    serde_json::from_value(Value::Object(object)).map_err(|_| invalid())
}

fn step(value: Value) -> Result<Instruction, Interrupt> {
    serde_json::from_value(value).map_err(broken)
}

impl World {
    /// CR 400.11a. The cards that `player` owns outside the game, submitted ones first. Dungeons,
    /// planes and other supplementary cards are no cards of a sideboard.
    pub(super) fn outside_candidates(&self, player: PlayerId) -> Vec<Candidate> {
        let mut out = Vec::new();
        for def in self.play.lessons.get(&player).into_iter().flatten() {
            if let Some(face) = self.catalog.get(def).and_then(|d| d.faces.first()) {
                out.push(Candidate {
                    place: Place::Submitted,
                    def: def.clone(),
                    name: face.name.clone(),
                    note: "",
                });
            }
        }
        for pool in [
            OutsidePool::Lesson,
            OutsidePool::Sideboard,
            OutsidePool::Companion,
        ] {
            for card in self.zones.outside_cards(player, pool) {
                let Some(def) = self.defs.get(&card) else {
                    continue;
                };
                if crate::format::persona_intrigue::supplementary(def) {
                    continue;
                }
                if let Some(face) = def.faces.first() {
                    out.push(Candidate {
                        place: Place::Pool(pool, card),
                        def: def.card_def_id.clone(),
                        name: face.name.clone(),
                        note: if pool == OutsidePool::Companion {
                            " (companion)"
                        } else {
                            ""
                        },
                    });
                }
            }
        }
        out
    }

    /// The first face of a candidate.
    pub(super) fn outside_face(&self, c: &Candidate) -> Option<&fineprint_dsl::card::CardFaceDSL> {
        self.catalog.get(&c.def)?.faces.first()
    }

    /// The cards that `player` owns in `zone`, the face-up ones in exile.
    fn owned_candidates(&self, player: PlayerId, zone: Zone) -> Vec<Candidate> {
        let (zone, note) = match zone {
            Zone::Library => (ZoneId::Library(player), " (library)"),
            Zone::Graveyard => (ZoneId::Graveyard(player), " (graveyard)"),
            _ => (ZoneId::Exile, " (exile)"),
        };
        self.zones
            .contents(zone)
            .into_iter()
            .filter_map(|id| {
                let record = self.zones.object(id)?;
                if record.owner != player
                    || record.face_down
                    || self.events.markers().is_token(record.card)
                {
                    return None;
                }
                let def = self.defs.get(&record.card)?;
                Some(Candidate {
                    place: Place::InGame(id),
                    def: def.card_def_id.clone(),
                    name: def.faces.first()?.name.clone(),
                    note,
                })
            })
            .collect()
    }

    /// A new card with the definition `def`, put into `zone` from outside the game.
    fn materialize(
        &mut self,
        player: PlayerId,
        def: &str,
        request: MoveRequest,
    ) -> Result<ObjectId, Interrupt> {
        let card = self.game.issue_card_id().map_err(|_| invalid())?;
        let def = self.catalog.get(def).ok_or_else(invalid)?.clone();
        Arc::make_mut(&mut self.defs).insert(card, def);
        self.zones
            .add_outside_card(player, OutsidePool::Lesson, card)
            .map_err(broken)?;
        self.enter_outside(player, card, OutsidePool::Lesson, request)
    }

    fn enter_outside(
        &mut self,
        player: PlayerId,
        card: CardId,
        pool: OutsidePool,
        request: MoveRequest,
    ) -> Result<ObjectId, Interrupt> {
        self.add_later(card);
        let id = self
            .zones
            .enter_from_outside(&mut self.ids, player, card, pool, request)
            .map_err(broken)?;
        self.game
            .stamp_object(id, crate::layers::StampReason::EntersZone)
            .map_err(broken)?;
        Ok(id)
    }

    /// CR 400.11a. Brings a chosen card into the game. It is no longer outside the game for the
    /// rest of the match.
    pub(super) fn bring_in(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        player: PlayerId,
        chosen: &Candidate,
        request: MoveRequest,
    ) -> Result<Option<ObjectId>, Interrupt> {
        match chosen.place {
            Place::Submitted => {
                let cards = self.play.lessons.get_mut(&player).ok_or_else(invalid)?;
                let at = cards
                    .iter()
                    .position(|def| *def == chosen.def)
                    .ok_or_else(invalid)?;
                cards.remove(at);
                if cards.is_empty() {
                    self.play.lessons.remove(&player);
                }
                self.materialize(player, &chosen.def, request).map(Some)
            }
            Place::Pool(pool, card) => {
                let id = self.enter_outside(player, card, pool, request)?;
                if pool == OutsidePool::Companion {
                    self.play.companions.remove(&player);
                }
                Ok(Some(id))
            }
            Place::InGame(id) => {
                let card = self.zones.object(id).ok_or_else(invalid)?.card;
                self.emit(
                    choices,
                    EventBatch::from_events(vec![GameEvent::ZoneChange {
                        object: id,
                        request,
                        cause: ZoneChangeCause::Other,
                    }]),
                )?;
                Ok(self.zones.object_of_card(card).filter(|&new| new != id))
            }
        }
    }

    /// The sideboard cards that match `filter`, counting those that were brought in unseen: which
    /// of them are gone is secret.
    fn choosable(
        &self,
        ctx: &EvalContext,
        filter: Option<&Map<String, Value>>,
    ) -> Result<BTreeSet<String>, Interrupt> {
        let player = ctx.controller;
        let brought = self.play.brought.iter();
        let brought = brought
            .filter(|(_, (owner, _))| *owner == player)
            .filter_map(|(card, _)| Some(self.printed_card(*card)?.card_def_id.clone()));
        let all: BTreeSet<String> = self
            .play
            .lessons
            .get(&player)
            .into_iter()
            .flatten()
            .cloned()
            .chain(brought)
            .collect();
        let all = all.into_iter().map(|def| Candidate {
            place: Place::Submitted,
            name: String::new(),
            def,
            note: "",
        });
        let matching = self.matching(ctx, filter, all.collect())?;
        Ok(matching.into_iter().map(|c| c.def).collect())
    }

    /// The candidates that match `filter`. Each is judged as a card of the player's hand in a copy
    /// of the game, with the characteristics that it would have there.
    fn matching(
        &self,
        ctx: &EvalContext,
        filter: Option<&Map<String, Value>>,
        candidates: Vec<Candidate>,
    ) -> Result<Vec<Candidate>, Interrupt> {
        let Some(filter) = filter else {
            return Ok(candidates);
        };
        let mut selector = filter.clone();
        if selector.contains_key("zones") {
            return Err(invalid());
        }
        selector.insert(
            "zones".into(),
            json!(["HAND", "EXILE", "LIBRARY", "GRAVEYARD"]),
        );
        let selector = serde_json::from_value(Value::Object(selector)).map_err(|_| invalid())?;
        let mut trial = self.clone();
        let mut ids = BTreeMap::new();
        for c in &candidates {
            if !matches!(c.place, Place::InGame(_)) && !ids.contains_key(&c.def) {
                let id =
                    trial.materialize(ctx.controller, &c.def, MoveRequest::new(ZoneKind::Hand))?;
                ids.insert(c.def.clone(), id);
            }
        }
        let found = interp::select_objects(&trial, ctx, &selector)
            .map_err(broken)?
            .items;
        Ok(candidates
            .into_iter()
            .filter(|c| match c.place {
                Place::InGame(id) => found.contains(&id),
                _ => ids.get(&c.def).is_some_and(|id| found.contains(id)),
            })
            .collect())
    }

    /// Lets `chooser` choose one of `candidates`, by a text that has the number and the definition
    /// id of the card. `hidden`: nobody else learns the texts or the answer (REQ-CORE-004).
    pub(super) fn ask_outside(
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        chooser: PlayerId,
        candidates: &[Candidate],
        (kind, cr): (&str, &str),
        (may_decline, hidden): (bool, bool),
    ) -> Result<Option<usize>, Interrupt> {
        let mut texts: Vec<String> = may_decline
            .then(|| "Decline".to_owned())
            .into_iter()
            .collect();
        texts.extend(candidates.iter().enumerate().map(|(i, c)| c.text(i + 1)));
        let default = ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(texts.first().ok_or_else(invalid)?.clone()),
        };
        let request = PendingChoiceRequest {
            request_id: choices.next_request_id(),
            chooser,
            choice_type: default.choice_type(),
            reason: ChoiceReason {
                cr: cr.into(),
                source: ctx.source,
            },
            min: 1,
            max: 1,
            hidden,
            reveal_to: if hidden { vec![chooser] } else { vec![] },
            default_on_timeout: default,
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChooseOptionOrValue {
                option_type: kind.into(),
                allowed: AllowedValues::Texts(texts.clone()),
            },
        };
        let ChoiceResponse::SubmitChoiceValue {
            value: ChoiceValue::Text(text),
        } = choices.ask(request)?
        else {
            return Err(failure("expected a card outside the game".into()));
        };
        let at = texts.iter().position(|t| *t == text).ok_or_else(invalid)?;
        Ok(at.checked_sub(usize::from(may_decline)))
    }

    /// CR 400.11a. The definition of the card outside the game that matches `filter` and that the
    /// controller of `ctx` chooses. The card stays where it is.
    pub(super) fn choose_outside(
        &self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        filter: &Map<String, Value>,
    ) -> Result<Option<String>, Interrupt> {
        let player = ctx.controller;
        let all = self.outside_candidates(player);
        let fitting = self.matching(ctx, Some(filter), all)?;
        if fitting.is_empty() {
            return Ok(None);
        }
        let asked = ("OUTSIDE_CARD", "CR 400.11a");
        // Whether the player owns such a card is secret, so declining is always possible.
        let at = Self::ask_outside(choices, ctx, player, &fitting, asked, (true, true))?;
        Ok(at.map(|at| fitting[at].def.clone()))
    }

    /// `native.outside.take`: a player puts cards they own from outside the game into their hand
    /// or library (CR 400.11a, 608.2d).
    pub(super) fn take_outside(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &BTreeMap<String, Value>,
    ) -> Result<(), Interrupt> {
        let take: Take = parse(params)?;
        let player = ctx.controller;
        let most = match &take.count {
            None => 1,
            Some(n) => usize::try_from(interp::eval_value(self, ctx, n).map_err(broken)?.max(0))
                .unwrap_or(usize::MAX),
        };
        if take.opponent_chooses.is_some_and(|n| n == 0 || n > most) || most == 0 && take.exactly {
            return Err(invalid());
        }
        let mut pool = self.outside_candidates(player);
        let mut shuffles = false;
        for &zone in &take.also {
            match zone {
                Zone::Exile | Zone::Graveyard => {}
                // CR 701.23a. The player can leave the library alone.
                Zone::Library => {
                    if self.search_prohibited(player)
                        || !crate::effects::ask_yes_no(choices, ctx, player, "CR 701.23a")?
                    {
                        continue;
                    }
                    let zones = self.zones.clone();
                    for id in zones.contents(ZoneId::Library(player)) {
                        self.play
                            .knowledge
                            .add_known(&zones, id, player)
                            .map_err(|e| failure(format!("{e:?}")))?;
                    }
                    self.searched_library(player, player)?;
                    shuffles = true;
                }
                _ => return Err(invalid()),
            }
            pool.extend(self.owned_candidates(player, zone));
        }
        let choosable = if take.reveal || take.opponent_chooses.is_some() {
            BTreeSet::new()
        } else {
            self.choosable(ctx, take.filter.as_ref())?
        };
        let mut pool = self.matching(ctx, take.filter.as_ref(), pool)?;
        if take.exactly {
            let mut names: Vec<_> = pool.iter().map(|c| c.name.as_str()).collect();
            if take.different_names {
                names.sort_unstable();
                names.dedup();
            }
            // CR 101.3. An impossible number of cards means none.
            if names.len() < most {
                pool.clear();
            }
        }
        let mut picked: Vec<Candidate> = Vec::new();
        while picked.len() < most && !pool.is_empty() {
            let may_decline = if take.exactly {
                picked.is_empty() && !take.mandatory
            } else {
                !take.mandatory
            };
            let asked = ("Outside", "CR 400.11a");
            let Some(at) =
                Self::ask_outside(choices, ctx, player, &pool, asked, (may_decline, true))?
            else {
                break;
            };
            let chosen = pool.remove(at);
            if take.different_names {
                pool.retain(|c| c.name != chosen.name);
            }
            picked.push(chosen);
        }
        let mut rest = Vec::new();
        if let Some(n) = take.opponent_chooses
            && !picked.is_empty()
        {
            let mut opponents = InterpEnv::players(self);
            opponents.retain(|&p| InterpEnv::opponents(self, p, player));
            let chooser = Self::one_player(choices, ctx, &opponents)?;
            let mut shown = std::mem::take(&mut picked);
            while let Some(chooser) = chooser
                && picked.len() < n
                && !shown.is_empty()
            {
                let asked = ("Outside", "CR 608.2d");
                let at = Self::ask_outside(choices, ctx, chooser, &shown, asked, (false, false))?
                    .ok_or_else(invalid)?;
                picked.push(shown.remove(at));
            }
            if take.rest_to_library {
                rest = shown;
            }
        }
        for chosen in &picked {
            let request = match take.to {
                Goal::Hand => MoveRequest::new(ZoneKind::Hand),
                Goal::LibraryTop | Goal::LibraryShuffled => MoveRequest {
                    position: Position::Top,
                    ..MoveRequest::new(ZoneKind::Library)
                },
            };
            let Some(id) = self.bring_in(choices, player, chosen, request)? else {
                continue;
            };
            if take.to == Goal::LibraryTop {
                // CR 401.4. The owner put it there.
                self.play
                    .knowledge
                    .set_position_known(&self.zones, player, player, 0, id)
                    .map_err(|e| failure(format!("{e:?}")))?;
            }
            if take.reveal || take.opponent_chooses.is_some() {
                self.show_action_object(id)?;
            } else if chosen.place == Place::Submitted
                && let Some(o) = self.zones.object(id)
            {
                let card = o.card;
                self.play.brought.insert(card, (player, choosable.clone()));
            }
        }
        for other in &rest {
            shuffles = true;
            if !matches!(other.place, Place::InGame(id)
                if self.zones.object(id).is_some_and(|o| o.zone == ZoneId::Library(player)))
            {
                self.bring_in(choices, player, other, MoveRequest::new(ZoneKind::Library))?;
            }
        }
        if shuffles || take.to == Goal::LibraryShuffled {
            let shuffle = step(json!({"op": "SHUFFLE", "player": {"ref": "CONTROLLER"}}))?;
            self.instruction(choices, ctx, &shuffle)?;
        }
        Ok(())
    }

    /// One of `players`, chosen by the controller of the effect if there are several.
    fn one_player(
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        players: &[PlayerId],
    ) -> Result<Option<PlayerId>, Interrupt> {
        let first = match players {
            [] => return Ok(None),
            &[only] => return Ok(Some(only)),
            &[first, ..] => first,
        };
        let request = PendingChoiceRequest {
            request_id: choices.next_request_id(),
            chooser: ctx.controller,
            choice_type: crate::choice::ChoiceType::ChoosePlayer,
            reason: ChoiceReason {
                cr: "CR 608.2d".into(),
                source: ctx.source,
            },
            min: 1,
            max: 1,
            hidden: false,
            reveal_to: vec![],
            default_on_timeout: ChoiceResponse::SubmitPlayer { player: first },
            options: ChoiceOptions::Validator(ValidatorContract {
                min: 1,
                max: 1,
                rule: ValidatorRule::Payload,
            }),
            payload: ChoicePayload::ChoosePlayer {
                players: players.to_vec(),
            },
        };
        match choices.ask(request)? {
            ChoiceResponse::SubmitPlayer { player } if players.contains(&player) => {
                Ok(Some(player))
            }
            _ => Err(failure("expected an opponent".into())),
        }
    }

    /// `native.outside.cast`: any number of cards from outside the game are cast without paying
    /// their mana costs, one after another (CR 608.2g). A card passes through exile on its way to
    /// the stack, and one that isn't cast after all goes back outside the game.
    pub(super) fn cast_outside(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        ctx: &EvalContext,
        params: &BTreeMap<String, Value>,
    ) -> Result<(), Interrupt> {
        let what: CastAny = parse(params)?;
        let player = ctx.controller;
        let cast = step(json!({"op": "CAST_FROM", "withoutPaying": true,
            "objects": {"ref": "BOUND", "var": BROUGHT}}))?;
        let mut declined = std::collections::BTreeSet::new();
        loop {
            let mut pool = self.outside_candidates(player);
            pool.retain(|c| !matches!(c.place, Place::Pool(_, card) if declined.contains(&card)));
            let mut open = Vec::new();
            for c in self.matching(ctx, what.filter.as_ref(), pool)? {
                let mut trial = self.clone();
                let id = trial.materialize(player, &c.def, MoveRequest::new(ZoneKind::Exile))?;
                let mut inner = ctx.clone();
                inner
                    .bindings
                    .insert(BROUGHT.into(), vec![Referent::Object(id)]);
                if trial.nested_cast_offered(&inner, &cast)? {
                    open.push(c);
                }
            }
            if open.is_empty() {
                return Ok(());
            }
            let asked = ("Outside", "CR 608.2g");
            let Some(at) = Self::ask_outside(choices, ctx, player, &open, asked, (true, true))?
            else {
                return Ok(());
            };
            let request = MoveRequest::new(ZoneKind::Exile);
            let companion = self.play.companions.get(&player).copied();
            let Some(id) = self.bring_in(choices, player, &open[at], request)? else {
                return Ok(());
            };
            let mut inner = ctx.clone();
            inner
                .bindings
                .insert(BROUGHT.into(), vec![Referent::Object(id)]);
            self.instruction(choices, &inner, &cast)?;
            if self
                .zones
                .object(id)
                .is_some_and(|o| o.zone == ZoneId::Exile)
            {
                let pool = match open[at].place {
                    Place::Pool(pool, _) => pool,
                    _ => OutsidePool::Lesson,
                };
                let card = self.zones.send_outside(id, pool).map_err(broken)?;
                if pool == OutsidePool::Companion
                    && let Some(entry) = companion
                {
                    self.play.companions.insert(player, entry);
                }
                declined.insert(card);
            }
        }
    }

    /// `native.outside.permit`: the controller may play one card they own from outside the game
    /// this turn (CR 601.3, 305.1).
    pub(super) fn permit_outside(&mut self, ctx: &EvalContext) -> Result<(), Interrupt> {
        let object = self.ids.issue().map_err(broken)?;
        self.grant_play_permission(
            PlayPermission {
                limit: None,
                object,
                who: ctx.controller,
                also_as: Some(OUTSIDE.into()),
                exile_on_graveyard: false,
                until_next_grant: false,
                enters_tapped: false,
                only_if: None,
                source: ctx.source,
                granted_by: ctx.controller,
            },
            &DurationAST::UntilEndOfTurn,
        )
        .map_err(Interrupt::Error)
    }

    /// The permissions of `player` to play a card from outside the game.
    fn outside_permits(&self, player: PlayerId) -> impl Iterator<Item = &PlayPermission> + '_ {
        self.play
            .hooks
            .grants
            .iter()
            .map(|(grant, _)| grant)
            .filter(move |g| g.who == player && g.also_as.as_deref() == Some(OUTSIDE))
    }

    /// The handles of the permissions that `player` can use now.
    pub(super) fn outside_offers(&self, player: PlayerId) -> Vec<ObjectId> {
        let mut handles: Vec<_> = self.outside_permits(player).map(|g| g.object).collect();
        let playable = |c: &Candidate| !self.outside_plays(player, c).is_empty();
        if !handles.is_empty() && !self.outside_candidates(player).iter().any(playable) {
            handles.clear();
        }
        for (source, _, filter) in self.lasting_outside_permits(player) {
            let open = self.outside_matches(player, source, &filter);
            if !handles.contains(&source) && open.iter().any(playable) {
                handles.push(source);
            }
        }
        handles
    }

    /// CR 601.3. The permanents that let `player` play one card from outside the game this turn,
    /// with the key that counts the use and what the card must be.
    fn lasting_outside_permits(
        &self,
        player: PlayerId,
    ) -> Vec<(ObjectId, String, Map<String, Value>)> {
        let rules = self.play.rules.applying(RuleKind::PlayPermission, player);
        rules
            .filter(|e| plays_outside(&e.modification))
            .filter_map(|e| {
                let params = &e.modification.params;
                Some((
                    e.source?,
                    params.get("usageKey")?.as_str()?.to_owned(),
                    params.get("objects")?.as_object()?.clone(),
                ))
            })
            .collect()
    }

    /// The candidates that the permission of `source` is about.
    fn outside_matches(
        &self,
        player: PlayerId,
        source: ObjectId,
        filter: &Map<String, Value>,
    ) -> Vec<Candidate> {
        let mut ctx = EvalContext::new(player);
        ctx.source = Some(source);
        self.matching(&ctx, Some(filter), self.outside_candidates(player))
            .unwrap_or_default()
    }

    /// The ways to play `c` now if it is in exile and may be played from there.
    fn outside_plays(&self, player: PlayerId, c: &Candidate) -> Vec<ChoiceResponse> {
        let mut trial = self.clone();
        let Ok(id) = trial.materialize(player, &c.def, MoveRequest::new(ZoneKind::Exile)) else {
            return Vec::new();
        };
        trial.plays_from_exile(player, id).unwrap_or_default()
    }

    /// Replaces the permission for cards outside the game by one for `id`, and lists its uses.
    fn plays_from_exile(
        &mut self,
        player: PlayerId,
        id: ObjectId,
    ) -> Result<Vec<ChoiceResponse>, Interrupt> {
        self.play
            .hooks
            .grants
            .retain(|(g, _)| g.who != player || g.also_as.as_deref() != Some(OUTSIDE));
        self.play.hooks.grants.push((
            PlayPermission {
                limit: None,
                object: id,
                who: player,
                also_as: None,
                exile_on_graveyard: false,
                until_next_grant: false,
                enters_tapped: false,
                only_if: None,
                source: None,
                granted_by: player,
            },
            ExpiryHook::Never,
        ));
        self.refresh_rules()?;
        // A lasting permission would look for its uses in the same way, without end.
        let mut alone = self.clone();
        let lasting = |e: &crate::layers::RuleEntry| plays_outside(&e.modification);
        alone
            .play
            .rules
            .retain(RuleKind::PlayPermission, |e| !lasting(e));
        Ok(crate::actions::priority_actions(&alone, player)
            .into_iter()
            .filter(|a| {
                matches!(a, ChoiceResponse::PlayLand { object, .. }
                    | ChoiceResponse::InitiateCast { object, .. } if *object == id)
            })
            .collect())
    }

    /// CR 601.2, 116.2a. Uses the permission `handle`: the player chooses a card, which passes
    /// through exile and is played in the same action. If that is undone, so is everything else.
    pub(super) fn play_outside(
        &mut self,
        player: PlayerId,
        handle: ObjectId,
        choices: &mut ChoiceContext<'_>,
    ) -> Result<(), Interrupt> {
        let before = self.clone();
        let mut ctx = EvalContext::new(player);
        let lasting = self.lasting_outside_permits(player);
        let lasting = lasting.into_iter().find(|(source, ..)| *source == handle);
        ctx.source = match &lasting {
            Some((source, ..)) => Some(*source),
            None => {
                self.outside_permits(player)
                    .find(|g| g.object == handle)
                    .ok_or_else(|| failure("no permission for a card outside the game".into()))?
                    .source
            }
        };
        let mut open = match &lasting {
            Some((source, _, filter)) => self.outside_matches(player, *source, filter),
            None => self.outside_candidates(player),
        };
        open.retain(|c| !self.outside_plays(player, c).is_empty());
        let asked = ("Outside", "CR 601.2");
        let picked = Self::ask_outside(choices, &ctx, player, &open, asked, (true, true))?;
        let Some(at) = picked else {
            self.play.reversed = true;
            return Ok(());
        };
        let mut others: Vec<_> = self
            .play
            .hooks
            .grants
            .iter()
            .filter(|(g, _)| {
                g.who == player && g.object != handle && g.also_as.as_deref() == Some(OUTSIDE)
            })
            .cloned()
            .collect();
        let request = MoveRequest::new(ZoneKind::Exile);
        let id = self
            .bring_in(choices, player, &open[at], request)?
            .ok_or_else(invalid)?;
        let ways = self.plays_from_exile(player, id)?;
        let way = match ways.as_slice() {
            [] => return Err(failure("the card can't be played".into())),
            [only] => only.clone(),
            _ => {
                let faces = self.catalog.get(&open[at].def).map(|d| d.faces.as_slice());
                let texts: Vec<String> = ways
                    .iter()
                    .enumerate()
                    .map(|(i, way)| {
                        let (face, mode) = match way {
                            ChoiceResponse::InitiateCast {
                                face_index,
                                cast_mode,
                                ..
                            } => (*face_index, cast_mode.as_str()),
                            ChoiceResponse::PlayLand { face_index, .. } => (*face_index, "LAND"),
                            _ => (0, ""),
                        };
                        let name = usize::try_from(face)
                            .ok()
                            .and_then(|i| faces?.get(i))
                            .map_or("", |f| f.name.as_str());
                        format!("{}. {name} ({mode})", i + 1)
                    })
                    .collect();
                let text = super::replacement::text(choices, player, id, "Way", texts.clone())?;
                let at = texts.iter().position(|t| *t == text).ok_or_else(invalid)?;
                ways[at].clone()
            }
        };
        self.perform(player, &way, choices)?;
        if self.play.reversed {
            self.go_back(before);
            self.play.reversed = true;
            return Ok(());
        }
        self.play.hooks.grants.retain(|(g, _)| g.object != id);
        self.play.hooks.grants.append(&mut others);
        if let Some((source, key, _)) = lasting {
            self.play.use_cast_permission(&(source, key));
        }
        self.refresh_rules()
    }
}
