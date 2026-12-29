//! Validation at the edge, with no wrapper: every edge's tail probes each
//! value it decoded, once its guards and class gate admitted the caller and
//! before any pipe runs over it, and runs the rules of every value it carries,
//! through the shapes [`rules`](crate::rules) reaches.
//!
//! The probe is autoref specialization, resolved where the expansion names a
//! concrete type: `(&ValidateProbe(&arg)).maybe_validate()` runs the rules the
//! argument is held to (`rules`), and is a compile-time no-op for a type held
//! to none. The two traits must be in scope at the call site; the expansion
//! imports them.

use std::collections::BTreeMap;

use nest_rs_core::__private::{said_errors, sentence};
use serde_json::{Map, Value};
use validator::{ValidationError, ValidationErrors, ValidationErrorsKind};

use crate::PipeError;
use crate::rules::Rules;

/// A `validator` failure as the refusal every edge renders: `validation failed`,
/// its fields under `details`, none of the submitted values
/// ([`validation_details`]).
///
/// A hand-written check answers like a decorated edge through it:
///
/// ```
/// use nest_rs_core::Secret;
/// use nest_rs_pipes::PipeError;
/// use validator::Validate;
///
/// #[derive(Validate)]
/// struct Signup {
///     #[validate(length(min = 8))]
///     password: Secret<String>,
/// }
///
/// let refused = Signup { password: "hunter2".into() }
///     .validate()
///     .map_err(PipeError::from)
///     .unwrap_err();
/// assert_eq!(refused.message(), "validation failed");
/// assert!(!refused.details().unwrap().to_string().contains("hunter2"));
/// ```
impl From<ValidationErrors> for PipeError {
    fn from(errors: ValidationErrors) -> Self {
        PipeError::with_details(sentence::VALIDATION_FAILED, written_details(&errors))
    }
}

/// The wire-safe JSON for a `validator` failure, each message in the reader's language.
///
/// Always an object, `{}` when nothing failed, its failing fields in the order
/// of their names. A field's own failures are a list of `{ "code", "message" }`,
/// the `message` present only where its rule carries one, as every rule of an
/// `#[input]` does; a nested value's are that value's object; a list's are an
/// object keyed by each failing item's decimal position, and a list validated as
/// the value itself answers by position alone; any other value a walk reaches answers by its position in
/// that walk. A field may take any name, `params`, `message` and `code`
/// included: what a key holds is read off its kind, the one name read being
/// `validator`'s own list key, alone over a list.
///
/// A rule's parameters are never written: they echo submitted input
/// (`params.value`, `params.other`, a bound reading another field). Any layer
/// putting `ValidationErrors` on a wire must use it.
///
/// ```
/// use validator::Validate;
///
/// #[derive(Validate)]
/// struct Filter {
///     #[validate(length(min = 1))]
///     query: String,
/// }
///
/// #[derive(Validate)]
/// struct Search {
///     #[validate(nested)]
///     params: Filter,
/// }
///
/// let errors = Search { params: Filter { query: String::new() } }
///     .validate()
///     .unwrap_err();
/// assert_eq!(
///     nest_rs_pipes::validation_details(&errors),
///     serde_json::json!({ "params": { "query": [{ "code": "length" }] } }),
/// );
/// ```
pub fn validation_details(errors: &ValidationErrors) -> Value {
    said_errors(written_details(errors))
}

/// [`validation_details`] as each rule carries its message, which an edge says: what a
/// refusal is built from, so its record reads in English.
pub fn written_details(errors: &ValidationErrors) -> Value {
    object(errors)
}

fn object(errors: &ValidationErrors) -> Value {
    Value::Object(match unnamed_list(errors) {
        Some(items) => positions(items),
        None => fields(errors)
            .into_iter()
            .map(|(field, said)| (field.to_owned(), said))
            .collect(),
    })
}

/// The key `validator` files a list's failures under when the list is validated
/// as a value, an argument or an item of another list, where no field names it
/// (`.claude/upstream/validator.md`), and the key `rules` files its own walks
/// under.
pub(crate) const UNNAMED_LIST: &str = "_tmp_validator";

