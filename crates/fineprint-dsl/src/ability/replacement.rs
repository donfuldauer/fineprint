// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Replacement pieces (REQ-DSL-009, SRS §14.4.4): what a replacement matches, what it does
//! instead, its 616.1b–d tier hint and its shield.

use std::collections::BTreeMap;

use serde::Serialize;
use serde::ser::{self, SerializeMap, Serializer};
use serde_json::Value;

use super::common::{check_non_empty, put_opt, vec_of};
use super::event::{EventKind, EventSubject, FilterValue, check_filters, filters_from};
use crate::choice::ChoiceSpec;
use crate::effect::Instruction;
use crate::expr::ValueExpressionAST;
use crate::expr::json::{
    AsMap, FromJson, JResult, Members, Obj, check_free_str, deserialize_via_from_json, free_str,
    ser_check, str_of, u32_of, wire_enum,
};

wire_enum! {
    /// A replacement's 616.1 tier hint (REQ-DSL-009), validated by the toolchain against
    /// 616.1b–d.
    TierHint {
        /// `CONTROL_ETB` (616.1b).
        ControlEtb => "CONTROL_ETB",
        /// `COPY_ETB` (616.1c).
        CopyEtb => "COPY_ETB",
        /// `BACK_FACE_ETB` (616.1d).
        BackFaceEtb => "BACK_FACE_ETB",
    }
}

/// What a replacement watches for (REQ-DSL-009): `{"event","filters"?,"affected"}`; `filters`
/// keys follow rule E5 as in [`super::EventMatcher`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplacementMatch {
    /// The event replaced.
    pub event: EventKind,
    /// Field tests (may be empty when present).
    pub filters: Option<BTreeMap<String, FilterValue>>,
    /// Whose event it is.
    pub affected: EventSubject,
}

impl ReplacementMatch {
    /// Checks the filter keys.
    fn check(&self) -> JResult<()> {
        match &self.filters {
            Some(f) => check_filters(f, "filters", true),
            None => Ok(()),
        }
    }
}

impl FromJson for ReplacementMatch {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "replacement match")?;
        let out = ReplacementMatch {
            event: EventKind::from_json(o.req("event")?)?,
            filters: o
                .opt("filters")?
                .map(|f| filters_from(f, "filters", true))
                .transpose()?,
            affected: EventSubject::from_json(o.req("affected")?)?,
        };
        o.finish()?;
        Ok(out)
    }
}

impl Members for ReplacementMatch {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        m.serialize_entry("event", &self.event)?;
        put_opt(m, "filters", self.filters.as_ref())?;
        m.serialize_entry("affected", &self.affected)
    }
}

