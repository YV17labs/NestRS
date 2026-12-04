//! async-graphql's carriers, a `MaybeUndefined` and a `Json`, held to the rules
//! of the value they hold, the probe called as an expansion calls it. Here and
//! not beside the impls: the crate's unit tests link it twice, through
//! nest-rs-testing, and two `Carried` reaches are E0283 at every probe.
#![expect(
    clippy::needless_borrow,
    reason = "each probe is called as an expansion calls it, whichever choice resolves"
)]

use std::collections::BTreeMap;

use async_graphql::{Json, MaybeUndefined};
use nest_rs_graphql::__private::{DeclaredRules as _, NoRules as _, ValidateProbe};
use serde_json::{Value, json};
use validator::Validate;

#[derive(Validate)]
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
    let Err(err) = (&ValidateProbe(&MaybeUndefined::Value(guarded("")))).maybe_validate() else {
        panic!("the value it holds must fail the length rule");
    };
    assert_eq!(err.details(), Some(&length()));

    let kept = MaybeUndefined::Value(guarded("x"));
    assert!((&ValidateProbe(&kept)).maybe_validate().is_ok());
    let null = MaybeUndefined::<Guarded>::Null;
    assert!((&ValidateProbe(&null)).maybe_validate().is_ok());
    let undefined = MaybeUndefined::<Guarded>::Undefined;
    assert!((&ValidateProbe(&undefined)).maybe_validate().is_ok());
    let unruled = MaybeUndefined::Value(3_u8);
    assert!((&ValidateProbe(&unruled)).maybe_validate().is_ok());

    let listed = MaybeUndefined::Value(vec![Some(guarded(""))]);
    let Err(err) = (&ValidateProbe(&listed)).maybe_validate() else {
        panic!("the list's first item must fail the length rule");
    };
    assert_eq!(err.details(), Some(&json!({ "0": length() })));
}

#[test]
fn a_json_argument_is_held_to_the_rules_of_the_value_it_holds() {
    let refused = Json(guarded(""));
    assert!((&ValidateProbe(&refused)).maybe_validate().is_err());
    let kept = Json(guarded("x"));
    assert!((&ValidateProbe(&kept)).maybe_validate().is_ok());
    let unruled = Json(3_u8);
    assert!((&ValidateProbe(&unruled)).maybe_validate().is_ok());

    let keyed = Json(BTreeMap::from([("draft".to_owned(), guarded(""))]));
    let Err(err) = (&ValidateProbe(&keyed)).maybe_validate() else {
        panic!("the value under `draft` must fail the length rule");
    };
    assert_eq!(err.details(), Some(&json!({ "0": length() })));
}

#[test]
fn a_carrier_inside_an_option_or_a_map_is_held() {
    let optional = Some(MaybeUndefined::Value(guarded("")));
    assert!((&ValidateProbe(&optional)).maybe_validate().is_err());
    let keyed = BTreeMap::from([("draft".to_owned(), Json(guarded("")))]);
    assert!((&ValidateProbe(&keyed)).maybe_validate().is_err());
}