/// The failing items of a list validated as a value. The key is read as a list
/// only alone and over a list, so no failure beside it is dropped.
fn unnamed_list(errors: &ValidationErrors) -> Option<&BTreeMap<usize, Box<ValidationErrors>>> {
    match errors.errors().get(UNNAMED_LIST) {
        Some(ValidationErrorsKind::List(items)) if errors.errors().len() == 1 => Some(items),
        _ => None,
    }
}

/// Sorted by name: `validator` holds the fields in a `HashMap`, whose order
/// changes with every refusal, and a `Map` built with `serde_json/preserve_order`
/// keeps the order it is given.
fn fields(errors: &ValidationErrors) -> Vec<(&str, Value)> {
    let mut fields: Vec<(&str, Value)> = errors
        .errors()
        .iter()
        .map(|(field, kind)| {
            let said = match kind {
                ValidationErrorsKind::Field(failures) => {
                    Value::Array(failures.iter().map(failure).collect())
                }
                ValidationErrorsKind::Struct(nested) => object(nested),
                ValidationErrorsKind::List(items) => Value::Object(positions(items)),
            };
            (field.as_ref(), said)
        })
        .collect();
    fields.sort_unstable_by_key(|(field, _)| *field);
    fields
}

fn positions(items: &BTreeMap<usize, Box<ValidationErrors>>) -> Map<String, Value> {
    items
        .iter()
        .map(|(position, nested)| (position.to_string(), object(nested)))
        .collect()
}

/// A failed rule: its code, and its message when it declares one, `required` saying the
/// framework's, since a wire type's schema refuses one beside that rule. Its
/// parameters are never read; a code or message a custom rule builds from the
/// value is that rule's to keep free of it.
fn failure(error: &ValidationError) -> Value {
    let mut said = Map::new();
    said.insert("code".to_owned(), Value::String(error.code.to_string()));
    let missing = || (error.code == "required").then_some(sentence::REQUIRED);
    if let Some(message) = error.message.as_deref().or_else(missing) {
        said.insert("message".to_owned(), Value::String(message.to_string()));
    }
    Value::Object(said)
}

/// A borrowed decoded argument, wrapped so method resolution picks
/// [`DeclaredRules`] over [`NoRules`].
pub struct ValidateProbe<'a, T>(pub &'a T);

impl<T> Clone for ValidateProbe<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for ValidateProbe<'_, T> {}

/// First choice: the argument is held to rules ([`Rules`]), which run.
pub trait DeclaredRules<Reach> {
    /// Run the rules the argument, or each value it holds, declares.
    fn maybe_validate(&self) -> Result<(), PipeError>;
}

impl<T, Reach> DeclaredRules<Reach> for ValidateProbe<'_, T>
where
    T: Rules<Reach>,
{
    fn maybe_validate(&self) -> Result<(), PipeError> {
        <T as Rules<Reach>>::check(self.0).map_err(PipeError::from)
    }
}

/// Last choice: a type declaring no rules, which nothing checks.
pub trait NoRules {
    /// Accept the argument.
    fn maybe_validate(self) -> Result<(), PipeError>;
}

impl<T> NoRules for ValidateProbe<'_, T> {
    fn maybe_validate(self) -> Result<(), PipeError> {
        Ok(())
    }
}

#[cfg(test)]
#[expect(
    clippy::needless_borrow,
    reason = "each probe is called as an expansion calls it, whichever choice resolves"
)]
mod tests {
    use super::*;
    use std::collections::HashMap;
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

    struct Plain {
        _name: String,
    }

    #[test]
    fn a_validate_type_that_passes_is_ok() {
        let ok = guarded("x");
        assert!((&ValidateProbe(&ok)).maybe_validate().is_ok());
    }

    #[test]
    fn a_validate_type_that_fails_surfaces_the_error_with_details() {
        let bad = guarded("");
        let Err(err) = (&ValidateProbe(&bad)).maybe_validate() else {
            panic!("empty name must fail the length rule");
        };
        assert_eq!(err.message(), "validation failed");
        assert!(err.details().is_some(), "field-level details are carried");
    }