impl Serialize for ReplacementMatch {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// What a replacement does instead (REQ-DSL-009): an object chosen by `op`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReplacementOp {
    /// CR 614.12, 616.1c, 707.5, 707.9. Choose a public object to copy as
    /// this permanent enters. The exceptions affect its copiable values.
    CopyEntry {
        /// The non-targeted battlefield or graveyard candidates.
        selector: Box<crate::expr::ObjectSelectorAST>,
        /// Copiable exceptions using the corresponding CREATE_COPY_TOKEN keys.
        except: Option<BTreeMap<String, Value>>,
        /// Abilities gained as part of the copy effect (CR 707.9a).
        grants: Vec<super::AbilityAST>,
        /// Additional entry counters, not copiable characteristics (CR 707.9e).
        /// Amounts are positive literals or the entering spell's X.
        entry_counters: Option<BTreeMap<String, ValueExpressionAST>>,
        /// The copy enters tapped (CR 707.9e).
        tapped: Option<bool>,
        /// What the copy also has if its values meet a condition (CR 707.9).
        conditional: Vec<CopyCondition>,
        /// `Some(true)`: it also enters with as many counters of each kind as the copied permanent
        /// has (JSON `copyCounters`).
        copy_counters: Option<bool>,
        /// Abilities that it gains until end of turn if it enters as a copy. They are no part of
        /// its copiable values (JSON `gainsThisTurn`).
        gains_this_turn: Vec<super::AbilityAST>,
        /// `Some(true)`: it is a copy until end of turn only (JSON `thisTurn`).
        this_turn: Option<bool>,
        /// `Some(true)`: it is a copy only until it is turned face down (JSON `untilFaceDown`).
        until_face_down: Option<bool>,
        /// More exceptions, if the entering object itself meets a condition as it enters (JSON
        /// `exceptIf`: `{"if", "except"}`, CR 707.9).
        except_if: Option<Box<(crate::expr::PredicateAST, BTreeMap<String, Value>)>>,
    },
    /// `ENTER_AS{forms}` (CR 614.1c, 614.12): the controller chooses one of the forms as this
    /// permanent enters. What the form changes belongs to its copiable values.
    EnterAs {
        /// Two or more forms with distinct names.
        forms: Vec<EntryForm>,
        /// `Some(true)`: chance picks the form instead (JSON `random`).
        random: Option<bool>,
        /// `Some(true)`: the controller flips a coin, heads for the first of two forms and
        /// tails for the second (CR 705.1, JSON `flipCoin`).
        flip_coin: Option<bool>,
    },
    /// `MODIFY_EVENT{set}`: overwrite event fields (non-empty).
    ModifyEvent {
        /// Field values written into the event.
        set: BTreeMap<String, FilterValue>,
    },
    /// `INSTEAD{instructions}` (non-empty).
    Instead {
        /// What happens instead.
        instructions: Vec<Instruction>,
    },
    /// `SKIP`: the event does not happen.
    Skip,
    /// `PREVENT{amount?}`: prevent damage (all of it when `amount` is absent).
    Prevent {
        /// How much is prevented.
        amount: Option<ValueExpressionAST>,
    },
    /// `CHANGE_AMOUNT{add}`: the amount of the event plus a value read as the event would happen
    /// (CR 614.1a). MODIFY_EVENT writes the fixed changes.
    ChangeAmount {
        /// What is added to the amount.
        add: ValueExpressionAST,
    },
    /// `CHOOSE{choice,store}`: a choice made as the event happens, stored under `store`.
    Choose {
        /// The decision (boxed: it is much larger than the other variants).
        choice: Box<ChoiceSpec>,
        /// Memory key the result is stored under (non-empty).
        store: String,
    },
}

/// One part of [`ReplacementOp::CopyEntry`] that depends on the copy:
/// `{"if": predicate, "entryCounters"?, "grants"?}`, with one of the two.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyCondition {
    /// Tested on the values of the copy, with the unconditional exceptions (JSON `if`).
    pub when: crate::expr::PredicateAST,
    /// As the member of COPY_ENTRY.
    pub entry_counters: Option<BTreeMap<String, ValueExpressionAST>>,
    /// As the member of COPY_ENTRY.
    pub grants: Vec<super::AbilityAST>,
}

impl FromJson for CopyCondition {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "COPY_ENTRY condition")?;
        let out = CopyCondition {
            when: crate::expr::PredicateAST::from_json(o.req("if")?)?,
            entry_counters: o.opt("entryCounters")?.map(entry_amounts).transpose()?,
            grants: match o.opt("grants")? {
                Some(items) => entry_grants(items, "COPY_ENTRY grants")?,
                None => Vec::new(),
            },
        };
        o.finish()?;
        Ok(out)
    }
}

impl Members for CopyCondition {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        m.serialize_entry("if", &self.when)?;
        put_opt(m, "entryCounters", self.entry_counters.as_ref())?;
        if !self.grants.is_empty() {
            m.serialize_entry("grants", &self.grants)?;
        }
        Ok(())
    }
}

impl Serialize for CopyCondition {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// The counters of an entry copy, by kind.
fn entry_amounts(v: &Value) -> JResult<BTreeMap<String, ValueExpressionAST>> {
    super::common::object_of(v, "COPY_ENTRY entryCounters")?
        .iter()
        .map(|(k, v)| Ok((k.clone(), ValueExpressionAST::from_json(v)?)))
        .collect()
}

/// One form of [`ReplacementOp::EnterAs`]: `{"id","except"?,"grants"?}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryForm {
    /// The name that the choice shows (non-empty).
    pub id: String,
    /// What it changes, with the keys of `COPY_ENTRY.except`.
    pub except: BTreeMap<String, Value>,
    /// The abilities that it adds.
    pub grants: Vec<super::AbilityAST>,
}

