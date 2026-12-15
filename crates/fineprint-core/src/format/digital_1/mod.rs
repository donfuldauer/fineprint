// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Physical card edits applied before evaluation (REQ-FMT-004).
use fineprint_dsl::{
    card::CardDefinitionDSL,
    expr::{MathOp, ValueExpressionAST as V},
    mana::ManaCostDSL,
};
pub(crate) fn preset() -> super::FormatConfig {
    let mut f = super::preset("open-duel").expect("constructed");
    f.format_id = "digital".into();
    f.banlist_ref = None;
    f.digital_extensions.enabled = true;
    f.digital_extensions.set.push("ext.digital".into());
    f.card_policy.allow_digital_only = true;
    f
}

fn adjust(slot: &mut Option<V>, delta: i32) {
    if delta == 0 {
        return;
    }
    if let Some(value) = slot.take() {
        *slot = Some(match value {
            V::Literal(n) => V::Literal(n.saturating_add(i64::from(delta))),
            lhs => V::Math {
                op: MathOp::Add,
                lhs: Box::new(lhs),
                rhs: Box::new(V::Literal(i64::from(delta))),
            },
        });
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Edit {
    pub power: i32,
    pub toughness: i32,
    pub mana: Vec<ManaCostDSL>,
    pub team_spent: bool,
    pub intensity: Option<i32>,
}
impl Edit {
    pub fn apply(&self, mut def: CardDefinitionDSL) -> Option<CardDefinitionDSL> {
        for f in &mut def.faces {
            adjust(&mut f.power, self.power);
            adjust(&mut f.toughness, self.toughness);
            if !self.mana.is_empty() {
                let mut symbols = f
                    .mana_cost
                    .as_ref()
                    .map(|m| m.symbols().to_vec())
                    .unwrap_or_default();
                for cost in &self.mana {
                    symbols.extend_from_slice(cost.symbols());
                }
                f.mana_cost = Some(ManaCostDSL::new(symbols).ok()?);
            }
            if self.team_spent {
                f.abilities.retain(|a| !matches!(a,fineprint_dsl::ability::AbilityAST::Triggered(t) if t.effect.iter().any(|i|matches!(i,fineprint_dsl::effect::Instruction::NativeEffect(n) if n.id=="native.digital" && n.params.get("kind").and_then(|v|v.as_str())==Some("DOUBLE_TEAM")))));
            }
        }
        def.seal().ok()
    }
}

pub(crate) fn uses_extension(def: &CardDefinitionDSL) -> bool {
    fn scan(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Array(a) => a.iter().any(scan),
            serde_json::Value::Object(m) => {
                (m.get("op").and_then(|v| v.as_str()) == Some("NATIVE_EFFECT")
                    && m.get("id").and_then(|v| v.as_str()) == Some("native.digital"))
                    || m.values().any(scan)
            }
            _ => false,
        }
    }
    def.faces.iter().any(|f| {
        f.abilities
            .iter()
            .any(|a| serde_json::to_value(a).is_ok_and(|v| scan(&v)))
    })
}
