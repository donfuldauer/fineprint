// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! The payment-method keyword macros (REQ-DSL-014, SRS 14.2, 14.7): assist, convoke, delve and
//! improvise. Each expands into one STATIC ability whose only effect is a `PAYMENT_METHOD` RULE,
//! which the payment step (CR 601.2g, 601.2h; SRS 7.1 step 8) consults. A payment method is
//! never an additional or alternative cost and never changes the locked total cost
//! (CR 702.51b, 702.126b, 702.66b, 601.2f): it only offers another way to pay some of the mana
//! still owed. No macro sets a [`KeywordFacts`] flag.
//!
//! The module also holds the pure helpers a host's payment seam calls
//! (`PayState::payment_methods` and `PayState::apply_payment_method` in `casting`):
//!
//! - [`method_offer`] builds one `PAY_MANA_AND_COSTS` method candidate;
//! - [`methods_of`] lists the methods an expansion grants;
//! - [`apply_method`] applies tapped or exiled objects to the mana still to pay, one mana per
//!   object (CR 702.51a, 702.126a, 702.66a, 701.67a);
//! - [`apply_assist`] applies the generic mana another player pays (CR 702.132a);
//! - [`waterbend_portion`] gives the mana of a waterbend cost item, the only mana the waterbend
//!   method may pay (CR 701.67a, 701.67b).
//!
//! Waterbend is a keyword action, modelled as the cost node `CostAST::Waterbend`; it has no
//! macro and appears only in [`PaymentMethod`] and the helpers.
//!
//! # Conventions
//!
//! - The RULE carries `"keyword": <ID>`, `"objects": {"ref":"SELF"}`, `"method"` (the lowercase
//!   id), `"changesTotalCost": false`, `"timing": "AFTER_TOTAL_COST_LOCKED"`, `"action"`,
//!   `"objectKind"` and `"pays"`, and no `cost` member. The shapes are listed in
//!   `docs/DECISIONS.md`, "#73 FP-071 — Payment-method macros".
//! - Nothing here takes or returns a `LockedCost`; the helpers are strict (they refuse, never
//!   clamp) and deterministic: no floats, no hash containers, no I/O (R3).

use fineprint_base::ids::ObjectId;
use fineprint_dsl::ability::{
    AbilityAST, CostAST, RuleKind, RuleModification, StaticAbilityAST, StaticEffect,
};
use fineprint_dsl::expr::{ObjectSelectorAST, ReferenceAST};
use fineprint_dsl::mana::Color;
use serde_json::Value;

use super::{
    Expansion, KeywordArgs, KeywordError, KeywordFacts, KeywordMacro, KeywordRegistry,
    Multiplicity, ParamSpec,
};
use crate::casting::{CostBasis, ManaComponent, ManaPart};
use crate::mana::PaymentMethodOffer;

/// The payment-method keyword ids, ascending (REQ-DSL-014).
pub const PAYMENT_IDS: &[&str] = &[ASSIST.id, CONVOKE.id, DELVE.id, IMPROVISE.id];