impl FromJson for EntryForm {
    fn from_json(v: &Value) -> JResult<Self> {
        use super::common::{object_of, rest_params};
        const EXCEPT: &str = "ENTER_AS exceptions";
        let mut o = Obj::new(v, "entry form")?;
        let out = EntryForm {
            id: free_str(o.req("id")?, "id")?,
            except: match o.opt("except")? {
                Some(v) => rest_params(object_of(v, EXCEPT)?, &[], EXCEPT)?,
                None => BTreeMap::new(),
            },
            grants: match o.opt("grants")? {
                Some(items) => entry_grants(items, "ENTER_AS grants")?,
                None => Vec::new(),
            },
        };
        o.finish()?;
        Ok(out)
    }
}

impl Members for EntryForm {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        m.serialize_entry("id", &self.id)?;
        if !self.except.is_empty() {
            m.serialize_entry("except", &self.except)?;
        }
        if !self.grants.is_empty() {
            m.serialize_entry("grants", &self.grants)?;
        }
        Ok(())
    }
}

impl Serialize for EntryForm {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// The abilities that an entry gives. The kinds are checked before descending: a replacement can't
/// embed another one in its own grants.
fn entry_grants(items: &Value, what: &str) -> JResult<Vec<super::AbilityAST>> {
    let sound = |v: &Value| {
        matches!(
            v.get("kind").and_then(Value::as_str),
            Some("KEYWORD" | "TRIGGERED" | "ACTIVATED" | "STATIC")
        )
    };
    if !items.as_array().is_some_and(|a| a.iter().all(sound)) {
        return Err(format!("invalid {what}"));
    }
    vec_of(items, what, true)
}

/// Checks the changes to copiable values that the entry operation `op` makes.
fn check_exceptions(except: &BTreeMap<String, Value>, op: &str) -> JResult<()> {
    super::common::check_params(except, &[], &format!("{op} exceptions"))?;
    for (key, v) in except {
        let valid = match key.as_str() {
            // CR 707.9c. The size that the entering object itself has.
            "power" | "toughness" if op == "COPY_ENTRY" && *v == "OWN" => true,
            "power" | "toughness" => v.as_i64().is_some(),
            "startingLoyalty" => v.as_i64().is_some_and(|n| n >= 0),
            "noManaCost" => v.as_bool().is_some(),
            "colors" | "addColors" | "supertypes" | "cardTypes" | "subtypes"
            | "removeSupertypes" | "addSupertypes" | "addCardTypes" | "addSubtypes" | "names"
            | "withoutKeywords" => v.as_array().is_some_and(|a| {
                !a.is_empty() && a.iter().all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
            }),
            _ => false,
        };
        if !valid {
            return Err(format!("invalid {op} exception {key:?}"));
        }
    }
    Ok(())
}

impl ReplacementOp {
    /// The `op` name of this node, e.g. `"MODIFY_EVENT"` (REQ-DSL-009).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            ReplacementOp::CopyEntry { .. } => "COPY_ENTRY",
            ReplacementOp::EnterAs { .. } => "ENTER_AS",
            ReplacementOp::ModifyEvent { .. } => "MODIFY_EVENT",
            ReplacementOp::Instead { .. } => "INSTEAD",
            ReplacementOp::Skip => "SKIP",
            ReplacementOp::Prevent { .. } => "PREVENT",
            ReplacementOp::ChangeAmount { .. } => "CHANGE_AMOUNT",
            ReplacementOp::Choose { .. } => "CHOOSE",
        }
    }

    /// Checks the node rules a hand-built value could break.
    fn check(&self) -> JResult<()> {
        match self {
            ReplacementOp::ModifyEvent { set } => {
                if set.is_empty() {
                    return Err("MODIFY_EVENT set must not be empty".to_owned());
                }
                check_filters(set, "set", false)
            }
            ReplacementOp::Instead { instructions } => {
                check_non_empty(instructions, "INSTEAD instructions")
            }
            ReplacementOp::CopyEntry {
                selector,
                except,
                grants,
                entry_counters,
                conditional,
                copy_counters,
                gains_this_turn,
                this_turn,
                until_face_down,
                except_if,
                ..
            } => {
                use crate::expr::{ObjectSelectorAST, Zone};
                if *copy_counters == Some(false) || *this_turn == Some(false) {
                    return Err("copyCounters and thisTurn are true or absent".into());
                }
                if *until_face_down == Some(false)
                    || until_face_down.is_some() && this_turn.is_some()
                {
                    return Err("untilFaceDown is true or absent, and not with thisTurn".into());
                }
                if conditional
                    .iter()
                    .any(|c| c.entry_counters.is_none() && c.grants.is_empty())
                {
                    return Err("a COPY_ENTRY condition changes nothing".into());
                }
                let more = conditional.iter().map(|c| &c.entry_counters);
                if std::iter::once(entry_counters)
                    .chain(more)
                    .flatten()
                    .any(|entries| {
                        entries.is_empty()
                            || entries.iter().any(|(name, value)| {
                                name.trim().is_empty()
                                    || !matches!(
                                        value,
                                        ValueExpressionAST::Literal(1..) | ValueExpressionAST::X
                                    )
                            })
                    })
                {
                    return Err("COPY_ENTRY entryCounters requires counter kinds with positive amounts or X".into());
                }
                if !matches!(&**selector,ObjectSelectorAST::Filter(f) if f.count.is_none() && f.ordering.is_none() && matches!(f.zones.as_deref(),Some([Zone::Battlefield|Zone::Graveyard|Zone::Exile])))
                {
                    return Err("COPY_ENTRY requires an unbounded public filter".into());
                }
                let more = conditional.iter().flat_map(|c| &c.grants);
                if grants.iter().chain(more).chain(gains_this_turn).any(|a| {
                    matches!(
                        a,
                        super::AbilityAST::Replacement(_) | super::AbilityAST::Spell(_)
                    )
                }) {
                    return Err(
                        "COPY_ENTRY grants must be permanent abilities without replacements".into(),
                    );
                }
                if let Some(more) = except_if {
                    if more.1.is_empty() || more.1.values().any(|v| v == "OWN") {
                        return Err("COPY_ENTRY exceptIf needs exceptions with fixed values".into());
                    }
                    check_exceptions(&more.1, "COPY_ENTRY")?;
                }
                match except {
                    Some(except) => check_exceptions(except, "COPY_ENTRY"),
                    None => Ok(()),
                }
            }
            ReplacementOp::EnterAs {
                forms,
                random,
                flip_coin,
            } => {
                let coin = *flip_coin == Some(true) && forms.len() == 2 && random.is_none();
                if flip_coin.is_some() && !coin {
                    return Err(
                        "ENTER_AS flipCoin is true or absent, needs two forms and no random".into(),
                    );
                }
                if *random == Some(false) || *random == Some(true) && forms.len() < 2 {
                    return Err("ENTER_AS random is true or absent and needs two forms".into());
                }
                let mut ids = std::collections::BTreeSet::new();
                for form in forms {
                    check_free_str(&form.id, "ENTER_AS form id")?;
                    if !ids.insert(form.id.as_str()) {
                        return Err(format!("ENTER_AS has the form {:?} twice", form.id));
                    }
                    if form.except.is_empty() && form.grants.is_empty() {
                        return Err(format!("the ENTER_AS form {:?} changes nothing", form.id));
                    }
                    if form.grants.iter().any(|a| {
                        matches!(
                            a,
                            super::AbilityAST::Replacement(_) | super::AbilityAST::Spell(_)
                        )
                    }) {
                        return Err(
                            "ENTER_AS grants must be permanent abilities without replacements"
                                .into(),
                        );
                    }
                    check_exceptions(&form.except, "ENTER_AS")?;
                }
                if forms.len() < 2 {
                    return Err("ENTER_AS needs two or more forms".into());
                }
                Ok(())
            }
            ReplacementOp::Choose { store, .. } => check_free_str(store, "store"),
            ReplacementOp::Skip
            | ReplacementOp::Prevent { .. }
            | ReplacementOp::ChangeAmount { .. } => Ok(()),
        }
    }
}