    #[test]
    fn an_optional_value_is_validated_when_it_is_there() {
        let given = Some(guarded(""));
        assert!((&ValidateProbe(&given)).maybe_validate().is_err());
        let absent: Option<Guarded> = None;
        assert!((&ValidateProbe(&absent)).maybe_validate().is_ok());
        let plain = Some(3_u8);
        assert!((&ValidateProbe(&plain)).maybe_validate().is_ok());
    }

    #[test]
    fn a_list_is_validated_item_by_item() {
        let listed = vec![guarded("x"), guarded("")];
        let Err(err) = (&ValidateProbe(&listed)).maybe_validate() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(
            err.details(),
            Some(serde_json::json!({ "1": { "name": [{ "code": "length" }] } }))
        );
    }

    #[test]
    fn an_optional_list_reads_as_its_list_does() {
        let listed = Some(vec![guarded("x"), guarded("")]);
        let Err(err) = (&ValidateProbe(&listed)).maybe_validate() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(
            err.details(),
            Some(serde_json::json!({ "1": { "name": [{ "code": "length" }] } }))
        );
    }

    #[test]
    fn a_map_is_validated_value_by_value_and_its_key_is_never_said() {
        let keyed = BTreeMap::from([
            ("draft".to_owned(), guarded("")),
            ("final".to_owned(), guarded("x")),
        ]);
        let Err(err) = (&ValidateProbe(&keyed)).maybe_validate() else {
            panic!("the value under `draft` must fail the length rule");
        };
        let details = err.details().expect("the failing value's fields");
        assert_eq!(
            details,
            serde_json::json!({ "0": { "name": [{ "code": "length" }] } })
        );
        assert!(!details.to_string().contains("draft"), "{details}");
        let failing = HashMap::from([("draft".to_owned(), guarded(""))]);
        assert!((&ValidateProbe(&failing)).maybe_validate().is_err());
        let passing = HashMap::from([("final".to_owned(), guarded("x"))]);
        assert!((&ValidateProbe(&passing)).maybe_validate().is_ok());
        let plain = HashMap::from([("draft".to_owned(), String::new())]);
        assert!((&ValidateProbe(&plain)).maybe_validate().is_ok());
    }

    #[test]
    fn an_optional_map_is_validated_when_it_is_there() {
        let given = Some(BTreeMap::from([("draft".to_owned(), guarded(""))]));
        assert!((&ValidateProbe(&given)).maybe_validate().is_err());
        let absent = None::<BTreeMap<String, Guarded>>;
        assert!((&ValidateProbe(&absent)).maybe_validate().is_ok());
    }

    #[derive(Validate)]
    struct Catalog {
        #[validate(nested)]
        items: BTreeMap<String, Guarded>,
    }

    /// `.claude/upstream/validator.md`: the day a key is named here, the reading is decided again.
    #[test]
    fn upstream_validator_still_counts_a_maps_values_and_names_no_key() {
        let catalog = Catalog {
            items: BTreeMap::from([
                ("draft".to_owned(), guarded("x")),
                ("final".to_owned(), guarded("")),
            ]),
        };
        let Err(errors) = catalog.validate() else {
            panic!("the value under `final` must fail the length rule");
        };
        let details = validation_details(&errors);
        assert_eq!(
            details,
            serde_json::json!({ "items": { "1": { "name": [{ "code": "length" }] } } })
        );
        assert!(!details.to_string().contains("final"), "{details}");
    }

    #[derive(Validate)]
    struct Grid {
        #[validate(nested)]
        rows: Vec<Vec<Guarded>>,
    }

    #[test]
    fn a_list_inside_a_list_keeps_each_position_under_no_made_up_field() {
        let grid = Grid {
            rows: vec![
                vec![guarded("x")],
                vec![guarded("x"), guarded("x"), guarded("")],
            ],
        };
        let Err(errors) = grid.validate() else {
            panic!("the third item of the second row must fail the length rule");
        };
        assert_eq!(
            validation_details(&errors),
            serde_json::json!({ "rows": { "1": { "2": { "name": [{ "code": "length" }] } } } })
        );
    }

    #[test]
    fn a_list_merged_under_a_field_by_hand_reads_as_that_fields_list() {
        let Err(errors) =
            ValidationErrors::merge(Ok(()), "items", vec![guarded("x"), guarded("")].validate())
        else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(
            validation_details(&errors),
            serde_json::json!({ "items": { "1": { "name": [{ "code": "length" }] } } })
        );
    }

