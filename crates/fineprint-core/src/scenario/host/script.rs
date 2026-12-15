// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
use super::*;
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Initial {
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