impl FromJson for ReplacementOp {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "replacement op")?;
        let out = match str_of(o.req("op")?, "op")? {
            "COPY_ENTRY" => {
                use super::common::{object_of, opt_bool, rest_params};
                let grants = match o.opt("grants")? {
                    Some(items) => entry_grants(items, "COPY_ENTRY grants")?,
                    None => Vec::new(),
                };
                ReplacementOp::CopyEntry {
                    selector: Box::new(crate::expr::ObjectSelectorAST::from_json(
                        o.req("selector")?,
                    )?),
                    except: o
                        .opt("except")?
                        .map(|v| {
                            rest_params(
                                object_of(v, "COPY_ENTRY exceptions")?,
                                &[],
                                "COPY_ENTRY exceptions",
                            )
                        })
                        .transpose()?,
                    grants,
                    entry_counters: o
                        .opt("entryCounters")?
                        .map(|v| {
                            object_of(v, "COPY_ENTRY entryCounters")?
                                .iter()
                                .map(|(kind, value)| {
                                    Ok((kind.clone(), ValueExpressionAST::from_json(value)?))
                                })
                                .collect::<JResult<BTreeMap<_, _>>>()
                        })
                        .transpose()?,
                    tapped: opt_bool(&mut o, "tapped")?,
                    conditional: match o.opt("conditional")? {
                        Some(parts) => vec_of(parts, "COPY_ENTRY conditional", true)?,
                        None => Vec::new(),
                    },
                    copy_counters: opt_bool(&mut o, "copyCounters")?,
                    gains_this_turn: match o.opt("gainsThisTurn")? {
                        Some(items) => entry_grants(items, "COPY_ENTRY gainsThisTurn")?,
                        None => Vec::new(),
                    },
                    this_turn: opt_bool(&mut o, "thisTurn")?,
                    until_face_down: opt_bool(&mut o, "untilFaceDown")?,
                    except_if: match o.opt("exceptIf")? {
                        Some(v) => {
                            let mut more = Obj::new(v, "COPY_ENTRY exceptIf")?;
                            let when = crate::expr::PredicateAST::from_json(more.req("if")?)?;
                            let what = "COPY_ENTRY exceptions";
                            let except = object_of(more.req("except")?, what)?;
                            let except = rest_params(except, &[], what)?;
                            more.finish()?;
                            Some(Box::new((when, except)))
                        }
                        None => None,
                    },
                }
            }
            "ENTER_AS" => ReplacementOp::EnterAs {
                forms: vec_of(o.req("forms")?, "ENTER_AS forms", true)?,
                random: match o.opt("random")? {
                    None => None,
                    Some(Value::Bool(flag)) => Some(*flag),
                    Some(_) => return Err("ENTER_AS random is true or absent".into()),
                },
                flip_coin: match o.opt("flipCoin")? {
                    None => None,
                    Some(Value::Bool(flag)) => Some(*flag),
                    Some(_) => return Err("ENTER_AS flipCoin is true or absent".into()),
                },
            },
            "MODIFY_EVENT" => ReplacementOp::ModifyEvent {
                set: filters_from(o.req("set")?, "set", false)?,
            },
            "INSTEAD" => ReplacementOp::Instead {
                instructions: vec_of(o.req("instructions")?, "INSTEAD instructions", true)?,
            },
            "SKIP" => ReplacementOp::Skip,
            "PREVENT" => ReplacementOp::Prevent {
                amount: o
                    .opt("amount")?
                    .map(ValueExpressionAST::from_json)
                    .transpose()?,
            },
            "CHANGE_AMOUNT" => ReplacementOp::ChangeAmount {
                add: ValueExpressionAST::from_json(o.req("add")?)?,
            },
            "CHOOSE" => ReplacementOp::Choose {
                choice: Box::new(ChoiceSpec::from_json(o.req("choice")?)?),
                store: free_str(o.req("store")?, "store")?,
            },
            other => return Err(format!("unknown replacement op {other:?}")),
        };
        o.finish()?;
        out.check()?;
        Ok(out)
    }
}