    #[test]
    fn a_failure_beside_validators_list_key_is_kept() {
        let Err(mut errors) = vec![guarded("")].validate() else {
            panic!("the item must fail the length rule");
        };
        errors.add("name", ValidationError::new("required"));
        assert_eq!(
            validation_details(&errors),
            serde_json::json!({
                "_tmp_validator": { "0": { "name": [{ "code": "length" }] } },
                "name": [{ "code": "required", "message": "is required" }],
            })
        );
    }

    #[test]
    fn validators_list_key_alone_over_a_field_or_a_nested_value_is_a_field() {
        let mut field = ValidationErrors::new();
        field.add(UNNAMED_LIST, ValidationError::new("required"));
        assert_eq!(
            validation_details(&field),
            serde_json::json!({ "_tmp_validator": [{ "code": "required", "message": "is required" }] })
        );
        let Err(nested) = ValidationErrors::merge(Ok(()), UNNAMED_LIST, guarded("").validate())
        else {
            panic!("the nested value must fail the length rule");
        };
        assert_eq!(
            validation_details(&nested),
            serde_json::json!({ "_tmp_validator": { "name": [{ "code": "length" }] } })
        );
    }

    #[test]
    fn no_failure_is_an_empty_object_never_null() {
        assert_eq!(
            validation_details(&ValidationErrors::new()),
            serde_json::json!({})
        );
    }

    #[derive(Validate)]
    struct Transfer {
        ceiling: u64,
        #[validate(range(max = self.ceiling))]
        amount: u64,
    }

    /// A bound is an expression that can read another field, so the details say
    /// the rule and none of its parameters.
    #[test]
    fn the_details_say_the_rule_and_none_of_its_parameters() {
        let transfer = Transfer {
            ceiling: 4_242_424_242,
            amount: 9_999_999_999,
        };
        let Err(errors) = transfer.validate() else {
            panic!("an amount above its ceiling must fail the range rule");
        };
        let details = validation_details(&errors);
        assert_eq!(details["amount"][0]["code"], "range");
        assert!(details["amount"][0].get("params").is_none(), "{details}");
        assert!(!details.to_string().contains("4242424242"), "{details}");
    }

    #[derive(Validate)]
    struct Signup {
        #[validate(email)]
        email: String,
        #[validate(length(min = 8, message = "at least eight characters"))]
        password: String,
    }

    /// A rule declaring no message carries none, never a `null`; one that
    /// declares its message keeps it.
    #[test]
    fn an_entry_carries_the_message_its_rule_declares_or_none() {
        let signup = Signup {
            email: "not-an-email".into(),
            password: "short".into(),
        };
        let Err(errors) = signup.validate() else {
            panic!("both rules refuse");
        };
        let details = validation_details(&errors);
        assert_eq!(details["email"][0]["code"], "email");
        assert!(
            details["email"][0].get("message").is_none(),
            "no `message` member: {details}"
        );
        assert_eq!(
            details["password"][0]["message"],
            "at least eight characters"
        );
    }

    fn no_space(value: &str) -> Result<(), ValidationError> {
        if value.contains(' ') {
            return Err(ValidationError::new("no_space"));
        }
        Ok(())
    }

    #[derive(Validate)]
    struct Credentials {
        #[validate(length(min = 8), custom(function = "no_space"))]
        password: String,
    }

    #[test]
    fn a_field_failing_several_rules_lists_them_in_the_order_validator_holds_them() {
        let credentials = Credentials {
            password: "a b".into(),
        };
        let Err(errors) = credentials.validate() else {
            panic!("the password is short and holds a space");
        };
        assert_eq!(
            validation_details(&errors),
            serde_json::json!({ "password": [{ "code": "length" }, { "code": "no_space" }] })
        );
    }

    #[derive(Validate)]
    struct Filter {
        #[validate(length(min = 1))]
        query: String,
    }

    #[derive(Validate)]
    struct SearchDto {
        #[validate(nested)]
        params: Filter,
    }

    #[derive(Validate)]
    struct BatchDto {
        #[validate(nested)]
        params: Vec<SearchDto>,
    }

