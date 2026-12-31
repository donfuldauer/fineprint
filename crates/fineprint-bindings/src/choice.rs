// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Host-only choice data. Never broadcast the pending request to non-choosers.
use fineprint_base::ids::ObjectId;
use fineprint_core::choice::{
    AllowedValues, ChoiceOption, ChoiceOptions, ChoicePayload as P, ChoiceTarget,
    PendingChoiceRequest, ValidatorRule as V,
};
use serde_json::{Value, json};

fn target(t: &ChoiceTarget) -> Value {
    match t {
        ChoiceTarget::Object(o) => json!({"object":o.get()}),
        ChoiceTarget::Player(p) => json!({"player":p.get()}),
    }
}
fn ids(objects: &[ObjectId]) -> Vec<u64> {
    objects.iter().map(|o| o.get()).collect()
}
fn recipients(r: &[(ChoiceTarget, u64)]) -> Vec<(Value, u64)> {
    r.iter().map(|(t, n)| (target(t), *n)).collect()
}
fn options(o: &ChoiceOptions) -> Value {
    match o {
        ChoiceOptions::Enumerated(xs) => json!({"enumerated":xs.iter().map(|item|match item {
            ChoiceOption::Object(o)=>json!({"object":o.get()}),
            ChoiceOption::Player(p)=>json!({"player":p.get()}),
            ChoiceOption::Text(s)=>json!({"text":s}),
            ChoiceOption::Number(n)=>json!({"number":n}),
            ChoiceOption::Mode(n)=>json!({"mode":n}),
            ChoiceOption::Yes=>json!("yes"),
            ChoiceOption::No=>json!("no"),
        }).collect::<Vec<_>>()}),
        ChoiceOptions::Validator(c) => {
            let rule = match &c.rule {
                V::Modes {
                    count,
                    repeats_allowed,
                } => json!({"modes":{"count":count,"repeatsAllowed":repeats_allowed}}),
                V::OneOf { values } => json!({"oneOf":values}),
                V::OneOfPlayers { players } => {
                    json!({"oneOfPlayers":players.iter().map(|p| p.get()).collect::<Vec<_>>()})
                }
                V::IntegerRange => json!("integerRange"),
                V::Permutation { items } => json!({"permutation":ids(items)}),
                V::Division {
                    total,
                    recipients: r,
                } => json!({"division":{"total":total,"recipients":recipients(r)}}),
                V::TotalPower { minimum, powers } => json!({"totalPower":{
                    "minimum":minimum,
                    "powers":powers.iter().map(|(id,power)|(id.get(),*power)).collect::<Vec<_>>()
                }}),
                V::Subset { candidates } => json!({"subset":ids(candidates)}),
                V::CardName { max_bytes } => json!({"cardName":{"maxBytes":max_bytes}}),
                V::Payload => json!("payload"),
            };
            json!({"validator":{"min":c.min,"max":c.max,"rule":rule}})
        }
    }
}

