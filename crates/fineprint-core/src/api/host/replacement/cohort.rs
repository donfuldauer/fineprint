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

/// The filter for the first time in a turn that a player would create tokens.
const FIRST_THIS_TURN: &str = "firstThisTurn";

/// The token kinds of a replacement, each with its number. Only a replacement of the original
/// tokens states more than one kind ("instead create one of each"), and one token of each.
fn templates(a: &ReplacementAbilityAST) -> Option<Vec<(&Instruction, u64)>> {
    let [ReplacementOp::Instead { instructions }] = a.replace_with.as_slice() else {
        return None;
    };
    let read = instructions
        .iter()
        .map(template)
        .collect::<Option<Vec<_>>>()?;
    let replaces = a
        .matcher
        .filters
        .as_ref()
        .is_some_and(|f| f.contains_key("replaceToken"));
    (read.len() == 1 || replaces && !read.is_empty() && read.iter().all(|(_, n)| *n == 1))
        .then_some(read)
}

/// Whether the player chooses one of the permanents of `of` as the replacement is applied.
fn chosen(of: &ObjectSelectorAST) -> bool {
    matches!(of, ObjectSelectorAST::Filter(f) if f.count.is_none()
        && f.zones.as_deref().is_none_or(|z| z == [fineprint_dsl::expr::Zone::Battlefield]))
}

fn template(instruction: &Instruction) -> Option<(&Instruction, u64)> {
    let n = match instruction {
        Instruction::CreatePredefinedToken { count: None, .. } => 1,
        Instruction::CreatePredefinedToken {
            count: Some(Literal(n)),
            ..
        }
        | Instruction::CreateCopyToken {
            of: ObjectSelectorAST::Ref(ReferenceAST::Equipped | ReferenceAST::Enchanted),
            count: Some(Literal(n @ 1)),
            except: None,
        }
        | Instruction::CreateToken {
            token: TokenSource::Inline(_),
            count: Literal(n),
            controller: None,
            modifiers: None,
        } if *n > 0 => *n as u64,
        Instruction::CreateCopyToken {
            of,
            count: Some(Literal(1)),
            except: None,
        } if chosen(of) => 1,
        _ => return None,
    };
    Some((instruction, n))
}

