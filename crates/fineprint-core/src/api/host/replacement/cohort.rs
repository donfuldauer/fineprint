// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! CR 111.2, 614.5, 616.1. A replacement creating additional tokens changes
//! one creation event for a player, regardless of the number of tokens.
//! Later replacements see the entire resulting cohort, including new types.
use super::*;
use crate::choice::{WorkLimit, WorkLimitKind};
use fineprint_dsl::effect::{Instruction, TokenSource};
use fineprint_dsl::expr::ValueExpressionAST::Literal;

fn template(a: &ReplacementAbilityAST) -> Option<(&Instruction, u64)> {
    let [ReplacementOp::Instead { instructions }] = a.replace_with.as_slice() else {
        return None;
    };
    let [instruction] = instructions.as_slice() else {
        return None;
    };
    let n = match instruction {
        Instruction::CreatePredefinedToken { count: None, .. } => 1,
        Instruction::CreatePredefinedToken {
            count: Some(Literal(n)),
            ..
        }
        | Instruction::CreateToken {
            token: TokenSource::Inline(_),
            count: Literal(n),
            controller: None,
            modifiers: None,
        } if *n > 0 => *n as u64,
        _ => return None,
    };
    Some((instruction, n))
}

impl Rule {
    pub(super) fn token_template(&self) -> bool {
        self.filter("extraToken").is_some() || self.filter("replaceToken").is_some()
    }
}

pub(in crate::api::host) fn valid_extra_tokens(a: &ReplacementAbilityAST) -> bool {
    let Some(fields) = &a.matcher.filters else {
        return true;
    };
    let extra = fields.contains_key("extraToken");
    let replace = fields.contains_key("replaceToken");
    if !extra && !replace {
        return true;
    }
    extra != replace
        && (!replace || !fields.contains_key("perToken"))
        && a.matcher.event == EventKind::TokenCreated
        && fields.iter().all(|(k, v)| {
            matches!(
                (k.as_str(), v),
                (
                    "extraToken" | "replaceToken" | "perToken" | "creature" | "artifact",
                    Field::Bool(true)
                )
            ) || matches!((k.as_str(),v),("tokenSubtype",Field::Name(s)) if !s.is_empty())
        })
        && template(a).is_some_and(|(_, n)| n == 1 || (extra && !fields.contains_key("perToken")))
}

fn limit(total: u64) -> Result<(), Interrupt> {
    let max = crate::effects::MAX_REPEATED_EVENTS as u64;
    if total > max {
        return Err(WorkLimit::new(WorkLimitKind::TokenCount, total, max)
            .of_instruction("CREATE_TOKEN")
            .into());
    }
    Ok(())
}

fn applies(w: &World, rule: &Rule, p: PlayerId, ev: &EventInstance) -> bool {
    let GameEvent::CreateToken {
        card,
        controller,
        owner,
    } = ev.event()
    else {
        return false;
    };
    if controller.unwrap_or(*owner) != p
        || (rule.filter("effect").is_some()
            && w.play.hooks.current.is_none()
            && ev.applied_effects().is_empty())
    {
        return false;
    }
    let back = w
        .play
        .hooks
        .token_copies
        .get(card)
        .is_some_and(|(_, back)| *back);
    let Some(face) = w
        .defs
        .get(card)
        .and_then(|d| d.faces.get(usize::from(back)))
    else {
        return false;
    };
    (rule.filter("creature").is_none() || face.card_types.iter().any(|t| t == "Creature"))
        && (rule.filter("artifact").is_none() || face.card_types.iter().any(|t| t == "Artifact"))
        && match rule.filter("tokenSubtype") {
            None => true,
            Some(Field::Name(name)) => face.subtypes.contains(name),
            _ => false,
        }
}

impl World {
    pub(super) fn extra_cohort(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        batch: EventBatch,
        rules: &[Rule],
    ) -> Result<(EventBatch, Vec<u64>), Interrupt> {
        let mut events = batch.events().to_vec();
        let mut counts = vec![1u64; events.len()];
        let mut players = Vec::new();
        let mut total = 0u64;
        for ev in &events {
            if let GameEvent::CreateToken {
                owner, controller, ..
            } = ev.event()
            {
                total += 1;
                let p = controller.unwrap_or(*owner);
                if !players.contains(&p) {
                    players.push(p);
                }
            }
        }
        limit(total)?;
        for p in players {
            let mut pool = rules
                .iter()
                .filter(|r| r.matches_player(self, p))
                .collect::<Vec<_>>();
            loop {
                let eligible = pool
                    .iter()
                    .copied()
                    .filter(|r| events.iter().any(|ev| applies(self, r, p, ev)))
                    .collect::<Vec<_>>();
                let Some(first) = eligible.first() else {
                    break;
                };
                let Some(sample) = events.iter().find(|ev| applies(self, first, p, ev)) else {
                    break;
                };
                let Some((rule, accepted)) = select(self, choices, p, sample.event(), eligible)?
                else {
                    break;
                };
                pool.retain(|r| !std::ptr::eq(*r, rule));
                if !accepted {
                    continue;
                }
                if let Some(Field::Int(n)) = rule.field("multiply") {
                    for (ev, count) in events.iter().zip(&mut counts) {
                        if applies(self, rule, p, ev) && *n > 1 {
                            let next = count.saturating_mul(*n as u64);
                            total = total.saturating_add(next - *count);
                            limit(total)?;
                            *count = next;
                        }
                    }
                    continue;
                }
                let Some((instruction, n)) = template(&rule.ability) else {
                    return Err(unsupported("extra token template"));
                };
                let replace = rule.filter("replaceToken").is_some();
                let n = if replace {
                    0
                } else if rule.filter("perToken").is_some() {
                    events
                        .iter()
                        .zip(&counts)
                        .filter(|(ev, _)| applies(self, rule, p, ev))
                        .map(|(_, n)| *n)
                        .sum()
                } else {
                    n
                };
                total = total.saturating_add(n);
                limit(total)?;
                self.check_objects(total as usize)?;
                let def = match instruction {
                    Instruction::CreatePredefinedToken { kind, .. } => {
                        let desc = self
                            .vocabulary
                            .token(kind)
                            .ok_or_else(|| unsupported("extra token kind"))?;
                        super::super::tokens::token_card(
                            &crate::effects::token_spec_from_vocabulary(desc),
                        )?
                    }
                    Instruction::CreateToken {
                        token: TokenSource::Inline(map),
                        ..
                    } => {
                        let (spec, abilities) = crate::effects::inline_template(map, |_| {
                            Err(unsupported("variable extra token"))
                        })?;
                        super::super::tokens::compiled_token_card(&spec, &abilities)?
                    }
                    _ => return Err(unsupported("extra token operation")),
                };
                if replace {
                    // Keep multiplicity after earlier doublers. The new
                    // identity cannot inherit the original's copy link.
                    for ev in events.iter_mut() {
                        if applies(self, rule, p, ev) {
                            let card = self.issue_token(def.clone())?;
                            *ev = EventInstance::new(GameEvent::CreateToken {
                                owner: p,
                                controller: None,
                                card,
                            })
                            .with_applied(ev.applied_effects().clone());
                        }
                    }
                }
                for _ in 0..n {
                    let card = self.issue_token(def.clone())?;
                    events.push(EventInstance::new(GameEvent::CreateToken {
                        owner: p,
                        controller: None,
                        card,
                    }));
                    counts.push(1);
                }
            }
        }
        Ok((EventBatch::new(events), counts))
    }
}