/// Registers the four payment-method macros (REQ-DSL-014) on `r`; it composes with the other
/// families in any order (no shared id).
///
/// # Errors
/// [`KeywordError::DuplicateMacro`] if one of the ids is already registered (the macros before
/// it stay registered).
pub fn register_payment(r: &mut KeywordRegistry) -> Result<(), KeywordError> {
    for m in [ASSIST, CONVOKE, DELVE, IMPROVISE] {
        r.register(m)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Payment methods
// ---------------------------------------------------------------------------------------------

/// A way to pay mana of a locked total cost other than with mana (REQ-DSL-014; CR 702.51b,
/// 702.126b, 702.66b, 601.2f): it applies only after the total cost is locked and never
/// changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaymentMethod {
    /// Another player pays generic mana (CR 702.132a).
    Assist,
    /// Tap an untapped creature for one generic mana or one mana of its color (CR 702.51a).
    Convoke,
    /// Exile a card from your graveyard for one generic mana (CR 702.66a).
    Delve,
    /// Tap an untapped artifact for one generic mana (CR 702.126a).
    Improvise,
    /// Tap an untapped artifact or creature for one generic mana of a waterbend cost
    /// (CR 701.67a, 701.67b). No macro: it comes with the cost node `CostAST::Waterbend`.
    Waterbend,
}

impl PaymentMethod {
    /// Every method, ascending.
    const ALL: [PaymentMethod; 5] = [
        PaymentMethod::Assist,
        PaymentMethod::Convoke,
        PaymentMethod::Delve,
        PaymentMethod::Improvise,
        PaymentMethod::Waterbend,
    ];

    /// The keyword id: `"ASSIST"`, `"CONVOKE"`, `"DELVE"`, `"IMPROVISE"` or `"WATERBEND"`.
    #[must_use]
    pub const fn keyword_id(self) -> &'static str {
        match self {
            PaymentMethod::Assist => "ASSIST",
            PaymentMethod::Convoke => "CONVOKE",
            PaymentMethod::Delve => "DELVE",
            PaymentMethod::Improvise => "IMPROVISE",
            PaymentMethod::Waterbend => "WATERBEND",
        }
    }

    /// The label (the lowercase keyword id), used in [`PaymentMethodOffer::label`], the RULE's
    /// `"method"` member and the spell-history entry `"method.<label>"`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            PaymentMethod::Assist => "assist",
            PaymentMethod::Convoke => "convoke",
            PaymentMethod::Delve => "delve",
            PaymentMethod::Improvise => "improvise",
            PaymentMethod::Waterbend => "waterbend",
        }
    }

    /// The method of a keyword id (exact, upper case), `None` for any other string.
    #[must_use]
    pub fn from_keyword_id(id: &str) -> Option<PaymentMethod> {
        PaymentMethod::ALL
            .into_iter()
            .find(|m| m.keyword_id() == id)
    }

    /// The method of a label (exact, lower case), `None` for any other string.
    fn from_label(label: &str) -> Option<PaymentMethod> {
        PaymentMethod::ALL.into_iter().find(|m| m.label() == label)
    }
}

/// One `PAY_MANA_AND_COSTS` method candidate (REQ-DSL-014; SRS 7.1 step 8): label
/// `method.label()` and the eligible objects, ascending and deduplicated. Which objects are
/// eligible is the host's decision (untapped creatures, artifacts, graveyard cards, ...).
#[must_use]
pub fn method_offer(method: PaymentMethod, eligible: &[ObjectId]) -> PaymentMethodOffer {
    let mut eligible = eligible.to_vec();
    eligible.sort_unstable();
    eligible.dedup();
    PaymentMethodOffer {
        label: method.label().to_owned(),
        eligible,
    }
}

/// The methods of the `PAYMENT_METHOD` RULEs of `e`, ascending and deduplicated (REQ-DSL-014;
/// CR 702.51d, 702.126c, 702.66c: several instances of one method are redundant). A RULE's
/// method is its `"method"` label, else its `"keyword"` id; a RULE with neither (or an unknown
/// one) is skipped.
#[must_use]
pub fn methods_of(e: &Expansion) -> Vec<PaymentMethod> {
    let mut out: Vec<PaymentMethod> = e
        .rules()
        .into_iter()
        .filter(|r| r.kind == RuleKind::PaymentMethod)
        .filter_map(|r| {
            let by_label = r
                .params
                .get(METHOD)
                .and_then(Value::as_str)
                .and_then(PaymentMethod::from_label);
            by_label.or_else(|| {
                r.params
                    .get(KEYWORD)
                    .and_then(Value::as_str)
                    .and_then(PaymentMethod::from_keyword_id)
            })
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

// ---------------------------------------------------------------------------------------------
// Applying a method (CR 702.51a, 702.126a, 702.66a, 701.67a, 701.67b, 702.132a)
// ---------------------------------------------------------------------------------------------

/// Which mana one object pays (REQ-DSL-014).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Pays {
    /// One generic mana.
    Generic,
    /// One mana of this color (convoke only, CR 702.51a).
    Color(Color),
}

/// One object used to pay one mana with a method (REQ-DSL-014).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MethodUse {
    /// The object tapped or exiled.
    pub object: ObjectId,
    /// The colors the object has; read only for [`PaymentMethod::Convoke`] with
    /// [`Pays::Color`].
    pub colors: Vec<Color>,
    /// The mana it pays.
    pub pays: Pays,
}

/// Why a method can't pay what was asked (REQ-DSL-014). Never a panic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaymentMethodError {
    /// The same object is used twice: a tapped or exiled object pays at most one mana.
    DuplicateObject(ObjectId),
    /// [`Pays::Color`] with a method other than convoke (CR 702.126a, 702.66a, 701.67a: those
    /// pay generic mana only).
    GenericOnly {
        /// The method.
        method: PaymentMethod,
        /// The object.
        object: ObjectId,
    },
    /// Convoke paying a color the object does not have (CR 702.51a).
    ColorNotHeld {
        /// The object.
        object: ObjectId,
        /// The color asked for.
        color: Color,
    },
    /// The mana the object would pay (generic, or that color) is already 0 in the remaining.
    NothingToPay {
        /// The object.
        object: ObjectId,
    },
    /// [`apply_method`] called with [`PaymentMethod::Assist`]; use [`apply_assist`].
    WrongMethod(PaymentMethod),
    /// Assist asked to pay more generic mana than remains (CR 702.132a: "any amount of the
    /// generic mana").
    AssistTooMuch {
        /// The amount asked for.
        amount: u64,
        /// The generic mana remaining.
        generic: u64,
    },
}

