// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

//! What counts as reading a number that grows, construct by construct (REQ-LOOP-001; CR 104.4b;
//! docs/DECISIONS.md "#422 — Endless chains of state-based actions", decision 1).
//!
//! A table has one row a line: a name and a construct. In most of them `@` is a hole: with a part
//! that reads a life total or a charge counter in it the construct reads, and with a harmless part
//! it doesn't, so that no row passes for another reason. Every row has to decode.
use super::*;
use serde::de::DeserializeOwned;

type Test<T> = fn(&Reads<'_>, &T) -> bool;

/// What a table calls by a short name.
const NAMES: [(&str, &str); 8] = [
    ("<me>", r#"{"ref":"SELF"}"#),
    ("<you>", r#"{"ref":"CONTROLLER"}"#),
    ("<1>", r#"{"LITERAL":1}"#),
    ("<all>", r#"{"zones":["BATTLEFIELD"],"pred":"IS_CREATURE"}"#),
    ("<everyone>", r#"{"players":"ALL_PLAYERS"}"#),
    ("<end>", r#"{"kind":"UNTIL_END_OF_TURN"}"#),
    ("<do>", r#"[{"op":"DESTROY","objects":{"ref":"SELF"}}]"#),
    ("<rule>", r#""type":"RULE","kind":"MAX_HAND_SIZE""#),
];

/// What goes into a hole: a part that reads, and one that doesn't.
type Parts = (&'static str, &'static str);
const VALUE: Parts = (
    r#"{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}"#,
    "<1>",
);
const PREDICATE: Parts = (
    r#"{"pred":"COMPARE","cmp":"GE","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}},"rhs":<1>}"#,
    r#"{"pred":"IS_LAND"}"#,
);
const OBJECTS: Parts = (
    r#"{"zones":["BATTLEFIELD"],"pred":"HAS_COUNTER","kind":"charge"}"#,
    "<all>",
);
const PLAYER: Parts = (r#"{"ref":"CHOSEN","key":"k"}"#, "<you>");
const DO: Parts = (
    r#"[{"op":"DESTROY","objects":{"zones":["BATTLEFIELD"],"pred":"HAS_COUNTER","kind":"charge"}}]"#,
    "<do>",
);
const COST: Parts = (
    r#"{"cost":"PAY_LIFE","amount":<1>}"#,
    r#"{"cost":"TAP_SOURCE"}"#,
);
const KIND: Parts = (r#""charge""#, r#""test""#);

fn decode<T: DeserializeOwned>(name: &str, text: &str) -> T {
    let mut text = text.to_owned();
    for (short, long) in NAMES {
        text = text.replace(short, long);
    }
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}: {text}"))
}

fn with_reads<R>(face_down: bool, f: impl FnOnce(&Reads<'_>) -> R) -> R {
    let kinds: BTreeSet<String> = ["charge".to_owned()].into();
    f(&Reads {
        kinds: &kinds,
        face_down,
        hidden: false,
    })
}

/// The rows of `table`: a name, and what it is.
fn split(table: &str) -> impl Iterator<Item = (&str, &str)> {
    let rows = table.lines().map(str::trim).filter(|row| !row.is_empty());
    rows.map(|row| row.split_once(' ').expect("a name and a construct"))
}

fn check<T: DeserializeOwned>(f: Test<T>, expected: bool, name: &str, text: &str) {
    let x = decode::<T>(name, text);
    assert_eq!(with_reads(false, |r| f(r, &x)), expected, "{name}: {text}");
}

/// Every row reads with the first part in its hole, and doesn't with the second.
fn rows<T: DeserializeOwned>(f: Test<T>, parts: Parts, table: &str) {
    for (name, text) in split(table) {
        assert!(text.contains('@'), "{name}");
        check(f, true, name, &text.replace('@', parts.0));
        check(f, false, name, &text.replace('@', parts.1));
    }
}

/// Every row reads, or none does.
fn fixed<T: DeserializeOwned>(f: Test<T>, expected: bool, table: &str) {
    for (name, text) in split(table) {
        check(f, expected, name, text);
    }
}

/// `text` with each of `words` in its hole reads, or doesn't.
fn words<T: DeserializeOwned>(f: Test<T>, expected: bool, text: &str, words: &str) {
    for word in words.split_whitespace() {
        check(f, expected, word, &text.replace('@', word));
    }
}

/// REQ-LOOP-001; CR 104.4b: predicates.
#[test]
fn req_loop_001_predicates_that_read() {
    let f: Test<PredicateAST> = |r, x| r.predicate(x);
    let table = r#"
        and {"op":"AND","conditions":[{"pred":"IS_LAND"},@]}
        or {"op":"OR","conditions":[{"pred":"IS_LAND"},@]}
        not {"op":"NOT","condition":@}
    "#;
    rows(f, PREDICATE, table);
    let table = r#"
        hascounter_value {"pred":"HAS_COUNTER","kind":"z","cmp":"GE","value":@}
        manavalue {"pred":"MANA_VALUE","cmp":"GE","value":@}
        power {"pred":"POWER","cmp":"GE","value":@}
        toughness {"pred":"TOUGHNESS","cmp":"GE","value":@}
        compare_lhs {"pred":"COMPARE","cmp":"GE","lhs":@,"rhs":<1>}
        compare_rhs {"pred":"COMPARE","cmp":"GE","lhs":<1>,"rhs":@}
    "#;
    rows(f, VALUE, table);
    rows(f, KIND, r#"hascounter {"pred":"HAS_COUNTER","kind":@}"#);
    rows(
        f,
        OBJECTS,
        r#"controls_selector {"pred":"CONTROLS","selector":@}"#,
    );
    let table = r#"
        controlledby {"pred":"CONTROLLED_BY","player":@}
        ownedby {"pred":"OWNED_BY","player":@}
        maxspeed {"pred":"PLAYER_HAS_MAX_SPEED","player":@}
        controls_player {"pred":"CONTROLS","selector":<all>,"player":@}
    "#;
    rows(f, PLAYER, table);
    let table = r#"
        wascast {"pred":"WAS_CAST"}
        damage_turn {"pred":"DAMAGE_THIS_TURN","role":"RECEIVED"}
        sameas {"pred":"SAME_AS","ref":"CHOSEN","key":"k"}
        shares {"pred":"SHARES","attr":"COLOR","with":{"ref":"CHOSEN","key":"k"}}
    "#;
    fixed(f, true, table);
    let table = r#"
        sameas {"pred":"SAME_AS","ref":"SELF"}
        shares {"pred":"SHARES","attr":"CARD_TYPE","with":{"ref":"SELF"}}
        keyword {"pred":"HAS_KEYWORD","keyword":"FLYING"}
        designation {"pred":"HAS_DESIGNATION","kind":"charge"}
        text {"pred":"TEXT_TOKEN_MATCH","textToken":"t","value":"charge"}
    "#;
    fixed(f, false, table);
    let plain = "IS_CREATURE IS_LAND IS_PERMANENT IS_PLAYER IS_CARD_OR_TOKEN IS_TOKEN IS_COLORLESS
        IS_MULTICOLORED FACE_UP FACE_DOWN TAPPED UNTAPPED ATTACKING BLOCKING ENTERED_THIS_TURN";
    words(f, false, r#"{"pred":"@"}"#, plain);
    let named = "HAS_CARD_TYPE HAS_SUBTYPE HAS_SUPERTYPE HAS_COLOR";
    words(f, false, r#"{"pred":"@","value":{"name":"Test"}}"#, named);
}

/// REQ-LOOP-001; CR 104.4b: values.
#[test]
fn req_loop_001_values_that_read() {
    let f: Test<ValueExpressionAST> = |r, x| r.value(x);
    let table = r#"
        v_math_lhs {"MATH":{"op":"MIN","lhs":@,"rhs":<1>}}
        v_math_rhs {"MATH":{"op":"MIN","lhs":<1>,"rhs":@}}
    "#;
    rows(f, VALUE, table);
    let table = r#"
        v_count {"COUNT":@}
        v_distinct {"DISTINCT":{"attr":"CARD_TYPE","selector":@}}
    "#;
    rows(f, OBJECTS, table);
    let table = r#"
        v_attr_counters {"ATTR":{"ref":"SELF","attr":{"COUNTERS":@}}}
        v_pcounters {"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"COUNTERS":@}}}
    "#;
    rows(f, KIND, table);
    let table = r#"
        v_x "X"
        v_life {"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"LIFE"}}
        v_attr_ref {"ATTR":{"ref":"CHOSEN","key":"k","attr":"POWER"}}
        v_player_ref {"PLAYER_ATTR":{"ref":"CHOSEN","key":"k","attr":"HAND_SIZE"}}
        v_history {"HISTORY":{"LIFE_GAINED_THIS_TURN":{"player":<you>}}}
        v_memory {"MEMORY":"n"}
    "#;
    fixed(f, true, table);
    let of_me = "POWER TOUGHNESS MANA_VALUE COLOR_COUNT LOYALTY DEFENSE";
    words(f, false, r#"{"ATTR":{"ref":"SELF","attr":"@"}}"#, of_me);
    let of_you = "SPEED HAND_SIZE LIBRARY_SIZE GRAVEYARD_SIZE";
    words(
        f,
        false,
        r#"{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"@"}}"#,
        of_you,
    );
    let devotion = r#"devotion
        {"PLAYER_ATTR":{"ref":"CONTROLLER","attr":{"DEVOTION":[{"name":"W"}]}}}"#;
    fixed(f, false, &devotion.replace('\n', " "));
}

/// REQ-LOOP-001; CR 104.4b: references, players and selectors.
#[test]
fn req_loop_001_references_and_selectors_that_read() {
    let memory = r#"
        ref_lki {"ref":"SOURCE_LKI"}
        ref_chosen {"ref":"CHOSEN","key":"k"}
        ref_linked {"ref":"LINKED","linkId":"l"}
        ref_remembered {"ref":"REMEMBERED","key":"k"}
    "#;
    let quiet = r#"
        self {"ref":"SELF"}
        controller {"ref":"CONTROLLER"}
        owner {"ref":"OWNER"}
        active {"ref":"ACTIVE_PLAYER"}
        defending {"ref":"DEFENDING_PLAYER"}
        enchanted {"ref":"ENCHANTED"}
        equipped {"ref":"EQUIPPED"}
        attached {"ref":"ATTACHED_TO"}
        that_player {"ref":"THAT_PLAYER"}
        opponents {"ref":"EACH_OPPONENT"}
        target {"ref":"TARGET","slot":0}
        bound {"ref":"BOUND","var":"$a"}
    "#;
    for (expected, table) in [(true, memory), (false, quiet)] {
        fixed::<ReferenceAST>(|r, x| r.reference(x), expected, table);
        fixed::<PlayerSelectorAST>(|r, x| r.players(x), expected, table);
        fixed::<ObjectSelectorAST>(|r, x| r.objects(x), expected, table);
        fixed::<EventSubject>(|r, x| r.subject(x), expected, table);
    }
    fixed::<PlayerSelectorAST>(|r, x| r.players(x), false, "group <everyone>");
    fixed::<EventSubject>(|r, x| r.subject(x), false, "group <everyone>");
    let f: Test<ObjectSelectorAST> = |r, x| r.objects(x);
    rows(f, OBJECTS, "sel_pred @");
    let count = r#"sel_count {"zones":["BATTLEFIELD"],"count":@,"pred":"IS_CREATURE"}"#;
    rows(f, VALUE, count);
    rows::<EventSubject>(|r, x| r.subject(x), OBJECTS, "subject_obj @");
}

/// REQ-LOOP-001, REQ-CORE-004; CR 104.4b, 604.3: whatever asks for the power or toughness of cards
/// that can be hidden reads, whichever cards are there. Asking for something else doesn't.
#[test]
fn req_loop_001_req_core_004_the_size_of_hidden_cards_reads() {
    let all = |face_down: bool, zone: &str, what: &str| {
        let fill = |text: &str| text.replace("ZONE", zone).replace("SIZE", what);
        let sized = r#"{"zones":["ZONE"],"pred":"SIZE","cmp":"GE","value":<1>}"#;
        let nested = r#"{"op":"NOT","condition":{"pred":"CONTROLS","selector":@}}"#;
        let order = r#"{"zones":["ZONE"],"ordering":{"by":"SIZE","direction":"DESC"}}"#;
        let distinct = r#"{"DISTINCT":{"attr":"SIZE","selector":{"zones":["ZONE"]}}}"#;
        let each = r#"{"op":"FOR_EACH","iterator":{"zones":["ZONE"]},"bind":"$a","body":[
            {"op":"GAIN_LIFE","player":<you>,"amount":{"ATTR":{"ref":"BOUND","var":"$a","attr":"SIZE"}}}]}"#;
        // The same number as a bound in another selector.
        let number = r#"{"ATTR":{"ref":"BOUND","var":"$a","attr":"SIZE"}}"#;
        let bound =
            r#"{"COUNT":{"zones":["BATTLEFIELD"],"pred":"MANA_VALUE","cmp":"GE","value":@}}"#;
        assert!(each.contains(number));
        let counted = each.replace(number, &bound.replace('@', number));
        // The same with another loop around the body.
        let inside = |iterator: &str| {
            let body = r#""body":[{"op":"FOR_EACH","iterator":@,"bind":"$b","body":["#;
            let body = each.replace(r#""body":["#, &body.replace('@', iterator));
            fill(&format!("{body}]}}"))
        };
        with_reads(face_down, |r| {
            [
                r.objects(&decode("selector", &fill(sized))),
                r.predicate(&decode("nested", &fill(&nested.replace('@', sized)))),
                r.objects(&decode("ordering", &fill(order))),
                r.value(&decode("distinct", &fill(distinct))),
                r.instruction(&decode("each", &fill(each))),
                r.instruction(&decode("each_player", &inside("<everyone>"))),
                r.instruction(&decode("each_other", &inside("<all>"))),
                r.instruction(&decode("each_count", &fill(&counted))),
            ]
        })
    };
    for (always, zones) in [
        (true, ["HAND", "LIBRARY", "ANTE", "OUTSIDE_GAME"]),
        (false, ["EXILE", "GRAVEYARD", "STACK", "COMMAND"]),
    ] {
        for zone in zones {
            for what in ["POWER", "TOUGHNESS"] {
                assert_eq!(all(true, zone, what), [true; 8], "{zone} {what}");
                assert_eq!(all(false, zone, what), [always; 8], "{zone} {what}");
            }
            assert_eq!(all(true, zone, "MANA_VALUE"), [false; 8], "{zone}");
        }
    }
    for what in ["POWER", "TOUGHNESS", "MANA_VALUE"] {
        assert_eq!(all(true, "BATTLEFIELD", what), [false; 8], "{what}");
    }
}

/// REQ-LOOP-001; CR 104.4b: instructions that do only what an event shows read what their parts
/// read. Every other instruction reads, with harmless parts too; the list is complete.
#[test]
fn req_loop_001_instructions_that_read() {
    let f: Test<Instruction> = |r, x| r.instruction(x);
    let table = r#"
        gain_player {"op":"GAIN_LIFE","player":@,"amount":<1>}
        lose_player {"op":"LOSE_LIFE","player":@,"amount":<1>}
        draw_player {"op":"DRAW","player":@,"count":<1>}
        mill_player {"op":"MILL","player":@,"count":<1>}
        move_controller {"op":"MOVE","objects":<me>,"toZone":"BATTLEFIELD","underControlOf":@}
    "#;
    rows(f, PLAYER, table);
    let table = r#"
        gain_amount {"op":"GAIN_LIFE","player":<you>,"amount":@}
        lose_amount {"op":"LOSE_LIFE","player":<you>,"amount":@}
        draw_count {"op":"DRAW","player":<you>,"count":@}
        mill_count {"op":"MILL","player":<you>,"count":@}
        put_count {"op":"PUT_COUNTERS","objects":<me>,"kind":"z","count":@}
        remove_count {"op":"REMOVE_COUNTERS","objects":<me>,"kind":"z","count":@}
        damage_amount {"op":"DEAL_DAMAGE","source":<me>,"recipients":<me>,"amount":@}
        grouped_amount {"op":"DEAL_DAMAGE_GROUP","body":[{"op":"DEAL_DAMAGE","source":<me>,"recipients":<you>,"amount":<1>},{"op":"DEAL_DAMAGE","source":<me>,"recipients":<me>,"amount":@}]}
        repeat_times {"op":"REPEAT","times":@,"body":<do>}
        repeat_local {"op":"REPEAT","times":<1>,"withX":@,"body":<do>}
    "#;
    rows(f, VALUE, table);
    let table = r#"
        put_objects {"op":"PUT_COUNTERS","objects":@,"kind":"z","count":<1>}
        remove_objects {"op":"REMOVE_COUNTERS","objects":@,"kind":"z","count":<1>}
        move_objects {"op":"MOVE","objects":@,"toZone":"EXILE"}
        move_host {"op":"MOVE","objects":<me>,"toZone":"BATTLEFIELD","attachedTo":@}
        damage_source {"op":"DEAL_DAMAGE","source":@,"recipients":<me>,"amount":<1>}
        damage_recipients {"op":"DEAL_DAMAGE","source":<me>,"recipients":@,"amount":<1>}
        destroy_objects {"op":"DESTROY","objects":@}
        regenerate_objects {"op":"REGENERATE","objects":@}
        withdraw_objects {"op":"REMOVE_FROM_COMBAT","objects":@}
        block_objects {"op":"BECOME_BLOCKED","objects":@}
         sticker_objects {"op":"PUT_STICKER","objects":@}
        tap_objects {"op":"TAP_OR_UNTAP","objects":@,"action":"TAP"}
        foreach_iter {"op":"FOR_EACH","iterator":@,"bind":"$a","body":<do>}
    "#;
    rows(f, OBJECTS, table);
    rows(f, PREDICATE, r#"if_cond {"op":"IF","cond":@,"then":<do>}"#);
    let table = r#"
        if_then {"op":"IF","cond":{"pred":"IS_LAND"},"then":@}
        if_else {"op":"IF","cond":{"pred":"IS_LAND"},"then":<do>,"else":@}
        foreach_body {"op":"FOR_EACH","iterator":<all>,"bind":"$a","body":@}
        repeat_body {"op":"REPEAT","times":<1>,"body":@}
    "#;
    rows(f, DO, table);
    // Taking counters off reads their kind; putting them on doesn't.
    rows(
        f,
        KIND,
        r#"remove_kind {"op":"REMOVE_COUNTERS","objects":<me>,"kind":@,"count":<1>}"#,
    );
    fixed(
        f,
        false,
        r#"put_kind {"op":"PUT_COUNTERS","objects":<me>,"kind":"charge","count":<1>}"#,
    );
    let table = r#"
        move_choice {"op":"MOVE","objects":<me>,"toZone":"EXILE","choice":{"chooser":<you>,"kind":"OBJECTS","min":<1>,"max":<1>}}
        damage_choice {"op":"DEAL_DAMAGE","source":<me>,"recipients":<me>,"amount":<1>,"choice":{"chooser":<you>,"kind":"OBJECTS","min":<1>,"max":<1>}}
    "#;
    fixed(f, true, table);

    let by_parts = "DRAW MILL MOVE DEAL_DAMAGE DEAL_DAMAGE_GROUP GAIN_LIFE LOSE_LIFE DESTROY REGENERATE REMOVE_FROM_COMBAT BECOME_BLOCKED PUT_STICKER PUT_COUNTERS
        REMOVE_COUNTERS TAP_OR_UNTAP IF FOR_EACH REPEAT";
    let on_objects = "REVEAL COUNTER_SPELL COPY_SPELL_OR_ABILITY CHANGE_TARGETS CAST_FROM TRANSFORM
        CONVERT TURN_FACE_UP TURN_FACE_DOWN PHASE_OUT GOAD MELD MANIFEST CLOAK EXPLORE CONNIVE";
    let of_a_number = "AMASS INCUBATE EMPOWER_ALLY DISCOVER BLIGHT";
    let alone = "PROLIFERATE POPULATE VENTURE RING_TEMPTS CHAOS_ENSUES";
    let others = r#"
        DISCARD "player":<you>,"count":<1>
        SEARCH_LIBRARY "player":<you>,"selector":{"zones":["LIBRARY"]},"count":<1>,"toZone":"HAND"
        SHUFFLE "player":<you>
        LOOK_AT "objects":<me>,"player":<you>
        PUT_ON_TOP_OR_BOTTOM "objects":<me>,"player":<you>
        EXILE_UNTIL "objects":<me>,"duration":<end>
        PLAY_PERMISSION_GRANT "objects":<me>,"duration":<end>,"who":<you>
        FIGHT "first":<me>,"second":<me>
        BITE "source":<me>,"target":<me>
        SET_LIFE "player":<you>,"amount":<1>
        EXCHANGE_LIFE "first":<you>,"second":<you>
        CREATE_EMBLEM "player":<you>,"abilities":[{"kind":"TRIGGERED","abilityId":"listen","functionsIn":["COMMAND"],"trigger":{"mode":"EVENT","event":{"kind":"DIES"}},"effect":<do>}]
        PREVENT "duration":<end>
        REDIRECT_DAMAGE "from":<me>,"to":<you>,"duration":<end>
        SACRIFICE "player":<you>,"selector":<all>,"count":<1>
        MOVE_COUNTERS "from":<me>,"to":<me>,"kind":"z","count":<1>
        COPY_COUNTERS "objects":<me>
        REMOVE_SELECTED_COUNTERS "objects":<me>
        CREATE_TOKEN "tokenDef":"test.token","count":<1>
        CREATE_PREDEFINED_TOKEN "kind":"test"
        CREATE_COPY_TOKEN "of":<me>
        ATTACH "objects":<me>,"to":<me>
        GAIN_CONTROL "objects":<me>,"duration":<end>
        EXCHANGE_CONTROL "first":<me>,"second":<me>
        SET_DESIGNATION "kind":"test","value":true
        INCREASE_SPEED "player":<you>
        MUTATE_MERGE "objects":<me>,"onto":<me>
        WATERBEND "cost":[{"cost":"TAP_SOURCE"}]
        CREATE_CONTINUOUS_EFFECT "effects":[{<rule>}],"duration":<end>
        CREATE_DELAYED_TRIGGER "trigger":{"mode":"PHASE_STEP","step":"END","whose":<you>},"effect":<do>,"oneShot":true
        REFLEXIVE_TRIGGER "ifActionTaken":<do>,"effect":<do>
        REPEAT_WHILE "cond":{"pred":"IS_LAND"},"maxIter":2,"body":<do>
        MAY "player":<you>,"body":<do>
        UNLESS "payer":<you>,"cost":[{"cost":"TAP_SOURCE"}],"body":<do>
        CHOOSE_MODE "chooser":<you>,"min":1,"max":1,"modes":[{"id":"m","effect":<do>}]
        VOTE "voters":<everyone>,"choice":{"chooser":<you>,"kind":"OBJECTS","min":<1>,"max":<1>},"store":"test.votes"
        REMEMBER "key":"test.key","into":"MEMORY","value":<1>
        NATIVE_EFFECT "id":"native.turn.end_turn","version":1,"params":{}
        FOLLOW_DAMAGE "bind":"$dealt","body":[{"op":"DEAL_DAMAGE","source":<me>,"recipients":<you>,"amount":<1>},{"op":"DRAW","player":<you>,"count":<1>}]
        FOLLOW_MOVE "bind":"$after","body":[{"op":"MILL","player":<you>,"count":<1>},{"op":"MOVE","objects":{"ref":"BOUND","var":"$after"},"toZone":"EXILE"}]
        RANDOM_TRIAL "player":<you>,"action":"ROLL_DIE"
        LIBRARY_UNTIL "player":<you>,"filter":{"pred":"IS_LAND"},"body":<do>
        CHOOSE_FROM "choice":{"kind":"OBJECTS","chooser":<you>,"candidates":{"SELECTOR":<me>},"min":<1>,"max":<1>},"bind":"$group","body":<do>
    "#;
    words(f, true, r#"{"op":"@","objects":<me>}"#, on_objects);
    words(f, true, r#"{"op":"@","n":<1>}"#, of_a_number);
    words(f, true, r#"{"op":"@"}"#, alone);
    for (op, members) in split(others) {
        check(f, true, op, &format!(r#"{{"op":"{op}",{members}}}"#));
    }
    let named = [by_parts, on_objects, of_a_number, alone];
    let named = named.into_iter().flat_map(str::split_whitespace);
    let mut all: Vec<&str> = named.chain(split(others).map(|(op, _)| op)).collect();
    all.sort_unstable();
    let mut expected = Instruction::NAMES.to_vec();
    expected.sort_unstable();
    assert_eq!(all, expected);
}

/// REQ-LOOP-001; CR 104.4b, 119.4, 122.1: costs.
#[test]
fn req_loop_001_costs_that_read() {
    let f: Test<CostAST> = |r, x| r.cost(x);
    let table = r#"
        c_tap_sel {"cost":"TAP_OBJECTS","selector":@,"count":<1>}
        c_sacrifice_sel {"cost":"SACRIFICE","selector":@,"count":<1>}
        c_return {"cost":"RETURN_TO_HAND","selector":@}
    "#;
    rows(f, OBJECTS, table);
    let table = r#"
        c_tap_count {"cost":"TAP_OBJECTS","selector":<all>,"count":@}
        c_sacrifice_count {"cost":"SACRIFICE","selector":<all>,"count":@}
    "#;
    rows(f, VALUE, table);
    rows(
        f,
        COST,
        r#"c_composite {"cost":"COMPOSITE","costs":[{"cost":"FORAGE"},@]}"#,
    );
    let table = r#"
        c_paylife {"cost":"PAY_LIFE","amount":<1>}
        c_remove {"cost":"REMOVE_COUNTERS","from":<me>,"kind":"z","amount":<1>}
        c_energy {"cost":"PAY_ENERGY","amount":<1>}
        c_loyalty {"cost":"LOYALTY","delta":<1>}
        c_discard {"cost":"DISCARD","selector":<all>,"count":<1>}
        c_exile {"cost":"EXILE_FROM_ZONE","zone":"GRAVEYARD","selector":<all>,"count":<1>}
        c_put {"cost":"PUT_COUNTERS","on":<me>,"kind":"z","amount":<1>}
        c_reveal {"cost":"REVEAL","selector":<all>}
        c_evidence {"cost":"COLLECT_EVIDENCE","n":<1>}
    "#;
    fixed(f, true, table);
    let table = r#"
        c_mana {"cost":"PAY_MANA","mana":"{1}"}
        c_waterbend {"cost":"WATERBEND","mana":"{1}"}
        c_tap {"cost":"TAP_SOURCE"}
        c_untap {"cost":"UNTAP_SOURCE"}
        c_forage {"cost":"FORAGE"}
    "#;
    fixed(f, false, table);
}

/// REQ-LOOP-001; CR 104.4b, 604.1: static and keyword abilities. Triggered, activated and spell
/// abilities are no readers.
#[test]
fn req_loop_001_abilities_that_read() {
    let f: Test<AbilityAST> = |r, x| r.ability(x);
    let table = r#"
        static_condition {"kind":"STATIC","abilityId":"a","condition":@,"effects":[{<rule>}]}
        kw_condition {"kind":"KEYWORD","abilityId":"a","keyword":"FLYING","condition":@}
    "#;
    rows(f, PREDICATE, table);
    let of = |effect: &str| format!(r#"{{"kind":"STATIC","abilityId":"a","effects":[{effect}]}}"#);
    let one = |parts: Parts, name: &str, effect: &str| {
        rows(f, parts, &format!("{name} {}", of(effect)));
    };
    let size = |affected: &str, power: &str, toughness: &str| {
        format!(
            r#"{{"type":"CHAR","layer":"7c","affected":{affected},"modification":
                {{"op":"MODIFY_PT","power":{power},"toughness":{toughness}}}}}"#
        )
        .replace('\n', "")
    };
    one(OBJECTS, "char_affected", &size("@", "0", "0"));
    one(VALUE, "char_pt", &size("<all>", "@", "0"));
    one(VALUE, "char_toughness", &size("<all>", "0", "@"));
    let table = r#"
        player_affected {"type":"PLAYER","affected":@,"modification":{"op":"TEST_OP"}}
    "#;
    for (name, effect) in split(table) {
        one(PLAYER, name, effect);
    }
    let table = r#"
        player_param_value {"type":"PLAYER","affected":<you>,"modification":{"op":"TEST_OP","amount":@}}
        rule_param_value {<rule>,"amount":@}
    "#;
    for (name, effect) in split(table) {
        one(VALUE, name, effect);
    }
    one(COST, "rule_cost", r#"{<rule>,"cost":[@]}"#);
    let op = r#"{"type":"PLAYER","affected":<you>,"modification":{"op":"@"}}"#;
    one(("SET_LIFE_X", "TEST_OP"), "player_op", op);
    let key: Parts = ("perLife", "perTurn");
    let table = r#"
        player_param_key {"type":"PLAYER","affected":<you>,"modification":{"op":"TEST_OP","@":1}}
        rule_param_key {<rule>,"@":1}
    "#;
    for (name, effect) in split(table) {
        one(key, name, effect);
    }
    fixed(
        f,
        true,
        r#"kw_unknown {"kind":"KEYWORD","abilityId":"a","keyword":"ZZZ_UNKNOWN"}"#,
    );
    let table = r#"
        spell {"kind":"SPELL","abilityId":"a","effect":@}
        activated {"kind":"ACTIVATED","abilityId":"a","cost":[{"cost":"PAY_LIFE","amount":<1>}],"effect":@}
        triggered {"kind":"TRIGGERED","abilityId":"a","trigger":{"mode":"EVENT","event":{"kind":"LIFE_GAINED"}},"effect":@}
    "#;
    fixed(f, false, &table.replace('@', DO.0));
}

/// REQ-LOOP-001; CR 104.4b: free-form parameters. A word that names such a number reads, whatever
/// its case, and so does a document that nothing decodes.
#[test]
fn req_loop_001_free_form_parameters_that_read() {
    let f: Test<AbilityAST> = |r, x| r.ability(x);
    let of = |value: &str| {
        format!(r#"{{"kind":"STATIC","abilityId":"a","effects":[{{<rule>,"zzz":{value}}}]}}"#)
    };
    for (name, parts, value) in [
        ("j_value", VALUE, "@"),
        ("j_array", VALUE, "[1,@]"),
        ("j_pred", PREDICATE, "@"),
        ("j_subject", OBJECTS, "@"),
        ("j_cost", COST, "@"),
        ("j_kindword", KIND, "@"),
        (
            "j_ability",
            PREDICATE,
            r#"{"kind":"STATIC","abilityId":"b","condition":@,"effects":[{<rule>}]}"#,
        ),
    ] {
        rows(f, parts, &format!("{name} {}", of(value)));
    }
    fixed(f, true, &format!("j_unknown {}", of(r#"{"foo":1}"#)));
    let word = of(r#""@""#);
    let read = "LIFE_TOTAL life_total COUNTERS_ON HISTORY_Q MEMORY_Q REMEMBER_Q NATIVE_Q X x charge
        CHARGE";
    words(f, true, &word, read);
    let known = "CANT_GAIN_LIFE CANT_LOSE_LIFE LIFELINK LIFE_GAINED LIFE_LOST TEST";
    words(f, false, &word, known);
    words(f, false, &of("@"), "true 3");
}

/// REQ-LOOP-001; CR 104.4b, 614.1: replacement abilities, in what they match and in what they do.
#[test]
fn req_loop_001_replacements_that_read() {
    let f: Test<AbilityAST> = |r, x| r.ability(x);
    let of = |rest: &str| format!(r#"{{"kind":"REPLACEMENT","abilityId":"a",{rest}}}"#);
    let drawn = r#""match":{"event":"DRAWN","affected":<everyone>}"#;
    let skip = r#""replaceWith":[{"op":"SKIP"}]"#;
    let filter = |filters: &str| {
        let matched = r#""match":{"event":"ZONE_CHANGE","affected":<me>,"filters":"#;
        of(&format!("{matched}{{{filters}}}}},{skip}"))
    };
    let by = |op: &str| of(&format!(r#"{drawn},"replaceWith":[{op}]"#));
    let moved = r#""match":{"event":"ZONE_CHANGE","affected":@}"#;
    let damage = r#""match":{"event":"DAMAGE_DEALT","affected":<everyone>}"#;
    let prevent = r#""replaceWith":[{"op":"PREVENT","amount":@}]"#;
    let name: Parts = ("LIFE_TOTAL", "TEST");
    let key: Parts = ("lifeAtLeast", "atLeast");
    for (row, parts, text) in [
        (
            "r_condition",
            PREDICATE,
            of(&format!(r#"{drawn},{skip},"condition":@"#)),
        ),
        ("r_subject", OBJECTS, of(&format!("{moved},{skip}"))),
        ("r_filter_key", key, filter(r#""@":3"#)),
        ("r_filter_name", name, filter(r#""zzz":"@""#)),
        ("r_filter_pred", PREDICATE, filter(r#""zzz":@"#)),
        (
            "r_modify",
            PREDICATE,
            by(r#"{"op":"MODIFY_EVENT","set":{"zzz":@}}"#),
        ),
        ("r_instead", DO, by(r#"{"op":"INSTEAD","instructions":@}"#)),
        ("r_prevent", VALUE, of(&format!("{damage},{prevent}"))),
    ] {
        rows(f, parts, &format!("{row} {text}"));
    }
    let choose = by(r#"{"op":"CHOOSE","choice":{"chooser":<you>,"kind":"COLOR"},"store":"k"}"#);
    let shield = of(&format!(r#"{drawn},{skip},"shield":{{"uses":1}}"#));
    fixed(f, true, &format!("r_choose {choose}"));
    // It does nothing in play (docs/DECISIONS.md "#451").
    fixed(f, false, &format!("r_shield {shield}"));
    // The kind of counters being put isn't how many there are.
    let quiet = filter(r#""kind":"charge","flag":true,"any":"ANY","to":"EXILE""#);
    fixed(f, false, &format!("r_filter_other {quiet}"));
}

/// REQ-LOOP-001; CR 104.4b, 611.2, 613.1, 707.2: live effects. What they copy or give can read: an
/// ability, or a power or toughness.
#[test]
fn req_loop_001_live_effects_that_read() {
    use crate::objects::Characteristics;
    let layer = |m: &LayerModification| with_reads(false, |r| r.layer(m));
    for (number, expected) in [(VALUE.0, true), (VALUE.1, false)] {
        let ability = r#"{"kind":"STATIC","abilityId":"a","effects":[{<rule>,"amount":@}]}"#;
        let ability: AbilityAST = decode("ability", &ability.replace('@', number));
        let value: ValueExpressionAST = decode("value", number);
        let blank = crate::layouts::FaceDownProfile::default_2_2()
            .characteristics()
            .clone();
        for (part, c) in [
            (
                "ability",
                Characteristics {
                    abilities: vec![ability.clone()],
                    ..blank.clone()
                },
            ),
            (
                "power",
                Characteristics {
                    power: Some(value.clone()),
                    ..blank.clone()
                },
            ),
            (
                "toughness",
                Characteristics {
                    toughness: Some(value.clone()),
                    ..blank.clone()
                },
            ),
        ] {
            let c = Box::new(c);
            let copy = LayerModification::CopyValues(c.clone());
            assert_eq!(layer(&copy), expected, "l_copy {part}");
            let face_down = LayerModification::FaceDown(c.clone());
            assert_eq!(layer(&face_down), expected, "l_facedown {part}");
            let from = LayerModification::CopyValuesWithProvenance {
                characteristics: c,
                provenance: Default::default(),
            };
            assert_eq!(layer(&from), expected, "l_provenance {part}");
        }
        for (row, e) in [
            ("l_ex_ability", CopyException::GainAbility(ability.clone())),
            ("l_ex_power", CopyException::SetPower(value.clone())),
            ("l_ex_toughness", CopyException::SetToughness(value)),
        ] {
            let quiet = CopyException::AddCardTypes(["Test".to_owned()].into());
            let m = LayerModification::ApplyCopyExceptions(vec![quiet, e]);
            assert_eq!(layer(&m), expected, "{row}");
        }
        let gives = LayerModification::AddAbility(ability);
        assert_eq!(layer(&gives), expected, "l_addability");
    }
    for (p, expected) in [(PREDICATE.0, true), (PREDICATE.1, false)] {
        let hook = ExpiryHook::WhilePredicateHolds(decode("expiry", p));
        assert_eq!(with_reads(false, |r| r.expiry(&hook)), expected, "expiry");
    }
    assert!(!with_reads(false, |r| r.expiry(&ExpiryHook::Never)));
}
