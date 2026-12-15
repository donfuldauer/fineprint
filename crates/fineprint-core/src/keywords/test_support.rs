// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Shared fixtures of the keyword macro unit tests (REQ-DSL-014). Synthetic keyword instances
// on synthetic cards with neutral ids such as `test.flier_2_2` (R5: no card data).

use std::collections::BTreeMap;

use fineprint_dsl::ability::{AbilityBase, KeywordInstanceAST};
use serde_json::Value;

use super::{Expansion, KeywordRegistry};

/// A keyword instance of `keyword` on the synthetic card `card` (ability id `"<card>.a0"`),
/// with `params` when it is a JSON object, none when it is `null`.
pub(super) fn kw(card: &str, keyword: &str, params: Value) -> KeywordInstanceAST {
    let mut k = KeywordInstanceAST::new(AbilityBase::new(format!("{card}.a0")), keyword);
    k.params = match params {
        Value::Object(m) => Some(m.into_iter().collect::<BTreeMap<_, _>>()),
        _ => None,
    };
    k
}

/// The expansion of `k` by the evergreen registry; panics on an error (test helper).
pub(super) fn expand(k: &KeywordInstanceAST) -> Expansion {
    KeywordRegistry::evergreen()
        .expand(k)
        .unwrap_or_else(|e| panic!("{} should expand: {e}", k.keyword))
}