/// Applies `uses` of `method` to `remaining`, the mana still to pay (REQ-DSL-014; CR 702.51a,
/// 702.126a, 702.66a, 701.67a), and returns the new remaining. Each use pays exactly one mana:
/// [`Pays::Generic`] reduces `generic` by 1, [`Pays::Color`] reduces that color by 1. Uses are
/// processed in order; empty `uses` return `remaining` unchanged. The result is component-wise
/// at most `remaining` and its total is `remaining.total() - uses.len()`.
///
/// For [`PaymentMethod::Waterbend`] pass the waterbend cost's own mana
/// ([`waterbend_portion`]) as `remaining`, never the spell's whole mana part: that is the limit
/// of CR 701.67b.
///
/// The total cost is never touched (CR 702.51b, 702.126b, 702.66b, 601.2f): the function sees
/// only the mana still to pay.
///
/// # Errors
/// [`PaymentMethodError::WrongMethod`] for assist (checked first, even with empty `uses`); then,
/// per use in order: [`PaymentMethodError::DuplicateObject`] for an object already used,
/// [`PaymentMethodError::GenericOnly`] for [`Pays::Color`] with any method but convoke,
/// [`PaymentMethodError::ColorNotHeld`] for a convoke color the object lacks, and
/// [`PaymentMethodError::NothingToPay`] when that mana is already 0. It never clamps.
pub fn apply_method(
    method: PaymentMethod,
    uses: &[MethodUse],
    remaining: &ManaComponent,
) -> Result<ManaComponent, PaymentMethodError> {
    // CR 702.132a: assist is another player paying generic mana, not objects.
    if method == PaymentMethod::Assist {
        return Err(PaymentMethodError::WrongMethod(method));
    }
    let mut out = *remaining;
    for (i, u) in uses.iter().enumerate() {
        // A tapped object is no longer untapped and an exiled card is no longer in the
        // graveyard, so each object pays at most one mana.
        if uses[..i].iter().any(|p| p.object == u.object) {
            return Err(PaymentMethodError::DuplicateObject(u.object));
        }
        let slot = match u.pays {
            // CR 702.51a, 702.126a, 702.66a, 701.67a: one generic mana.
            Pays::Generic => &mut out.generic,
            Pays::Color(color) => {
                // CR 702.126a, 702.66a, 701.67a: generic mana only.
                if method != PaymentMethod::Convoke {
                    return Err(PaymentMethodError::GenericOnly {
                        method,
                        object: u.object,
                    });
                }
                // CR 702.51a: a creature of that color.
                if !u.colors.contains(&color) {
                    return Err(PaymentMethodError::ColorNotHeld {
                        object: u.object,
                        color,
                    });
                }
                colored_mut(&mut out, color)
            }
        };
        if *slot == 0 {
            return Err(PaymentMethodError::NothingToPay { object: u.object });
        }
        *slot -= 1;
    }
    Ok(out)
}