    fn search(query: &str) -> SearchDto {
        SearchDto {
            params: Filter {
                query: query.to_owned(),
            },
        }
    }

    /// `params` is also the member `validator` gives a failure: a field of
    /// that name is a field.
    #[test]
    fn a_nested_input_named_params_keeps_its_failures() {
        let Err(errors) = search("").validate() else {
            panic!("an empty query must fail the length rule");
        };
        let details = validation_details(&errors);
        assert_eq!(details["params"]["query"][0]["code"], "length");
        assert_eq!(
            details,
            serde_json::json!({ "params": { "query": [{ "code": "length" }] } })
        );
    }

    #[test]
    fn a_list_named_params_keeps_each_failing_item_under_its_position() {
        let batch = BatchDto {
            params: vec![search("rust"), search("")],
        };
        let Err(errors) = batch.validate() else {
            panic!("the second item must fail the length rule");
        };
        assert_eq!(
            validation_details(&errors),
            serde_json::json!({
                "params": { "1": { "params": { "query": [{ "code": "length" }] } } }
            })
        );
    }

    #[derive(Validate)]
    struct Notice {
        #[validate(length(max = 4, message = "at most four characters"))]
        message: String,
        #[validate(length(max = 4))]
        code: String,
        #[validate(length(max = 4))]
        params: String,
    }

    #[test]
    fn a_field_named_as_an_entrys_member_is_a_field_and_says_no_value() {
        let notice = Notice {
            message: "sk_live_message".into(),
            code: "sk_live_code".into(),
            params: "sk_live_params".into(),
        };
        let Err(errors) = notice.validate() else {
            panic!("each field is over its bound");
        };
        assert_eq!(
            validation_details(&errors),
            serde_json::json!({
                "message": [{ "code": "length", "message": "at most four characters" }],
                "code": [{ "code": "length" }],
                "params": [{ "code": "length" }],
            })
        );
    }

    /// Read off `fields`, not the wire: without `serde_json/preserve_order`, which
    /// no build here turns on, a `Map` sorts itself and would hide the order.
    #[test]
    fn fields_are_said_in_the_order_of_their_names() {
        const NAMES: [&str; 16] = [
            "tango", "alpha", "sierra", "bravo", "romeo", "charlie", "quebec", "delta", "papa",
            "echo", "oscar", "foxtrot", "november", "golf", "mike", "hotel",
        ];
        let mut errors = ValidationErrors::new();
        for name in NAMES {
            errors.add(name, ValidationError::new("required"));
        }
        let said: Vec<&str> = fields(&errors)
            .into_iter()
            .map(|(field, _)| field)
            .collect();
        let mut sorted = NAMES;
        sorted.sort_unstable();
        assert_eq!(said, sorted);
    }

    /// `.claude/upstream/validator.md`: the day this fails, `UNNAMED_LIST` goes.
    #[test]
    fn upstream_validator_still_files_a_list_validated_as_a_value_under_a_made_up_key() {
        let Err(errors) = vec![guarded("")].validate() else {
            panic!("the item must fail the length rule");
        };
        assert!(errors.errors().contains_key(UNNAMED_LIST));
    }

    #[derive(Validate)]
    struct Post {
        #[validate(nested)]
        message: Filter,
        #[validate(nested)]
        code: Vec<Filter>,
    }

    #[test]
    fn a_field_named_as_an_entrys_member_keeps_a_nested_value_or_a_list() {
        let post = Post {
            message: Filter {
                query: String::new(),
            },
            code: vec![
                Filter {
                    query: "rust".into(),
                },
                Filter {
                    query: String::new(),
                },
            ],
        };
        let Err(errors) = post.validate() else {
            panic!("the message and the second code must fail the length rule");
        };
        assert_eq!(
            validation_details(&errors),
            serde_json::json!({
                "message": { "query": [{ "code": "length" }] },
                "code": { "1": { "query": [{ "code": "length" }] } },
            })
        );
    }

    #[test]
    fn a_non_validate_type_is_a_no_op() {
        let plain = Plain {
            _name: "anything".into(),
        };
        assert!((&ValidateProbe(&plain)).maybe_validate().is_ok());
    }
}
