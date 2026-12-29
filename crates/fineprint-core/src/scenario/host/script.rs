// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
use super::*;
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Initial {
    repeat: Option<Repeat>,
    shortcut: Option<Shortcut>,
    damage: BTreeMap<String, i64>,
    deathtouch: Vec<String>,
    empty_draw: Vec<String>,
    tokens: Vec<String>,
    prepared: BTreeMap<String, String>,
    card_copies: Vec<String>,
    spell_copies: Vec<String>,
    counter_limits: BTreeMap<String, BTreeMap<String, i64>>,
    final_chapter: BTreeMap<String, i64>,
    bottommost: Vec<String>,
    protectors: BTreeMap<String, String>,
    events: Vec<SetupEvent>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum SetupEvent {
    Attach {
        attachment: String,
        target: String,
    },
    Unattach(String),
    Leave(String),
    Merge {
        component: String,
        onto: String,
        under: bool,
    },
    Meld {
        object: String,
        partner: String,
    },
}

fn object(w: &World, n: &str) -> Result<ObjectId, String> {
    w.zones
        .all_object_ids()
        .into_iter()
        .find(|&id| w.object_name_in(&w.zones, id).as_deref() == Some(n))
        .ok_or_else(|| format!("unknown object {n}"))
}
fn player(w: &World, n: &str) -> Result<PlayerId, String> {
    w.player_names
        .iter()
        .find_map(|(&p, name)| (name == n).then_some(p))
        .ok_or_else(|| format!("unknown player {n}"))
}

pub(super) fn initialize(w: &mut World, value: &Value) -> Result<(), String> {
    let mut fields = value.clone();
    fields
        .as_object_mut()
        .ok_or("expected SETUP")?
        .remove("type");
    let init: Initial = serde_json::from_value(fields).map_err(|e| e.to_string())?;
    if let Some(repeat) = init.repeat {
        let source = object(w, &repeat.source)?;
        if w.permanents.get(source).is_none() || repeat.count == Some(0) || !w.stack_is_empty() {
            return Err(
                "repeat requires a battlefield source, positive count and empty stack".into(),
            );
        }
        w.chain = Some(Chain {
            source,
            entry: Some(w.ids.issue().map_err(|e| e.to_string())?),
            remaining: repeat.count,
            unless: repeat.unless,
            config: crate::loops::LoopConfig::new(
                repeat.k_max.unwrap_or(crate::loops::DEFAULT_K_MAX),
            )
            .map_err(|e| e.to_string())?,
        });
    }
    if let Some(s) = init.shortcut {
        let p = player(w, &s.proposer)?;
        if !(1..=256).contains(&s.passes) || w.game.turn().active_player() != Some(p) {
            return Err("invalid shortcut proposer or length".into());
        }
        w.shortcut = Some((p, s.passes));
    }
    for (name, amount) in init.damage {
        if amount <= 0 {
            return Err("damage must be positive".into());
        }
        let id = object(w, &name)?;
        w.events.markers_mut().set_damage(id, amount);
    }
    for name in init.deathtouch {
        let id = object(w, &name)?;
        w.sba_env.deathtouch.insert(id);
    }
    for name in init.tokens {
        let card = w
            .zones
            .object(object(w, &name)?)
            .ok_or("missing token")?
            .card;
        w.events.markers_mut().mark_token(card);
    }
    for (copy, source) in init.prepared {
        let exile = object(w, &copy)?;
        let source = object(w, &source)?;
        let record = w.zones.object(exile).ok_or("missing prepared card")?;
        if record.zone != ZoneId::Exile {
            return Err("prepared copy must start in exile".into());
        }
        w.permanents
            .set_designation(
                source,
                crate::layouts::PREPARED_DESIGNATION,
                DesignationValue::Flag,
            )
            .map_err(|e| e.to_string())?;
        w.events
            .markers_mut()
            .mark_prepared_copy(record.card, exile, source);
    }
    for name in init.card_copies {
        let id = object(w, &name)?;
        let card = w.zones.object(id).ok_or("missing copy")?.card;
        w.events.markers_mut().mark_card_copy(card);
    }
    for name in init.spell_copies {
        let id = object(w, &name)?;
        let card = w.zones.object(id).ok_or("missing copy")?.card;
        w.events.markers_mut().mark_spell_copy(card);
    }
    for (name, limits) in init.counter_limits {
        let id = object(w, &name)?;
        w.sba_env.counter_limits.insert(id, limits);
    }
    for (name, n) in init.final_chapter {
        let id = object(w, &name)?;
        w.sba_env.saga_final_chapter.insert(id, n);
    }
    for name in init.bottommost {
        let id = object(w, &name)?;
        w.sba_env.bottommost_dungeons.insert(id);
    }
    for (name, p) in init.protectors {
        let id = object(w, &name)?;
        let p = player(w, &p)?;
        w.sba_env.battle_protectors.insert(id, p);
    }
    for name in init.empty_draw {
        let player = player(w, &name)?;
        if !w.zones.contents(ZoneId::Library(player)).is_empty() {
            return Err("emptyDraw requires empty library".into());
        }
        w.with_context(|ctx| ctx.execute(GameEvent::Draw { player }))
            .map_err(|e| e.to_string())?;
    }
    for event in init.events {
        let event = match event {
            SetupEvent::Attach { attachment, target } => GameEvent::Attach {
                attachment: object(w, &attachment)?,
                target: player(w, &target)
                    .map(AttachTarget::Player)
                    .or_else(|_| object(w, &target).map(AttachTarget::Permanent))?,
            },
            SetupEvent::Unattach(name) => GameEvent::Unattach {
                attachment: object(w, &name)?,
            },
            SetupEvent::Merge {
                component,
                onto,
                under,
            } => {
                compose(
                    w,
                    object(w, &component)?,
                    crate::sandbox::PermanentMutation::Merge {
                        onto: object(w, &onto)?,
                        under,
                    },
                )?;
                continue;
            }
            SetupEvent::Meld {
                object: name,
                partner,
            } => {
                compose(
                    w,
                    object(w, &name)?,
                    crate::sandbox::PermanentMutation::Meld {
                        partner: object(w, &partner)?,
                    },
                )?;
                continue;
            }
            SetupEvent::Leave(name) => GameEvent::ZoneChange {
                object: object(w, &name)?,
                request: MoveRequest::new(ZoneKind::Graveyard),
                cause: ZoneChangeCause::Other,
            },
        };
        let before = w.zones.clone();
        let batch = crate::events::EventBatch::new(vec![event.into()]);
        let executed = w
            .with_context(|ctx| ctx.execute_batch(&batch))
            .map_err(|e| e.to_string())?;
        for e in &executed.events {
            // CR 704.5z, 613.7e: attached later than everything the setup declared.
            if let (GameEvent::Attach { attachment, .. }, Outcome::Attached { .. }) =
                (e.instance.event(), e.outcome)
            {
                let since = &mut w.sba_env.attachment_since;
                let latest = since.values().max().copied().unwrap_or(0);
                since.insert(*attachment, latest.saturating_add(1));
            }
        }
        w.journal_batch(&executed, &before);
        statics::refresh(w)?;
    }
    Ok(())
}

fn aliases(w: &World, key: &str, v: &mut Value) -> Result<(), String> {
    match v {
        Value::String(s) => match key {
            "player" => *v = json!(player(w, s)?.get()),
            "object" | "objects" | "harmonize" | "top" | "bottom" | "graveyard" | "blocks"
            | "attacks" | "methods" | "cards" => *v = json!(object(w, s)?.get()),
            _ => {}
        },
        Value::Array(a) => {
            for item in a {
                if key == "mana_abilities" {
                    if let Some(id) = item.get_mut(0) {
                        aliases(w, "object", id)?;
                    }
                } else {
                    aliases(w, key, item)?;
                }
            }
        }
        Value::Object(o) => {
            for (k, item) in o {
                aliases(w, k, item)?;
            }
        }
        _ => {}
    }
    Ok(())
}
pub(super) fn response(
    w: &World,
    t: &str,
    mut fields: serde_json::Map<String, Value>,
) -> Result<ChoiceResponse, String> {
    if !super::super::model::ANSWER_TYPES.contains(&t) {
        return Err(unsupported(format!("answer type {t}")));
    }
    fields.remove("type");
    if t == "SHORTEN"
        && let Some(index) = fields.remove("atIndex")
    {
        fields.insert("at_index".into(), index);
    }
    let mut tag = String::new();
    for (i, word) in t.split('_').enumerate() {
        let word = word.to_ascii_lowercase();
        if i > 0 && !word.is_empty() {
            tag.push_str(&word[..1].to_ascii_uppercase());
            tag.push_str(&word[1..]);
        } else {
            tag.push_str(&word);
        }
    }
    let mut payload = Value::Object(fields);
    aliases(w, "", &mut payload)?;
    let response: ChoiceResponse = serde_json::from_value(json!({(tag):payload}))
        .map_err(|e| unsupported(format!("answer type {t}: {e}")))?;
    if response.wire_name() != t {
        return Err("wrong answer type".into());
    }
    Ok(response)
}

fn compose(
    w: &mut World,
    id: ObjectId,
    mutation: crate::sandbox::PermanentMutation,
) -> Result<(), String> {
    use crate::sandbox::{SandboxCommand, SandboxComponents, SandboxHost, StateSandboxHost};
    let mut parts = SandboxComponents::new(w.game.clone());
    parts.zones = w.zones.clone();
    parts.permanents = w.permanents.clone();
    let mut host = StateSandboxHost::new(parts);
    host.apply(&SandboxCommand::MutatePermanent {
        object: id,
        mutations: vec![mutation],
    })
    .map_err(|e| e.to_string())?;
    w.zones = host.components().zones.clone();
    w.permanents = host.components().permanents.clone();
    statics::refresh(w)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Repeat {
    source: String,
    count: Option<u64>,
    #[serde(default)]
    unless: bool,
    k_max: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shortcut {
    proposer: String,
    passes: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Chain {
    pub source: ObjectId,
    pub entry: Option<ObjectId>,
    pub remaining: Option<u64>,
    pub unless: bool,
    pub config: crate::loops::LoopConfig,
}

fn request(
    w: &World,
    ch: &ChoiceContext<'_>,
    chooser: PlayerId,
    payload: ChoicePayload,
    default_on_timeout: ChoiceResponse,
    cr: &str,
) -> PendingChoiceRequest {
    use crate::choice::{ChoiceReason, ValidatorContract, ValidatorRule};
    PendingChoiceRequest {
        chooser,
        request_id: ch.next_request_id(),
        choice_type: default_on_timeout.choice_type(),
        reason: ChoiceReason {
            cr: cr.into(),
            source: w.chain.as_ref().map(|c| c.source),
        },
        min: 1,
        max: 1,
        hidden: false,
        reveal_to: w.game.turn_order().to_vec(),
        default_on_timeout,
        options: ChoiceOptions::Validator(ValidatorContract {
            min: 1,
            max: 1,
            rule: ValidatorRule::Payload,
        }),
        payload,
    }
}

// CR 733.6. The abstract ability reinstalls itself unless its controller
// takes the alternative. Each installation gets a fresh stack-object id.
pub(super) fn resolve_chain(w: &mut World, ch: &mut ChoiceContext<'_>) -> Result<(), Interrupt> {
    let c = w
        .chain
        .as_ref()
        .ok_or_else(|| interrupt("missing chain".into()))?;
    let player = w
        .permanents
        .get(c.source)
        .map(|p| p.controller())
        .ok_or_else(|| interrupt("missing source".into()))?;
    let broken = c.unless
        && ch.ask_related(
            request(
                w,
                ch,
                player,
                ChoicePayload::ChooseOptionalTrigger {
                    description: "Break chain".into(),
                },
                ChoiceResponse::No,
                "CR 733.6",
            ),
            true,
        )? == ChoiceResponse::Yes;
    let c = w
        .chain
        .as_mut()
        .ok_or_else(|| interrupt("missing chain".into()))?;
    c.remaining = c.remaining.map(|n| n.saturating_sub(1));
    if broken || c.remaining == Some(0) {
        c.entry = None;
        w.journal.push(ObservedEvent {
            event_type: "CHAIN_COMPLETE".into(),
            fields: BTreeMap::new(),
        });
    } else {
        c.entry = Some(w.ids.issue().map_err(|e| interrupt(e.to_string()))?);
    }
    Ok(())
}

// CR 733.2b. Expand only the agreed prefix through the ordinary priority driver.
pub(super) fn negotiate(
    w: &mut World,
    p: PlayerId,
    n: usize,
    ch: &mut ChoiceContext<'_>,
) -> Result<(), Interrupt> {
    use crate::loops::{
        ShortcutItem, ShortcutResponse, ShortcutRound, ShortcutStep, propose_shortcut,
    };
    let mut order = w.game.turn_order().to_vec();
    let seat = order
        .iter()
        .position(|&x| x == p)
        .ok_or_else(|| interrupt("invalid proposer".into()))?;
    order.rotate_left(seat);
    let steps = order
        .iter()
        .copied()
        .cycle()
        .take(n)
        .map(|player| {
            ShortcutItem::Step(ShortcutStep {
                player,
                choice: "PASS_PRIORITY".into(),
            })
        })
        .collect();
    let err = |e: crate::loops::ShortcutError| interrupt(e.to_string());
    let prop = propose_shortcut(p, steps, None).map_err(err)?;
    let mut round = ShortcutRound::new(prop, order).map_err(err)?;
    while let Some(player) = round.next_responder() {
        let mut payload = round.proposal().to_payload(256).map_err(err)?;
        if let ChoicePayload::ShortcutResponse { sequence, .. } = &mut payload {
            sequence.truncate(usize::try_from(round.current_end()).unwrap_or(n));
        }
        let (options, fallback) = shortcut_menu(&round, player);
        let mut offer = request(w, ch, player, payload, fallback, "CR 733.2b");
        offer.options = options;
        let response = ch.ask(offer)?;
        let answer = ShortcutResponse::try_from(&response).map_err(err)?;
        round.respond(player, answer).map_err(err)?;
    }
    ch.shortcut_passes = round.current_end();
    if ch.shortcut_passes < round.proposal().total_len() {
        w.journal.push(ObservedEvent {
            event_type: "SHORTCUT_SHORTENED".into(),
            fields: BTreeMap::from([("passes".into(), json!(ch.shortcut_passes))]),
        });
    }
    Ok(())
}

// CR 733.2b. Earlier responders may already have removed every step
// belonging to the next player. In that case only acceptance is legal.
fn shortcut_menu(
    round: &crate::loops::ShortcutRound,
    player: PlayerId,
) -> (ChoiceOptions, ChoiceResponse) {
    use crate::choice::ChoiceOption;
    let mut options = vec![ChoiceOption::Yes];
    let mut fallback = ChoiceResponse::Accept;
    for at_index in 0..round.current_end() {
        if round
            .proposal()
            .step_at(at_index)
            .is_some_and(|step| step.player == player)
        {
            if options.len() == 1 {
                fallback = ChoiceResponse::Shorten { at_index };
            }
            // Scenario shortcuts are bounded to 256 steps at setup.
            options.push(ChoiceOption::Number(
                i64::try_from(at_index).expect("bounded shortcut"),
            ));
        }
    }
    (ChoiceOptions::Enumerated(options), fallback)
}

// REQ-TEST-001, REQ-LOOP-001, CR 733.2b.
#[test]
fn scenario_shortcut_offers_only_remaining_responder_steps() {
    use crate::choice::ChoiceOption::{Number, Yes};
    use crate::loops::{
        ShortcutItem, ShortcutResponse, ShortcutRound, ShortcutStep, propose_shortcut,
    };
    let [a, b, c] = [1, 2, 3].map(PlayerId::new);
    let items = [a, b, c, a, b]
        .into_iter()
        .map(|player| {
            ShortcutItem::Step(ShortcutStep {
                player,
                choice: "PASS_PRIORITY".into(),
            })
        })
        .collect();
    let mut round =
        ShortcutRound::new(propose_shortcut(a, items, None).unwrap(), vec![a, b, c]).unwrap();
    let (menu, default) = shortcut_menu(&round, b);
    assert_eq!(
        menu,
        ChoiceOptions::Enumerated(vec![Yes, Number(1), Number(4)])
    );
    assert_eq!(default, ChoiceResponse::Shorten { at_index: 1 });
    assert!(
        round
            .respond(b, ShortcutResponse::Shorten { at_index: 0 })
            .is_err()
    );
    assert_eq!(round.next_responder(), Some(b));
    assert_eq!(round.current_end(), 5);
    round
        .respond(b, ShortcutResponse::try_from(&default).unwrap())
        .unwrap();
    assert_eq!(round.next_responder(), Some(c));
    let (menu, default) = shortcut_menu(&round, c);
    assert_eq!(menu, ChoiceOptions::Enumerated(vec![Yes]));
    assert_eq!(default, ChoiceResponse::Accept);
    round
        .respond(c, ShortcutResponse::try_from(&default).unwrap())
        .unwrap();
    assert_eq!(round.current_end(), 1);
    assert!(round.next_responder().is_none());
}