/// Applies `amount` generic mana paid by the player chosen for assist (REQ-DSL-014;
/// CR 702.132a: "any amount of the generic mana") to `remaining`; `0` returns it unchanged.
///
/// # Errors
/// [`PaymentMethodError::AssistTooMuch`] when `amount` exceeds `remaining.generic`.
pub fn apply_assist(
    amount: u64,
    remaining: &ManaComponent,
) -> Result<ManaComponent, PaymentMethodError> {
    let Some(generic) = remaining.generic.checked_sub(amount) else {
        return Err(PaymentMethodError::AssistTooMuch {
            amount,
            generic: remaining.generic,
        });
    };
    Ok(ManaComponent {
        generic,
        ..*remaining
    })
}

/// Whether a waterbend item of `items`, also inside COMPOSITE, can be paid for by tapping creatures
/// but not artifacts (`creaturesOnly`).
#[must_use]
pub fn creatures_pay(items: &[CostAST]) -> bool {
    items.iter().any(|item| match item {
        CostAST::Composite { costs } => creatures_pay(costs),
        CostAST::Waterbend { creatures_only, .. } => *creatures_only,
        _ => false,
    })
}

/// The mana of a waterbend cost item as a [`ManaComponent`] (REQ-DSL-014; CR 701.67a,
/// 701.67b): the only mana [`PaymentMethod::Waterbend`] may pay, whatever other generic mana
/// the total cost holds. `None` for any other cost node, and for a waterbend mana cost that
/// needs choices this function can't make (`{X}`, hybrid or LifePaid symbols).
#[must_use]
pub fn waterbend_portion(item: &CostAST) -> Option<ManaComponent> {
    let CostAST::Waterbend { mana, .. } = item else {
        return None;
    };
    match CostBasis::from_mana_cost(Some(mana), None, &[], Vec::new())
        .ok()?
        .mana
    {
        ManaPart::Payable(m) => Some(m),
        ManaPart::Unpayable => None,
    }
}

/// The amount of mana of color `c` in `m`, mutably.
fn colored_mut(m: &mut ManaComponent, c: Color) -> &mut u64 {
    match c {
        Color::White => &mut m.white,
        Color::Blue => &mut m.blue,
        Color::Black => &mut m.black,
        Color::Red => &mut m.red,
        Color::Green => &mut m.green,
    }
}

// ---------------------------------------------------------------------------------------------
// The macros
// ---------------------------------------------------------------------------------------------

/// The RULE member naming the keyword.
const KEYWORD: &str = "keyword";
/// The RULE member naming the objects.
const OBJECTS: &str = "objects";
/// The RULE member naming the method (its label).
const METHOD: &str = "method";
/// No parameters.
const NO_PARAMS: &[ParamSpec] = &[];

/// What a macro's method does, for its RULE params.
struct Shape {
    /// The method.
    method: PaymentMethod,
    /// `"action"`.
    action: &'static str,
    /// `"objectKind"`.
    object_kind: &'static str,
    /// `"pays"`.
    pays: &'static [&'static str],
}

/// k0: STATIC [PAYMENT_METHOD] with the params of `shape` and no `cost` member (CR 601.2h; the
/// method never changes the total cost, CR 601.2f).
fn payment_expansion(a: &KeywordArgs<'_>, shape: &Shape) -> Result<Expansion, KeywordError> {
    let mut rule = RuleModification::new(RuleKind::PaymentMethod);
    let self_ref = serde_json::to_value(ObjectSelectorAST::Ref(ReferenceAST::SelfRef))
        .map_err(|e| a.bad(OBJECTS, e.to_string()))?;
    let params: [(&str, Value); 8] = [
        (KEYWORD, Value::String(a.keyword().to_owned())),
        (OBJECTS, self_ref),
        (METHOD, Value::String(shape.method.label().to_owned())),
        ("changesTotalCost", Value::Bool(false)),
        (
            "timing",
            Value::String("AFTER_TOTAL_COST_LOCKED".to_owned()),
        ),
        ("action", Value::String(shape.action.to_owned())),
        ("objectKind", Value::String(shape.object_kind.to_owned())),
        (
            "pays",
            Value::Array(
                shape
                    .pays
                    .iter()
                    .map(|p| Value::String((*p).to_owned()))
                    .collect(),
            ),
        ),
    ];
    for (k, v) in params {
        rule.params.insert(k.to_owned(), v);
    }
    Ok(Expansion {
        abilities: vec![AbilityAST::Static(StaticAbilityAST {
            base: a.base(0),
            effects: vec![StaticEffect::Rule(rule)],
        })],
        facts: KeywordFacts::default(),
    })
}