impl Members for ReplacementOp {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        m.serialize_entry("op", self.name())?;
        match self {
            ReplacementOp::CopyEntry {
                selector,
                except,
                grants,
                entry_counters,
                tapped,
                conditional,
                copy_counters,
                gains_this_turn,
                this_turn,
                until_face_down,
                except_if,
            } => {
                m.serialize_entry("selector", selector)?;
                put_opt(m, "except", except.as_ref())?;
                if !grants.is_empty() {
                    m.serialize_entry("grants", grants)?;
                }
                put_opt(m, "entryCounters", entry_counters.as_ref())?;
                put_opt(m, "tapped", tapped.as_ref())?;
                if !conditional.is_empty() {
                    m.serialize_entry("conditional", conditional)?;
                }
                put_opt(m, "copyCounters", copy_counters.as_ref())?;
                if !gains_this_turn.is_empty() {
                    m.serialize_entry("gainsThisTurn", gains_this_turn)?;
                }
                put_opt(m, "thisTurn", this_turn.as_ref())?;
                put_opt(m, "untilFaceDown", until_face_down.as_ref())?;
                let more = except_if
                    .as_deref()
                    .map(|(when, except)| serde_json::json!({"if":when,"except":except}));
                put_opt(m, "exceptIf", more.as_ref())
            }
            ReplacementOp::EnterAs {
                forms,
                random,
                flip_coin,
            } => {
                m.serialize_entry("forms", forms)?;
                put_opt(m, "random", random.as_ref())?;
                put_opt(m, "flipCoin", flip_coin.as_ref())
            }
            ReplacementOp::ModifyEvent { set } => m.serialize_entry("set", set),
            ReplacementOp::Instead { instructions } => {
                m.serialize_entry("instructions", instructions)
            }
            ReplacementOp::Skip => Ok(()),
            ReplacementOp::Prevent { amount } => put_opt(m, "amount", amount.as_ref()),
            ReplacementOp::ChangeAmount { add } => m.serialize_entry("add", add),
            ReplacementOp::Choose { choice, store } => {
                m.serialize_entry("choice", choice)?;
                m.serialize_entry("store", store)
            }
        }
    }
}

