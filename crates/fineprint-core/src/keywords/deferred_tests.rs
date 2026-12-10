// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! Tests for the deferred keyword list (REQ-DSL-014, REQ-ING-005).

use fineprint_dsl::vocab::RulesVocabulary;

use super::{DEFERRED_KEYWORDS, KeywordRegistry, deferred_keyword};

// REQ-DSL-014: ids are ascending and so unique.
#[test]
fn req_dsl_014_deferred_list_ascending_unique() {
    assert_eq!(DEFERRED_KEYWORDS.len(), 3);
    for w in DEFERRED_KEYWORDS.windows(2) {
        assert!(w[0].id < w[1].id, "{} !< {}", w[0].id, w[1].id);
    }
}

// REQ-DSL-014: lookups hit and miss.
#[test]
fn req_dsl_014_deferred_lookup() {
    for d in DEFERRED_KEYWORDS {
        assert_eq!(deferred_keyword(d.id), Some(d));
        assert!(!d.cr_rules.is_empty());
        assert!(!d.reason.is_empty());
        assert!(!d.milestone.is_empty());
    }
    assert_eq!(deferred_keyword("FLYING"), None);
    assert_eq!(deferred_keyword(""), None);
}

// REQ-DSL-014: every deferred id is a vocabulary keyword ability with equal name and rule ref.
#[test]
fn req_dsl_014_deferred_matches_vocabulary() {
    let vocab = RulesVocabulary::bundled().expect("bundled vocabulary");
    for d in DEFERRED_KEYWORDS {
        let k = vocab
            .keyword_ability(d.id)
            .expect("keyword ability in vocab");
        assert_eq!(k.name, d.name);
        assert_eq!(k.rule_ref, d.cr_ref);
        assert!(
            d.cr_rules
                .iter()
                .all(|r| r.starts_with(d.cr_ref) || r.starts_with("718"))
        );
    }
}

// REQ-DSL-014: no deferred keyword has a macro.
#[test]
fn req_dsl_014_deferred_not_registered() {
    let reg = KeywordRegistry::with_all();
    for d in DEFERRED_KEYWORDS {
        assert!(reg.get(d.id).is_none(), "{} is registered", d.id);
    }
}
