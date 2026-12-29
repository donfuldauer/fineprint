// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Physical card edits applied before evaluation (REQ-FMT-004).
use fineprint_dsl::{
    ability::{AbilityAST, AbilityBase, KeywordInstanceAST},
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
    pub base_power: Option<i32>,
    pub remove_abilities: bool,
    pub keywords: Vec<String>,
    pub grants: Vec<AbilityAST>,
    pub mana: Vec<ManaCostDSL>,
    pub team_spent: bool,
    pub intensity: Option<i32>,
}
impl Edit {
    pub fn apply(&self, mut def: CardDefinitionDSL) -> Option<CardDefinitionDSL> {
        // A grant can be repeated and must have its own stable identity, even
        // on a multi-face definition or one with pre-existing generated IDs.
        let mut ids = def
            .faces
            .iter()
            .flat_map(|face| face.abilities.iter())
            .map(|a| a.base().ability_id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let mut serial = 0usize;
        for (face_index, f) in def.faces.iter_mut().enumerate() {
            if let Some(base) = self.base_power {
                f.power = Some(V::Literal(i64::from(base)));
            }
            if self.remove_abilities {
                f.abilities.clear();
            }
            for keyword in &self.keywords {
                let id = loop {
                    let id = format!("perpetual{serial}");
                    serial = serial.checked_add(1)?;
                    if ids.insert(id.clone()) {
                        break id;
                    }
                };
                f.abilities.push(AbilityAST::Keyword(KeywordInstanceAST {
                    base: AbilityBase::new(id),
                    keyword: keyword.clone(),
                    params: None,
                }));
            }
            for (index, grant) in self.grants.iter().enumerate() {
                let mut grant = grant.clone();
                let base = match &mut grant {
                    AbilityAST::Triggered(a) => &mut a.base,
                    AbilityAST::Activated(a) => &mut a.base,
                    AbilityAST::Static(a) => &mut a.base,
                    AbilityAST::Replacement(a) => &mut a.base,
                    AbilityAST::Keyword(_) | AbilityAST::Spell(_) => return None,
                };
                // Existing grants retain their identity when a later grant
                // or a keyword is added to a different face.
                let mut id = format!("grant{face_index}.{index}");
                while !ids.insert(id.clone()) {
                    id.push('_');
                }
                base.ability_id = id;
                base.text_span = None;
                f.abilities.push(grant);
            }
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

/// An intensity belongs to one physical card. Its initial value is
/// printed on the face and is never inferred from the caller's value.
pub(crate) fn starting_intensity(abilities: &[fineprint_dsl::ability::AbilityAST]) -> Option<i32> {
    use fineprint_dsl::ability::AbilityAST;
    let mut markers = abilities.iter().filter_map(|a| match a {
        AbilityAST::Keyword(k) if k.keyword == "STARTING_INTENSITY" => Some(k),
        _ => None,
    });
    let params = markers.next()?.params.as_ref()?;
    if markers.next().is_some() || params.len() != 1 {
        return None;
    }
    let n = i32::try_from(params.get("initial")?.as_u64()?).ok()?;
    (n > 0).then_some(n)
}

pub(crate) fn uses_extension(def: &CardDefinitionDSL) -> bool {
    if def
        .faces
        .iter()
        .any(|f| starting_intensity(&f.abilities).is_some())
    {
        return true;
    }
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
