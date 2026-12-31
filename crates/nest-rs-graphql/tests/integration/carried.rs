//! async-graphql's carriers, a `MaybeUndefined` and a `Json`, held to the rules
//! of the value they hold, alone or in a list, the probe called as an expansion calls it. Here and
//! not beside the impls: the crate's unit tests link it twice, through
//! nest-rs-testing, and two `Carried` reaches are E0283 at every probe.

use std::collections::{BTreeMap, BTreeSet, HashSet, LinkedList, VecDeque};

use async_graphql::{Json, MaybeUndefined};
use nest_rs_graphql::__private::PipeError;
use nest_rs_graphql::__private::rules::{HeldRules, HeldRun as _};
use serde_json::{Value, json};
use validator::Validate;

macro_rules! validated {
    ($value:expr) => {
        (&HeldRules::<_, false, false>($value))
            .__nestrs_run()
            .map_err(PipeError::from)
    };
}

#[derive(Validate, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Guarded {
    #[validate(length(min = 1))]
    name: String,
}

fn guarded(name: &str) -> Guarded {
    Guarded {
        name: name.to_owned(),
    }
}

fn length() -> Value {
    json!({ "name": [{ "code": "length" }] })
}

#[test]
fn a_maybe_undefined_is_held_to_the_rules_of_the_value_it_holds() {
    let Err(err) = validated!(&MaybeUndefined::Value(guarded(""))) else {
        panic!("the value it holds must fail the length rule");
    };
    assert_eq!(err.details(), Some(length()));

    let kept = MaybeUndefined::Value(guarded("x"));
    assert!(validated!(&kept).is_ok());
    let null = MaybeUndefined::<Guarded>::Null;
    assert!(validated!(&null).is_ok());
    let undefined = MaybeUndefined::<Guarded>::Undefined;
    assert!(validated!(&undefined).is_ok());
    let unruled = MaybeUndefined::Value(3_u8);
    assert!(validated!(&unruled).is_ok());

    let listed = MaybeUndefined::Value(vec![Some(guarded(""))]);
    let Err(err) = validated!(&listed) else {
        panic!("the list's first item must fail the length rule");
    };
    assert_eq!(err.details(), Some(json!({ "0": length() })));
}

#[test]
fn a_json_argument_is_held_to_the_rules_of_the_value_it_holds() {
    let refused = Json(guarded(""));
    assert!(validated!(&refused).is_err());
    let kept = Json(guarded("x"));
    assert!(validated!(&kept).is_ok());
    let unruled = Json(3_u8);
    assert!(validated!(&unruled).is_ok());

    let keyed = Json(BTreeMap::from([("draft".to_owned(), guarded(""))]));
    let Err(err) = validated!(&keyed) else {
        panic!("the value under `draft` must fail the length rule");
    };
    assert_eq!(err.details(), Some(json!({ "0": length() })));
}

#[test]
fn a_carrier_inside_an_option_or_a_map_is_held() {
    let optional = Some(MaybeUndefined::Value(guarded("")));
    assert!(validated!(&optional).is_err());
    let keyed = BTreeMap::from([("draft".to_owned(), Json(guarded("")))]);
    assert!(validated!(&keyed).is_err());
}

#[test]
fn a_carrier_inside_a_list_is_held_at_its_position() {
    let listed = vec![Json(guarded("x")), Json(guarded(""))];
    let Err(err) = validated!(&listed) else {
        panic!("the second item must fail the length rule");
    };
    assert_eq!(err.details(), Some(json!({ "1": length() })));

    let undefined = vec![
        MaybeUndefined::Undefined,
        MaybeUndefined::Null,
        MaybeUndefined::Value(guarded("")),
    ];
    let Err(err) = validated!(&undefined) else {
        panic!("the third item must fail the length rule");
    };
    assert_eq!(err.details(), Some(json!({ "2": length() })));

    let nested = vec![vec![Json(guarded(""))]];
    let Err(err) = validated!(&nested) else {
        panic!("the inner list's first item must fail the length rule");
    };
    assert_eq!(err.details(), Some(json!({ "0": { "0": length() } })));

    let boxed = vec![Json(guarded(""))].into_boxed_slice();
    let Err(err) = validated!(&boxed) else {
        panic!("the boxed slice's first item must fail the length rule");
    };
    assert_eq!(err.details(), Some(json!({ "0": length() })));

    let kept = vec![Json(guarded("x"))];
    assert!(validated!(&kept).is_ok());
    let unruled = vec![Json(3_u8)];
    assert!(validated!(&unruled).is_ok());
}

#[test]
fn every_list_async_graphql_decodes_answers_for_a_carrier_it_holds() {
    let expected = json!({ "0": length() });
    let deque = VecDeque::from([Json(guarded(""))]);
    let linked = LinkedList::from([Json(guarded(""))]);
    let hashed = HashSet::from([Json(guarded(""))]);
    let ordered = BTreeSet::from([MaybeUndefined::Value(guarded(""))]);
    let array = [Json(guarded(""))];
    for (list, refused) in [
        ("VecDeque", validated!(&deque)),
        ("LinkedList", validated!(&linked)),
        ("HashSet", validated!(&hashed)),
        ("BTreeSet", validated!(&ordered)),
        ("array", validated!(&array)),
    ] {
        let Err(err) = refused else {
            panic!("the {list}'s item must fail the length rule");
        };
        assert_eq!(err.details().as_ref(), Some(&expected), "{list}");
    }
}