impl Serialize for ReplacementOp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

/// How many times a shield applies (REQ-DSL-009): a count of at least 1, or `"COUNTER_BACKED"`
/// (one use per counter of `counterKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShieldUses {
    /// A fixed number of uses (at least 1).
    Count(u32),
    /// `"COUNTER_BACKED"`.
    CounterBacked,
}

impl FromJson for ShieldUses {
    fn from_json(v: &Value) -> JResult<Self> {
        match v {
            Value::String(s) if s == "COUNTER_BACKED" => Ok(ShieldUses::CounterBacked),
            Value::Number(_) => match u32_of(v, "shield uses")? {
                0 => Err("shield uses must be at least 1".to_owned()),
                n => Ok(ShieldUses::Count(n)),
            },
            _ => Err("shield uses must be an integer or \"COUNTER_BACKED\"".to_owned()),
        }
    }
}

impl Serialize for ShieldUses {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            ShieldUses::Count(0) => Err(ser::Error::custom("shield uses must be at least 1")),
            ShieldUses::Count(n) => s.serialize_u32(*n),
            ShieldUses::CounterBacked => s.serialize_str("COUNTER_BACKED"),
        }
    }
}

/// A replacement that wears off after some uses (REQ-DSL-009): `{"uses","counterKind"?}`;
/// `counterKind` only with `"COUNTER_BACKED"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shield {
    /// How many uses.
    pub uses: ShieldUses,
    /// The counter kind backing the uses (non-empty).
    pub counter_kind: Option<String>,
}

impl Shield {
    /// Checks the shield rules.
    fn check(&self) -> JResult<()> {
        if self.uses == ShieldUses::Count(0) {
            return Err("shield uses must be at least 1".to_owned());
        }
        if let Some(k) = &self.counter_kind {
            if self.uses != ShieldUses::CounterBacked {
                return Err("counterKind is allowed only with uses \"COUNTER_BACKED\"".to_owned());
            }
            check_free_str(k, "counterKind")?;
        }
        Ok(())
    }
}

impl FromJson for Shield {
    fn from_json(v: &Value) -> JResult<Self> {
        let mut o = Obj::new(v, "shield")?;
        let out = Shield {
            uses: ShieldUses::from_json(o.req("uses")?)?,
            counter_kind: o
                .opt("counterKind")?
                .map(|k| free_str(k, "counterKind"))
                .transpose()?,
        };
        o.finish()?;
        out.check()?;
        Ok(out)
    }
}

impl Members for Shield {
    fn members<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        ser_check(self.check())?;
        m.serialize_entry("uses", &self.uses)?;
        put_opt(m, "counterKind", self.counter_kind.as_ref())
    }
}

impl Serialize for Shield {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        AsMap(self).serialize(s)
    }
}

deserialize_via_from_json!(ReplacementMatch, ReplacementOp, ShieldUses, Shield);