/// What the tokens become copies of, if `a` replaces tokens by copies of what it is attached to.
fn copied(a: &ReplacementAbilityAST) -> Option<&ObjectSelectorAST> {
    match templates(a)?.as_slice() {
        [(Instruction::CreateCopyToken { of, .. }, _)] => Some(of),
        _ => None,
    }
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
    let copies = templates(a).is_some_and(|t| {
        t.iter()
            .any(|(made, _)| matches!(made, Instruction::CreateCopyToken { .. }))
    });
    extra != replace
        && (!replace || !fields.contains_key("perToken"))
        && (!copies || replace && copied(a).is_some() && !fields.contains_key("templateSubtype"))
        && (replace || !fields.contains_key(FIRST_THIS_TURN))
        && a.matcher.event == EventKind::TokenCreated
        && fields.iter().all(|(k, v)| {
            matches!(
                (k.as_str(), v),
                (
                    "extraToken"
                        | "replaceToken"
                        | "perToken"
                        | "creature"
                        | "artifact"
                        | "templateSubtype"
                        | FIRST_THIS_TURN,
                    Field::Bool(true)
                )
            ) || matches!((k.as_str(),v),("tokenSubtype",Field::Name(s)) if !s.is_empty())
        })
        && templates(a).is_some_and(|t| t[0].1 == 1 || (extra && !fields.contains_key("perToken")))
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
    // Whatever the player did with it, only the first creation of tokens in the turn counts.
    if rule.filter(FIRST_THIS_TURN).is_some()
        && w.events.history().query(&crate::events::HistoryQuery {
            stat: crate::events::HistoryStat::TokensCreated,
            player: Some(p),
            scope: crate::events::HistoryScope::Turn(w.game.turn().turn_number()),
        }) > 0
    {
        return false;
    }
    if copied(&rule.ability).is_some() && w.copied_host(rule).is_none() {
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
        && (rule.filter("templateSubtype").is_none()
            || templates(&rule.ability)
                .into_iter()
                .flatten()
                .any(|(made, _)| {
                    matches!(made, Instruction::CreatePredefinedToken { kind, .. }
                    if w.vocabulary.token(kind).is_some_and(|desc| {
                        desc.faces.iter().flat_map(|f| &f.subtypes).any(|s| face.subtypes.contains(s))
                    }))
                }))
}

impl World {
    /// The permanent that the tokens of `rule` are copies of, if there is one now.
    fn copied_host(&self, rule: &Rule) -> Option<ObjectId> {
        let ctx = self.linked_context(rule.controller, rule.source);
        let of = copied(&rule.ability)?;
        let found = crate::interp::select_objects(self, &ctx, of).ok()?;
        match found.items[..] {
            [host] => Some(host),
            [host, ..] if chosen(of) => Some(host),
            _ => None,
        }
    }

    /// The permanent that the tokens of `rule` become copies of: `p` chooses it if the rule names
    /// more than one.
    fn choose_host(
        &mut self,
        choices: &mut ChoiceContext<'_>,
        rule: &Rule,
        p: PlayerId,
    ) -> Result<Option<ObjectId>, Interrupt> {
        let Some(of) = copied(&rule.ability).filter(|of| chosen(of)) else {
            return Ok(self.copied_host(rule));
        };
        let ctx = self.linked_context(rule.controller, rule.source);
        let candidates = crate::interp::select_objects(self, &ctx, of)
            .map_err(|e| failure(format!("copied permanent: {e:?}")))?
            .items;
        let choice = crate::effects::ObjectChoice {
            spec: None,
            default_chooser: p,
            candidates,
            min: 1,
            max: 1,
            cr: "CR 614.1",
        };
        let picked = crate::effects::choose_objects(self, choices, &ctx, choice)?;
        Ok(picked.first().copied())
    }

    fn template_card(
        &self,
        instruction: &Instruction,
    ) -> Result<fineprint_dsl::card::CardDefinitionDSL, Interrupt> {
        Ok(match instruction {
            Instruction::CreatePredefinedToken { kind, .. } => {
                let desc = self
                    .vocabulary
                    .token(kind)
                    .ok_or_else(|| unsupported("extra token kind"))?;
                super::super::tokens::token_card(&crate::effects::token_spec_from_vocabulary(desc))?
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
        })
    }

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
                let Some(kinds) = templates(&rule.ability) else {
                    return Err(unsupported("extra token template"));
                };
                let replace = rule.filter("replaceToken").is_some();
                let n = kinds[0].1;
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
                if let Some(host) = self.choose_host(choices, rule, p)? {
                    for i in 0..events.len() {
                        if !applies(self, rule, p, &events[i]) {
                            continue;
                        }
                        // CR 707.2. Each token is a copy as the permanent is now.
                        let made = crate::effects::TokenHost::copy_token_card(self, host, &[])?;
                        let Some(card) = made else { continue };
                        let applied = events[i].applied_effects().clone();
                        events[i] = EventInstance::new(GameEvent::CreateToken {
                            owner: p,
                            controller: None,
                            card,
                        })
                        .with_applied(applied);
                    }
                    continue;
                }
                let defs = kinds
                    .iter()
                    .map(|(instruction, _)| self.template_card(instruction))
                    .collect::<Result<Vec<_>, _>>()?;
                if replace {
                    // Keep multiplicity after earlier doublers. The new
                    // identity cannot inherit the original's copy link.
                    let met: Vec<_> = (0..events.len())
                        .filter(|&i| applies(self, rule, p, &events[i]))
                        .collect();
                    let more = met
                        .iter()
                        .fold(0u64, |sum, &i| sum.saturating_add(counts[i]));
                    total = total.saturating_add(more.saturating_mul(defs.len() as u64 - 1));
                    limit(total)?;
                    self.check_objects(total as usize)?;
                    for i in met {
                        let applied = events[i].applied_effects().clone();
                        for (kind, def) in defs.iter().enumerate() {
                            let card = self.issue_token(def.clone())?;
                            let made = EventInstance::new(GameEvent::CreateToken {
                                owner: p,
                                controller: None,
                                card,
                            })
                            .with_applied(applied.clone());
                            if kind == 0 {
                                events[i] = made;
                            } else {
                                events.push(made);
                                counts.push(counts[i]);
                            }
                        }
                    }
                }
                for _ in 0..n {
                    let card = self.issue_token(defs[0].clone())?;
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