// CR 702.51
// CR 702.51a
// CR 702.51b
// CR 702.51c
// CR 702.51d
/// CONVOKE (CR 702.51): k0 STATIC [PAYMENT_METHOD `{method: "convoke", action: "TAP",
/// objectKind: "CREATURE", pays: ["COLORED","GENERIC"]}`]. Redundant (CR 702.51d).
const CONVOKE: KeywordMacro = KeywordMacro {
    id: "CONVOKE",
    name: "Convoke",
    cr_ref: "702.51",
    cr_rules: &["702.51a", "702.51b", "702.51c", "702.51d"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_convoke,
};

/// CR 702.51a, 702.51b.
fn expand_convoke(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    payment_expansion(
        a,
        &Shape {
            method: PaymentMethod::Convoke,
            action: "TAP",
            object_kind: "CREATURE",
            pays: &["COLORED", "GENERIC"],
        },
    )
}

// CR 702.126
// CR 702.126a
// CR 702.126b
// CR 702.126c
/// IMPROVISE (CR 702.126): k0 STATIC [PAYMENT_METHOD `{method: "improvise", action: "TAP",
/// objectKind: "ARTIFACT", pays: ["GENERIC"]}`]. Redundant (CR 702.126c).
const IMPROVISE: KeywordMacro = KeywordMacro {
    id: "IMPROVISE",
    name: "Improvise",
    cr_ref: "702.126",
    cr_rules: &["702.126a", "702.126b", "702.126c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_improvise,
};

/// CR 702.126a, 702.126b.
fn expand_improvise(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    payment_expansion(
        a,
        &Shape {
            method: PaymentMethod::Improvise,
            action: "TAP",
            object_kind: "ARTIFACT",
            pays: &["GENERIC"],
        },
    )
}

// CR 702.66
// CR 702.66a
// CR 702.66b
// CR 702.66c
/// DELVE (CR 702.66): k0 STATIC [PAYMENT_METHOD `{method: "delve", action: "EXILE",
/// objectKind: "CARD_IN_OWN_GRAVEYARD", pays: ["GENERIC"]}`]. Redundant (CR 702.66c).
const DELVE: KeywordMacro = KeywordMacro {
    id: "DELVE",
    name: "Delve",
    cr_ref: "702.66",
    cr_rules: &["702.66a", "702.66b", "702.66c"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Redundant,
    expand: expand_delve,
};

/// CR 702.66a, 702.66b.
fn expand_delve(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    payment_expansion(
        a,
        &Shape {
            method: PaymentMethod::Delve,
            action: "EXILE",
            object_kind: "CARD_IN_OWN_GRAVEYARD",
            pays: &["GENERIC"],
        },
    )
}

// CR 702.132
// CR 702.132a
/// ASSIST (CR 702.132): k0 STATIC [PAYMENT_METHOD `{method: "assist", action:
/// "OTHER_PLAYER_PAYS", objectKind: "PLAYER", pays: ["GENERIC"]}`]. Independent: the rule has
/// no redundancy sub-rule (the registry convention).
const ASSIST: KeywordMacro = KeywordMacro {
    id: "ASSIST",
    name: "Assist",
    cr_ref: "702.132",
    cr_rules: &["702.132a"],
    params: NO_PARAMS,
    multiplicity: Multiplicity::Independent,
    expand: expand_assist,
};

/// CR 702.132a.
fn expand_assist(a: &KeywordArgs<'_>) -> Result<Expansion, KeywordError> {
    payment_expansion(
        a,
        &Shape {
            method: PaymentMethod::Assist,
            action: "OTHER_PLAYER_PAYS",
            object_kind: "PLAYER",
            pays: &["GENERIC"],
        },
    )
}