pub(super) fn request(q: &PendingChoiceRequest) -> Value {
    let payload = match &q.payload {
        P::PriorityAction {
            can_pass,
            can_propose_shortcut,
            actions,
        } => {
            json!({"canPass":can_pass,"canProposeShortcut":can_propose_shortcut,"actions":actions})
        }
        P::ChooseModes {
            labels,
            repeats_allowed,
            mode_costs,
        } => json!({"labels":labels,"repeatsAllowed":repeats_allowed,"modeCosts":mode_costs}),
        P::ChooseCostsAndX {
            alternative_costs,
            additional_costs,
            x_range,
            symbol_slots,
            harmonize_candidates,
        } => {
            json!({"alternativeCosts":alternative_costs,"additionalCosts":additional_costs,"xRange":x_range,"symbolSlots":symbol_slots,"harmonizeCandidates":ids(harmonize_candidates)})
        }
        P::ChooseTargets {
            slots,
            may_keep_illegal,
        } => {
            json!({"mayKeepIllegal":may_keep_illegal,"slots":slots.iter().map(|s|{
                let mut slot=json!({"min":s.min,"max":s.max,"legal":s.legal.iter().map(target).collect::<Vec<_>>(),"current":s.current.iter().map(target).collect::<Vec<_>>() });
                use fineprint_core::choice::TargetConstraint;
                match &s.constraint {
                    Some(TargetConstraint::Group(kind)) => slot["group"]=json!(kind),
                    Some(TargetConstraint::Total{metric,max,values}) => {
                        slot["total"]=json!({"metric":metric,"max":max,"values":values.iter().map(|(t,n)|
                            json!({"target":target(t),"value":n})).collect::<Vec<_>>()});
                    }
                    Some(TargetConstraint::Includes(some)) => {
                        slot["includes"]=json!(some.iter().map(target).collect::<Vec<_>>());
                    }
                    None => {}
                }
                if let Some(previous)=s.previous {
                    slot["previous"] = json!(previous);
                }
                if s.distinct_groups {
                    slot["distinctGroups"] = json!(true);
                }
                if !s.groups.is_empty() {
                    slot["groups"]=json!(s.groups.iter().map(|g|g.iter().map(target).collect::<Vec<_>>()).collect::<Vec<_>>());
                }
                slot
            }).collect::<Vec<_>>()})
        }
        P::DivideValue {
            total,
            recipients: r,
        } => json!({"total":total,"recipients":recipients(r)}),
        P::PayManaAndCosts {
            locked_total,
            methods,
            mana_abilities,
            auto_pay,
            optional,
            cancellable,
        } => {
            json!({"lockedTotal":locked_total,"methods":methods.iter().map(|(n,o)|(n,ids(o))).collect::<Vec<_>>(),"manaAbilities":mana_abilities.iter().map(|(o,n)|(o.get(),n)).collect::<Vec<_>>(),"autoPay":auto_pay,"optional":optional,"cancellable":cancellable})
        }
        P::DeclareAttackers {
            attackers,
            max_requirements,
        } => {
            json!({"maxRequirements":max_requirements,"attackers":attackers.iter().map(|(o,t)|(o.get(),t.iter().map(target).collect::<Vec<_>>())).collect::<Vec<_>>()})
        }
        P::DeclareBlockers { blockers } => {
            json!({"blockers":blockers.iter().map(|(o,t,n)|(o.get(),ids(t),n)).collect::<Vec<_>>()})
        }
        P::OrderSimultaneousTriggers { triggers } => json!({"triggers":triggers}),
        P::ChooseOptionalTrigger { description } => json!({"description":description}),
        P::ChooseReplacementEffect { event, effects } => json!({"event":event,"effects":effects}),
        P::SelectObjectsFromZone { candidates } => json!({"candidates":ids(candidates)}),
        P::OrderCards {
            cards,
            destinations,
        } => {
            json!({"cards":ids(cards),"destinations":destinations.iter().map(|d|format!("{d:?}")).collect::<Vec<_>>()})
        }
        P::ChoosePlayer { players } => {
            json!({"players":players.iter().map(|p|p.get()).collect::<Vec<_>>()})
        }
        P::ChooseOptionOrValue {
            option_type,
            allowed,
        } => {
            json!({"optionType":option_type,"allowed":match allowed {AllowedValues::Range=>Value::Null, AllowedValues::Texts(t)=>json!(t)}})
        }
        P::ChooseCardName => json!({}),
        P::ChooseUntapSet { permanents } => json!({"permanents":ids(permanents)}),
        P::ShortcutResponse { sequence, until } => {
            let mut out = json!({"sequence":sequence});
            if let Some(until) = until {
                out["until"] = json!(until);
            }
            out
        }
        P::MulliganDecision {
            hand,
            mulligans_taken,
            to_bottom,
        } => json!({"hand":ids(hand),"mulligansTaken":mulligans_taken,"toBottom":to_bottom}),
        P::PregameAction { eligible } => json!({"eligible":ids(eligible)}),
    };
    json!({"requestId":q.request_id.get(),"chooser":q.chooser.get(),"choiceType":q.choice_type.as_str(),
        "reason":{"cr":q.reason.cr,"source":q.reason.source.map(|o|o.get())},
        "min":q.min,"max":q.max,"hidden":q.hidden,"revealTo":q.reveal_to.iter().map(|p|p.get()).collect::<Vec<_>>(),
        "defaultOnTimeout":q.default_on_timeout,"options":options(&q.options),"payload":payload})
}

// REQ-NET-003, CR 702.194a. Numeric wire IDs retain their signed power.
#[test]
fn teamwork_power_menu() {
    use fineprint_core::choice::ValidatorContract;
    let menu = ChoiceOptions::Validator(ValidatorContract {
        min: 1,
        max: 2,
        rule: V::TotalPower {
            minimum: 3,
            powers: vec![(ObjectId::new(21), 4), (ObjectId::new(22), -1)],
        },
    });
    assert_eq!(
        options(&menu),
        json!({"validator":{"min":1,"max":2,"rule":{"totalPower":{"minimum":3,"powers":[[21,4],[22,-1]]}}}})
    );
}
