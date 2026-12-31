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
    pub base_toughness: Option<i32>,
    /// Changes of the type line, in the order in which they were made.
    pub types: Vec<TypeChange>,
    pub colors: Option<Vec<String>>,
    pub mana_cost: Option<ManaCostDSL>,
    pub remove_abilities: bool,
    pub keywords: Vec<String>,
    pub grants: Vec<AbilityAST>,
    /// The places in `grants` of abilities that the card lost again. The others keep their ids.
    pub dropped: std::collections::BTreeSet<usize>,
    /// The ids of printed abilities that the card lost.
    pub lost: std::collections::BTreeSet<String>,
    pub mana: Vec<ManaCostDSL>,
    pub team_spent: bool,
    pub intensity: Option<i32>,
}
/// One change of a type line: what replaces it, then what is added to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TypeChange {
    pub set_card_types: Option<Vec<String>>,
    pub set_subtypes: Option<Vec<String>>,
    pub card_types: Vec<String>,
    pub subtypes: Vec<String>,
    pub supertypes: Vec<String>,
}

impl TypeChange {
    fn apply(&self, face: &mut fineprint_dsl::card::CardFaceDSL) {
        fn add(to: &mut Vec<String>, more: &[String]) {
            for word in more {
                if !to.contains(word) {
                    to.push(word.clone());
                }
            }
        }
        if let Some(types) = &self.set_card_types {
            face.card_types.clone_from(types);
        }
        if let Some(types) = &self.set_subtypes {
            face.subtypes.clone_from(types);
        }
        add(&mut face.card_types, &self.card_types);
        add(&mut face.subtypes, &self.subtypes);
        add(&mut face.supertypes, &self.supertypes);
    }
}

/// Whether the cost of `keyword` is the mana cost of the card that gets it. `FLASHBACK` and
/// `ESCAPE` read their mana cost themselves.
pub(crate) fn priced_from_card(keyword: &KeywordInstanceAST) -> bool {
    !matches!(keyword.keyword.as_str(), "FLASHBACK" | "ESCAPE")
        && keyword
            .params
            .as_ref()
            .and_then(|p| p.get("costFromMana"))
            .is_some_and(|v| *v == true)
}

/// Whether `ability` is double team, printed or granted.
pub(crate) fn is_double_team(ability: &AbilityAST) -> bool {
    use fineprint_dsl::effect::Instruction;
    matches!(ability, AbilityAST::Triggered(t) if t.effect.iter().any(|i| matches!(i,
        Instruction::NativeEffect(n) if n.id == "native.digital"
            && n.params.get("kind").and_then(|v| v.as_str()) == Some("DOUBLE_TEAM"))))
}

impl Edit {
    /// Removes the ability that `apply` gave the id `id`, or that is printed with it on `def`.
    pub fn lose(&mut self, def: &CardDefinitionDSL, id: &str) {
        let printed = def
            .faces
            .iter()
            .flat_map(|f| &f.abilities)
            .any(|a| a.base().ability_id == id);
        let granted = id
            .strip_prefix("grant")
            .and_then(|rest| rest.trim_end_matches('_').split_once('.'))
            .and_then(|(_, index)| index.parse::<usize>().ok())
            .filter(|index| !printed && *index < self.grants.len());
        match granted {
            Some(index) => {
                self.dropped.insert(index);
            }
            None => {
                self.lost.insert(id.to_owned());
            }
        }
    }
    /// Double team leaves the card. A later grant of it counts again.
    pub fn spend_team(&mut self) {
        self.team_spent = true;
        let teams = self.grants.iter().enumerate();
        self.dropped
            .extend(teams.filter(|(_, a)| is_double_team(a)).map(|(i, _)| i));
    }
    /// Whether a grant of double team is still there.
    pub fn has_team(&self) -> bool {
        self.grants
            .iter()
            .enumerate()
            .any(|(i, a)| is_double_team(a) && !self.dropped.contains(&i))
    }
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
            if let Some(base) = self.base_toughness {
                f.toughness = Some(V::Literal(i64::from(base)));
            }
            for change in &self.types {
                change.apply(f);
            }
            if self.remove_abilities {
                f.abilities.clear();
            }
            f.abilities
                .retain(|a| !self.lost.contains(&a.base().ability_id));
            if self.team_spent {
                f.abilities.retain(|a| !is_double_team(a));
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
            if let Some(colors) = &self.colors {
                // CR 604.3. It holds in every zone, also for a spell.
                let mut id = format!("perpetual.color{face_index}");
                while !ids.insert(id.clone()) {
                    id.push('_');
                }
                f.abilities.push(
                    serde_json::from_value(serde_json::json!({
                        "kind":"STATIC","abilityId":id,"effects":[{
                            "type":"CHAR","layer":"5","isCDA":true,"affected":{"ref":"SELF"},
                            "modification":{"op":"SET_COLORS","colors":colors}}]}))
                    .ok()?,
                );
            }
            for (index, grant) in self.grants.iter().enumerate() {
                if self.dropped.contains(&index) {
                    continue;
                }
                let mut grant = grant.clone();
                if let AbilityAST::Keyword(k) = &mut grant
                    && priced_from_card(k)
                    && let Some(params) = &mut k.params
                {
                    // CR 118.6. A card without a mana cost has no such cost to pay.
                    let Some(cost) = f.mana_cost.as_ref().filter(|c| !c.symbols().is_empty())
                    else {
                        continue;
                    };
                    params.remove("costFromMana");
                    let cost = serde_json::json!(cost);
                    params.insert(
                        "cost".into(),
                        crate::keywords::mana_cost_param(&k.keyword, &cost),
                    );
                }
                let base = match &mut grant {
                    AbilityAST::Triggered(a) => &mut a.base,
                    AbilityAST::Activated(a) => &mut a.base,
                    AbilityAST::Static(a) => &mut a.base,
                    AbilityAST::Replacement(a) => &mut a.base,
                    AbilityAST::Keyword(a) => &mut a.base,
                    AbilityAST::Spell(_) => return None,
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
            if let Some(cost) = &self.mana_cost {
                f.mana_cost = Some(cost.clone());
            }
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
        }
        def.seal().ok()
    }
}

/// An intensity belongs to one physical card. Its initial value is
/// printed on the face and is never inferred from the caller's value.
/// A card without a printed one starts at 0 ([`initial_intensity`]).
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

/// The intensity that a card with these abilities has before it intensifies.
pub(crate) fn initial_intensity(abilities: &[fineprint_dsl::ability::AbilityAST]) -> i32 {
    starting_intensity(abilities).unwrap_or_default()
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
