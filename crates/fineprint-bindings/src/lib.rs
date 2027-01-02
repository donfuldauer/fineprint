// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Shared in-process dispatch for the native and WebAssembly bindings.
// non-rules crate: REQ-CORE-006 applies to the rules crates only
#![allow(clippy::disallowed_types)]
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod choice;

use fineprint_base::ids::{ObjectId, PlayerId};
use fineprint_bot::{DemoBot, RandomLegal};
use fineprint_core::{
    api::{
        ApiError, CardDatabaseArtifact, GameOver, IRulesEngine, MatchConfig, MatchSessionId,
        PlayerAction, RegistrationIssue, RulesEngine, StepResult, UNSUPPORTED, Viewer,
        artifact::{CardUpdate, DatabaseImport, ImportStep, UpdateSummary},
    },
    choice::{ChoiceResponse, RequestId, ShortcutUntil},
    events::{DamageTarget, GameEvent},
    format::{ALL_PRESET_IDS, DeckSubmission, FormatConfig, preset},
    replay::{ReplayLog, ReplayRecorder},
};
use fineprint_dsl::card::{CardDefinitionDSL, CardDefinitionError, Legality, SupportStatus};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Runs `work` on up to `count` threads at once: the engine starts none itself.
fn crew(count: usize, work: &(dyn Fn() + Sync)) {
    if cfg!(target_family = "wasm") {
        return work();
    }
    std::thread::scope(|scope| {
        for _ in 0..count {
            // What a thread that can't start leaves undone, the engine does itself.
            let _ = std::thread::Builder::new()
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, work);
        }
    });
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn decode<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(err)
}
fn player(v: &Value) -> Result<PlayerId, String> {
    if let Some(n) = v
        .as_str()
        .and_then(|s| s.strip_prefix("PLAYER_"))
        .and_then(|s| s.parse().ok())
    {
        return Ok(PlayerId::new(n));
    }
    v.as_u64()
        .map(PlayerId::new)
        .ok_or_else(|| "invalid player id".to_owned())
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ForkArgs {
    determinize_for: Option<Value>,
    fork_salt: Option<u64>,
    unknown_card_prior: Prior,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Prior {
    lists: BTreeMap<String, BTreeMap<String, u32>>,
}

fn fork_options(args: Option<&Value>) -> Result<fineprint_core::api::ForkOptions, String> {
    let opts: ForkArgs = match args {
        None | Some(Value::Null) => ForkArgs::default(),
        Some(v) => decode(v.clone())?,
    };
    let mut lists = BTreeMap::new();
    for (key, list) in opts.unknown_card_prior.lists {
        let id = key
            .strip_prefix("PLAYER_")
            .unwrap_or(&key)
            .parse()
            .map_err(err)?;
        if lists.insert(PlayerId::new(id), list).is_some() {
            return Err("duplicate prior owner".into());
        }
    }
    Ok(fineprint_core::api::ForkOptions {
        determinize_for: opts.determinize_for.as_ref().map(player).transpose()?,
        fork_salt: opts.fork_salt,
        unknown_card_prior: fineprint_core::api::UnknownCardPrior { lists },
    })
}

fn viewer(v: &Value) -> Result<Viewer, String> {
    if v == "SPECTATOR" {
        Ok(Viewer::Spectator)
    } else {
        player(v).map(Viewer::Player)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    format: FormatConfig,
    decks: Vec<DeckSubmission>,
    starting_player: Option<Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Action {
    request_id: u64,
    response: ChoiceResponse,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposedStep {
    player: Value,
    response: ChoiceResponse,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    sequence: Vec<ProposedStep>,
    #[serde(default)]
    until: Option<ShortcutUntil>,
}

/// The steps of a proposal and where it ends at the latest.
type Shortcut = (Vec<(PlayerId, ChoiceResponse)>, Option<ShortcutUntil>);

fn shortcut(v: &Value) -> Result<Shortcut, String> {
    let proposal = if v.is_array() {
        Proposal {
            sequence: decode(v.clone())?,
            until: None,
        }
    } else {
        decode(v.clone())?
    };
    let steps = proposal.sequence.into_iter();
    let steps = steps.map(|s| Ok((player(&s.player)?, s.response)));
    Ok((steps.collect::<Result<_, String>>()?, proposal.until))
}

fn action(v: Value) -> Result<PlayerAction, String> {
    let a: Action = decode(v)?;
    Ok(PlayerAction::Respond {
        request_id: RequestId::new(a.request_id),
        response: a.response,
    })
}
fn over(g: &GameOver) -> Value {
    json!({"winners":g.winners.iter().map(|p|p.get()).collect::<Vec<_>>(),
        "losers":g.losers.iter().map(|p|p.get()).collect::<Vec<_>>(),"reason":format!("{:?}",g.reason)})
}

// The binding never dumps debug representations of private engine events.
// A notification contains public fields only, with no private source identifiers.
fn event(e: &GameEvent) -> Value {
    match e {
        GameEvent::Damage {
            amount,
            combat,
            target,
            ..
        } => {
            json!({"type":"DAMAGE","amount":amount,"combat":combat,"player":match target {DamageTarget::Player(p)=>Some(p.get()), _=>None}})
        }
        GameEvent::LifeChange { player, delta } => {
            json!({"type":"LIFE_CHANGE","player":player.get(),"delta":delta})
        }
        GameEvent::Draw { player } => json!({"type":"DRAW","player":player.get()}),
        GameEvent::TurnBegins { player } => json!({"type":"TURN_BEGINS","player":player.get()}),
        GameEvent::PhaseBegins { phase } => {
            json!({"type":"PHASE_BEGINS","phase":format!("{phase:?}")})
        }
        GameEvent::StepBegins { step } => json!({"type":"STEP_BEGINS","step":format!("{step:?}")}),
        GameEvent::Tap { .. } => json!({"type":"TAP"}),
        GameEvent::Untap { .. } => json!({"type":"UNTAP"}),
        GameEvent::CreateToken { .. } => json!({"type":"CREATE_TOKEN"}),
        GameEvent::ZoneChange { .. } => json!({"type":"ZONE_CHANGE"}),
        _ => json!({"type":"STATE_CHANGE"}),
    }
}
fn step(s: StepResult) -> Value {
    json!({"events":s.events.iter().map(|e|event(e.instance.event())).collect::<Vec<_>>(),
        "domainEvents":s.domain_events,"pending":s.pending.as_ref().map(choice::request),"gameOver":s.game_over.as_ref().map(over)})
}

fn cost(value: &Value) -> Result<fineprint_core::mana::ManaComponent, String> {
    let fields = value.as_object().ok_or("expected cost object")?;
    let mut result = fineprint_core::mana::ManaComponent::default();
    for (key, value) in fields {
        let slot = match key.as_str() {
            "generic" => &mut result.generic,
            "white" => &mut result.white,
            "blue" => &mut result.blue,
            "black" => &mut result.black,
            "red" => &mut result.red,
            "green" => &mut result.green,
            "colorless" => &mut result.colorless,
            "snow" => &mut result.snow,
            _ => return Err(format!("invalid mana component {key}")),
        };
        *slot = value.as_u64().ok_or("expected nonnegative integer")?;
    }
    Ok(result)
}
fn solution(s: &fineprint_core::mana::AutoTapSolution) -> Value {
    json!({
        "activations":s.activations.iter().map(|a|json!({"index":a.index,"source":a.source.get(),"abilityId":a.ability_id,"output":a.output})).collect::<Vec<_>>(),
        "produced":s.produced.iter().map(|u|json!({"manaType":u.mana_type.as_str(),"source":u.source.get(),"sourceIsSnow":u.source_is_snow,"restrictions":u.restrictions.iter().map(|r|r.tags()).collect::<Vec<_>>(),"riders":u.riders.iter().map(|r|&r.id).collect::<Vec<_>>()})).collect::<Vec<_>>(),
        "plan":{"spent":s.plan.spent,"ridersFired":s.plan.riders_fired.iter().map(|(i,r)|(*i,r.iter().map(|r|&r.id).collect::<Vec<_>>())).collect::<Vec<_>>()},
    })
}

enum Bot {
    Random(RandomLegal),
    Demo(DemoBot),
}

impl Bot {
    fn new(seed: u64, demo: bool) -> Self {
        if demo {
            // The demo sweep uses the bitwise complement of the match seed.
            Self::Demo(DemoBot::new(!seed))
        } else {
            Self::Random(RandomLegal::new(seed))
        }
    }
}

/// An isolated binding instance. Its methods run synchronously. Session ids have
/// meaning only within the instance that produced them.
pub struct Engine {
    inner: ReplayRecorder<RulesEngine>,
    bots: BTreeMap<MatchSessionId, (u64, Bot)>,
    import: Option<Import>,
}

/// A card database import under way.
struct Import {
    database: DatabaseImport,
    omit_accepted: bool,
    /// What an update changed in the database.
    update: Option<UpdateSummary>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct ImportOptions {
    receipt: Option<String>,
    threads: Option<usize>,
    omit_accepted: bool,
}

/// The import's progress; a finished one also has its report, its receipt and the cards it set aside.
fn progress(import: &Import) -> Value {
    let mut step = json!(import.database.progress());
    step["update"] = json!(import.update);
    step["report"] = Value::Null;
    step["receipt"] = Value::Null;
    step["setAside"] = Value::Null;
    step
}

/// One short word per card: a letter for each format, then one for the support status. A database
/// has tens of thousands of cards, so their definitions are too much to hand over for a list.
fn catalog<'a>(cards: impl Iterator<Item = &'a CardDefinitionDSL>) -> Value {
    let cards: Vec<_> = cards.collect();
    let formats: BTreeSet<_> = cards.iter().flat_map(|d| d.legalities.keys()).collect();
    let rows: serde_json::Map<_, _> = cards
        .iter()
        .map(|d| {
            let legal = formats.iter().map(|f| match d.legalities.get(*f) {
                Some(Legality::Legal) => 'L',
                Some(Legality::Banned) => 'B',
                Some(Legality::Restricted) => 'R',
                Some(Legality::NotLegal) | None => 'N',
            });
            let status = match d.support_status {
                SupportStatus::Unsupported => 'U',
                SupportStatus::Partial => 'P',
                _ => 'F',
            };
            let row: String = legal.chain([status]).collect();
            (d.card_def_id.clone(), row.into())
        })
        .collect();
    json!({ "formats": formats, "cards": rows })
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    /// Construct an empty engine, with no registered database or sessions.
    pub fn new() -> Self {
        Self {
            inner: ReplayRecorder::new(RulesEngine::new()),
            bots: BTreeMap::new(),
            import: None,
        }
    }

    /// Direct binary input for registration and state restoration. Never interpret file
    /// bytes as text or convert them through floating point values.
    pub fn bytes(&mut self, method: &str, bytes: &[u8]) -> Result<Value, String> {
        match method {
            "registerCardDatabase" => Ok(json!(
                self.inner
                    .register_card_database(CardDatabaseArtifact::from_bytes(bytes)?)
            )),
            "beginCardDatabase" => {
                self.import = None;
                let mut database = DatabaseImport::new(bytes.to_vec())?;
                // Leave one core to the application.
                let cores = std::thread::available_parallelism().map_or(1, usize::from);
                database.use_threads(cores.saturating_sub(1), crew);
                let import = Import {
                    database,
                    omit_accepted: false,
                    update: None,
                };
                let step = progress(&import);
                self.import = Some(import);
                Ok(step)
            }
            "updateCardDatabase" => {
                let import = self.import.as_mut().ok_or("no card database import")?;
                let update = CardUpdate::read(bytes)?;
                import.update = Some(import.database.use_update(&update)?);
                Ok(progress(import))
            }
            "deserializeState" => self
                .inner
                .deserialize_state(bytes)
                .map(|id| json!(id.0))
                .map_err(err),
            "loadReplayLog" => self.load(bytes, None),
            _ => Err("unknown binary method".into()),
        }
    }

    /// Goes on with the import. The engine keeps its earlier cards until the last step.
    fn import(&mut self, budget: usize) -> Result<Value, String> {
        let import = self.import.as_mut().ok_or("no card database import")?;
        match import.database.advance(budget) {
            Ok(p) if p.step == ImportStep::Done => {}
            Ok(_) => return Ok(progress(import)),
            Err(e) => {
                self.import = None;
                return Err(if e.card_def_id.is_empty() {
                    e.reason
                } else {
                    format!("{}: {}", e.card_def_id, e.reason)
                });
            }
        }
        let mut step = progress(import);
        let done = self.import.take().ok_or("no card database import")?;
        let (database, receipt) = done.database.finish().ok_or("unfinished import")?;
        if let CardDatabaseArtifact::Checked(db) = &database {
            let aside = db.set_aside().iter();
            step["setAside"] = aside
                .map(|(id, reason)| json!({"cardDefId": id, "reason": reason}))
                .collect();
        }
        let report = self.inner.register_card_database(database);
        // A database that this engine refused is checked in full the next time as well.
        step["receipt"] = json!(receipt.filter(|_| report.rejected.is_empty()));
        step["report"] = if done.omit_accepted {
            json!({"accepted": [], "acceptedCount": report.accepted.len(),
                "rejected": report.rejected, "coverage": report.coverage})
        } else {
            json!(report)
        };
        Ok(step)
    }

    /// Direct binary output for state and replay files. `cardDatabase` gives the database of an
    /// import that hasn't begun, with its update; it has no session.
    pub fn export(&self, method: &str, session: u64) -> Result<Vec<u8>, String> {
        if method == "cardDatabase" {
            let import = self.import.as_ref().ok_or("no card database import")?;
            let bytes = import.database.database().ok_or("the import has begun")?;
            return Ok(bytes.to_vec());
        }
        let id = MatchSessionId(session);
        match method {
            "serializeState" => self.inner.serialize_state(id).map_err(err),
            "exportReplayLog" => self
                .inner
                .export_replay_log(id)
                .and_then(|l| l.encode())
                .map_err(err),
            _ => Err("unknown export method".into()),
        }
    }

    /// Replay all checkpoints or a prefix, reporting mismatches without silently
    /// substituting a different definition for an unregistered card. After a prefix,
    /// `unconfirmedDefinitions` lists the pinned tokens and copies it has not created yet.
    /// `unpinnedDefinitions` lists the definitions the match made and dropped that an older log
    /// does not pin.
    pub fn load(&mut self, bytes: &[u8], limit: Option<usize>) -> Result<Value, String> {
        let log = ReplayLog::decode(bytes).map_err(err)?;
        let cards: Vec<_> = log
            .header
            .definition_hashes
            .keys()
            .filter_map(|id| self.inner.engine().card_definition(id).cloned())
            .collect();
        let loaded = self
            .inner
            .load_replay_log(&log, &cards, limit)
            .map_err(err)?;
        Ok(
            json!({"session":loaded.session.map(|s|s.0),"stateHash":loaded.state_hash,
            "appliedActions":loaded.applied_actions,"drift":loaded.drift.entries.iter().map(ToString::to_string).collect::<Vec<_>>(),
            "unconfirmedDefinitions":loaded.unconfirmed_definitions,
            "unpinnedDefinitions":loaded.unpinned_definitions}),
        )
    }

    fn bot_step(&mut self, id: MatchSessionId, seed: u64, demo: bool) -> Result<Value, String> {
        let q = self
            .inner
            .get_pending_choice(id)
            .map_err(err)?
            .ok_or("no pending choice")?;
        let state = self
            .bots
            .entry(id)
            .or_insert_with(|| (seed, Bot::new(seed, demo)));
        if state.0 != seed || matches!(state.1, Bot::Demo(_)) != demo {
            *state = (seed, Bot::new(seed, demo));
        }
        for refusals in 0..512 {
            let response = match &mut state.1 {
                Bot::Random(bot) => bot.retry(&q, refusals),
                Bot::Demo(bot) => bot.retry(&q, refusals),
            }
            .ok_or("no legal answer")?;
            let a = PlayerAction::Respond {
                request_id: q.request_id,
                response,
            };
            match self.inner.submit_action(id, q.chooser, a) {
                Ok(s) => return Ok(step(s)),
                Err(ApiError::IllegalResponse(m)) if !m.starts_with(UNSUPPORTED) => continue,
                Err(e) => return Err(err(e)),
            }
        }
        Err("bot submission budget exceeded".into())
    }

    /// Dispatch an SRS 13.2 method using a positional argument array.
    /// This is a trusted host interface. Only send a player their own view and
    /// requests for which they are the chooser, never raw sessions or step results.
    pub fn call(&mut self, method: &str, args: Value) -> Result<Value, String> {
        let a = args
            .as_array()
            .ok_or("expected positional arguments")?
            .as_slice();
        let session = |v: &Value| v.as_u64().map(MatchSessionId).ok_or("invalid session id");
        let e = &mut self.inner;
        match (method, a) {
            ("getEngineInfo", []) => Ok(json!(e.engine_info())),
            ("getFormats", []) => Ok(json!(
                ALL_PRESET_IDS
                    .iter()
                    .filter_map(|n| preset(n))
                    .collect::<Vec<_>>()
            )),
            ("registerBanList", [list]) => {
                e.register_ban_list(decode(list.clone())?);
                Ok(Value::Null)
            }
            (
                "registerCardDatabase"
                | "beginCardDatabase"
                | "updateCardDatabase"
                | "deserializeState"
                | "loadReplayLog",
                [bytes],
            ) => self.bytes(method, &decode::<Vec<u8>>(bytes.clone())?),
            ("serializeState" | "exportReplayLog", [s]) => {
                self.export(method, session(s)?.0).map(|b| json!(b))
            }
            ("loadReplayLog", [bytes, n]) => {
                self.load(&decode::<Vec<u8>>(bytes.clone())?, decode(n.clone())?)
            }
            ("registerCardDefinitions", [Value::Array(cards)]) => {
                let mut defs = Vec::new();
                let mut refused = Vec::new();
                for card in cards {
                    let bytes = serde_json::to_vec(card).map_err(err)?;
                    match (
                        CardDefinitionDSL::from_json(&bytes),
                        card["cardDefId"].as_str(),
                    ) {
                        (Ok(def), _) => defs.push(def),
                        // A well-formed card of another version or content is refused alone.
                        (
                            Err(
                                e @ (CardDefinitionError::Version(_)
                                | CardDefinitionError::HashMismatch { .. }),
                            ),
                            Some(id),
                        ) => refused.push(RegistrationIssue {
                            card_def_id: id.to_owned(),
                            reason: e.to_string(),
                        }),
                        (Err(e), _) => return Err(err(e)),
                    }
                }
                let mut report = e.register_card_definitions(defs);
                report.rejected.extend(refused);
                Ok(json!(report))
            }
            ("configureCardDatabase", [options]) => {
                let options: ImportOptions = decode(options.clone())?;
                let import = self.import.as_mut().ok_or("no card database import")?;
                if let Some(receipt) = &options.receipt {
                    import.database.use_receipt(receipt);
                }
                if let Some(threads) = options.threads {
                    import.database.use_threads(threads, crew);
                }
                import.omit_accepted = options.omit_accepted;
                Ok(progress(import))
            }
            ("continueCardDatabase", [budget]) => self.import(decode(budget.clone())?),
            ("cancelCardDatabase", []) => {
                self.import = None;
                Ok(Value::Null)
            }
            ("getCardDefinition", [Value::String(id)]) => Ok(json!(e.engine().card_definition(id))),
            ("getCardCatalog", []) => Ok(catalog(e.engine().card_definitions())),
            ("registerCardOverrides", [changes]) => e
                .register_card_overrides(decode(changes.clone())?)
                .map(|r| json!(r))
                .map_err(err),
            ("getCardSupportReport", [] | [_]) => {
                let filter = a.first().filter(|v| !v.is_null());
                if let Some(f) = filter
                    && (!f.is_object()
                        || f.as_object()
                            .is_some_and(|x| x.keys().any(|k| k != "cardDefId" && k != "status")))
                {
                    return Err("invalid support filter".into());
                }
                let engine = e.engine();
                let one = filter.and_then(|f| f.get("cardDefId"));
                let mut report = match one {
                    Some(id) => json!(
                        id.as_str()
                            .and_then(|id| engine.card_support(id))
                            .as_slice()
                    ),
                    None => json!(engine.get_card_support_report()),
                };
                if let (Some(list), Some(f)) =
                    (report.as_array_mut(), filter.and_then(Value::as_object))
                {
                    list.retain(|row| f.iter().all(|(key, v)| row.get(key) == Some(v)));
                }
                Ok(report)
            }
            ("validateDeck", [deck, format]) => Ok(json!(
                e.validate_deck(&decode(deck.clone())?, &decode(format.clone())?)
            )),
            ("createMatch", [cfg, seed]) => {
                let cfg: Config = decode(cfg.clone())?;
                let config = MatchConfig {
                    format: cfg.format,
                    decks: cfg.decks,
                    starting_player: cfg.starting_player.as_ref().map(player).transpose()?,
                };
                e.create_match(config, decode(seed.clone())?)
                    .map(|s| json!(s.0))
                    .map_err(err)
            }
            ("forkMatch", [s] | [s, _]) => e
                .fork_match(session(s)?, fork_options(a.get(1))?)
                .map(|id| json!(id.0))
                .map_err(err),
            ("getDomainEvents", [s, p]) => e
                .get_domain_events(session(s)?, viewer(p)?)
                .map(|v| json!(v))
                .map_err(err),
            ("choiceAdvice", [s, p, request]) => {
                let request = RequestId::new(request.as_u64().ok_or("invalid request id")?);
                let advice = e
                    .engine()
                    .choice_advice(session(s)?, player(p)?, request)
                    .map_err(err)?;
                Ok(json!({
                    "passWindow": advice.pass_window.map(|window| window.as_str()),
                    "payment": advice.payment,
                    "canMulligan": advice.can_mulligan,
                    "shown": advice.shown.iter()
                        .map(|c| json!({"zone": c.zone, "card": c.card}))
                        .collect::<Vec<_>>(),
                }))
            }
            ("demoStack", [s, p]) => e.engine().demo_stack(session(s)?, viewer(p)?).map_err(err),
            ("getPlayerView", [s, p]) => e
                .get_player_view(session(s)?, viewer(p)?)
                .map(|v| json!(v))
                .map_err(err),
            ("getOmniscientState", [s]) => e
                .get_omniscient_state(session(s)?)
                .map(|v| json!(v))
                .map_err(err),
            ("getPendingChoice", [s]) => e
                .get_pending_choice(session(s)?)
                .map(|q| json!(q.as_ref().map(choice::request)))
                .map_err(err),
            ("getGameOver", [s]) => e
                .engine()
                .game_over(session(s)?)
                .map(|g| json!(g.as_ref().map(over)))
                .map_err(err),
            ("getPlayers", [s]) => e
                .engine()
                .players(session(s)?)
                .map(|ps| json!(ps.iter().map(|p| p.get()).collect::<Vec<_>>()))
                .map_err(err),
            ("submitAction", [s, p, act]) => e
                .submit_action(session(s)?, player(p)?, action(act.clone())?)
                .map(step)
                .map_err(err),
            ("submitTimeout", [s, p]) => e
                .submit_timeout(session(s)?, player(p)?)
                .map(step)
                .map_err(err),
            ("concede", [s, p]) => e.concede(session(s)?, player(p)?).map(step).map_err(err),
            ("setPlayerYields", [s, p, y]) => e
                .set_player_yields(session(s)?, player(p)?, decode(y.clone())?)
                .map(|_| Value::Null)
                .map_err(err),
            ("botStep", [s, seed]) => self.bot_step(session(s)?, decode(seed.clone())?, false),
            ("demoBotStep", [s, seed]) => self.bot_step(session(s)?, decode(seed.clone())?, true),
            ("inspectObject", [s, o] | [s, o, _]) => {
                let object = o
                    .as_u64()
                    .or_else(|| o.as_str()?.strip_prefix("OBJ_")?.parse().ok())
                    .ok_or("invalid object id")?;
                let who = a
                    .get(2)
                    .map(viewer)
                    .transpose()?
                    .unwrap_or(Viewer::Spectator);
                e.engine()
                    .inspect_object(session(s)?, ObjectId::new(object), who)
                    .map(|v| json!(v))
                    .map_err(err)
            }
            ("explainLegality", [s, p, answer]) => e
                .engine()
                .explain_legality(session(s)?, player(p)?, &action(answer.clone())?)
                .map(|v| json!(v))
                .map_err(err),
            ("previewAutoTap", [s, p, mana]) => e
                .engine()
                .preview_auto_tap(session(s)?, player(p)?, &cost(mana)?)
                .map(|plans| Value::Array(plans.iter().map(solution).collect()))
                .map_err(err),
            ("proposeShortcut", [s, p, proposal]) => {
                let (s, p) = (session(s)?, player(p)?);
                match shortcut(proposal)? {
                    (sequence, None) => e.propose_shortcut(s, p, sequence),
                    (sequence, Some(until)) => e.propose_shortcut_until(s, p, sequence, until),
                }
                .map(step)
                .map_err(err)
            }
            ("executeSandboxCommand", [s, request]) => e
                .execute_sandbox_command(session(s)?, &decode(request.clone())?)
                .map(step)
                .map_err(err),
            _ => Err(format!("unknown method or invalid argument list: {method}")),
        }
    }
}

#[cfg(test)]
mod tests;
