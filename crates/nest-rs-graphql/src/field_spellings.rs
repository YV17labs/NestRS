//! A field error's keys, as the schema spells them.
//!
//! A field map names a field by its Rust name, validation's and a `#[crud]`
//! conflict's alike, where a client sent the name the schema serves, so it could
//! not match the one to the other. The rename rule is async-graphql's derive's,
//! and all it leaves at run time is its result, the names in the registry: a key
//! is matched to those, never re-cased, so an input under any rule answers in the
//! spelling it declares. A column a refusal names without any selection naming it,
//! a primary key a cursor reads, is matched to the objects' names the same way.
//!
//! What an argument's rules refused is read along the type the schema gives that
//! argument: only the type tells an input's fields from what a JSON scalar holds,
//! whose keys no schema spells.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use async_graphql::registry::{MetaType, MetaTypeName, Registry};
use async_graphql::{Context, Error, Name, Value};
use nest_rs_core::Failure;

use crate::error::FIELD_ERRORS_EXTENSION;

/// Every spelling a schema's inputs and arguments serve, by the word it spells.
type Index = HashMap<String, Vec<String>>;

/// A schema's [`Index`]es, each read off its registry by the first refusal that
/// needs it: a request that fails on nothing pays for none of it.
#[derive(Default)]
pub(crate) struct FieldSpellings {
    /// What its inputs and arguments serve.
    inputs: OnceLock<Index>,
    /// What its objects and interfaces answer.
    outputs: OnceLock<Index>,
}

/// The argument whose rules wrote an error's field map, carried as that error's `source`
/// from the check to [`spelled_by_schema`], which takes it.
pub(crate) struct RefusedArgument {
    /// The type the schema gives it, as the registry names it: `[BadgeFilter!]`, `JSON`.
    pub(crate) ty: Cow<'static, str>,
    /// The failure the error answers.
    pub(crate) refused: Failure,
}

impl RefusedArgument {
    pub(crate) fn of(error: &Error) -> Option<&Self> {
        error.source.as_deref()?.downcast_ref()
    }
}

/// `error`, the keys of its field map spelled as `ctx`'s schema spells them.
pub(crate) fn spelled_by_schema(ctx: &Context<'_>, mut error: Error) -> Error {
    let argument = RefusedArgument::of(&error).map(|argument| argument.ty.clone());
    if argument.is_some() {
        error.source = None;
    }
    if let Some(extensions) = error.extensions.as_mut()
        && let Some(fields) = extensions.get(FIELD_ERRORS_EXTENSION)
        && let Some(spellings) = ctx.data_opt::<FieldSpellings>()
    {
        let registry = &ctx.schema_env.registry;
        let index = spellings.inputs.get_or_init(|| inputs_of(registry));
        let spelled = match argument {
            Some(ty) => spelled_along(fields, &ty, registry, index),
            None => respelled(fields, index),
        };
        extensions.set(FIELD_ERRORS_EXTENSION, spelled);
    }
    error
}

/// `key`, a column's wire key, as `ctx`'s schema spells that field on its objects, or
/// as it was said when none serves it.
pub fn schema_field_spelling<'c>(ctx: &'c Context<'_>, key: &'c str) -> &'c str {
    let Some(spellings) = ctx.data_opt::<FieldSpellings>() else {
        return key;
    };
    let index = spellings
        .outputs
        .get_or_init(|| outputs_of(&ctx.schema_env.registry));
    spelling(key, index).unwrap_or(key)
}

/// `names` by the word each spells.
fn index_of<'r>(names: impl Iterator<Item = &'r String>) -> Index {
    let mut index = Index::new();
    for name in names {
        let spellings = index.entry(word_of(name)).or_default();
        if !spellings.contains(name) {
            spellings.push(name.clone());
        }
    }
    index
}

fn inputs_of(registry: &Registry) -> Index {
    index_of(registry.types.values().flat_map(|ty| -> Vec<&String> {
        match ty {
            MetaType::InputObject { input_fields, .. } => input_fields.keys().collect(),
            MetaType::Object { fields, .. } | MetaType::Interface { fields, .. } => fields
                .values()
                .flat_map(|field| field.args.keys())
                .collect(),
            MetaType::Scalar { .. } | MetaType::Enum { .. } | MetaType::Union { .. } => Vec::new(),
        }
    }))
}

fn outputs_of(registry: &Registry) -> Index {
    index_of(registry.types.values().flat_map(|ty| -> Vec<&String> {
        match ty {
            MetaType::Object { fields, .. } | MetaType::Interface { fields, .. } => {
                fields.keys().collect()
            }
            MetaType::InputObject { .. }
            | MetaType::Scalar { .. }
            | MetaType::Enum { .. }
            | MetaType::Union { .. } => Vec::new(),
        }
    }))
}

/// What a rename rule leaves of a name: async-graphql's rules move only its case
/// and its underscores.
fn word_of(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '_')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// A field map with its keys spelled through `index`, at every depth: a nested
/// input's failures are a map under its field. An array is a field's failures,
/// whose members name no field.
fn respelled(fields: &Value, index: &Index) -> Value {
    match fields {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| (spelled(key, index), respelled(value, index)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// A field map spelled along `ty`, the type the registry gives what it describes: an
/// input object's fields and a list's items each along their own, while under a scalar
/// or an enum nothing is the schema's to spell. A key `ty` does not place, a field
/// `#[graphql(name)]` or `#[graphql(flatten)]` moved, is spelled through `index`, and
/// so is all a type the registry does not hold: async-graphql registers none that an
/// `#[entity]`'s arguments alone name.
fn spelled_along(fields: &Value, ty: &str, registry: &Registry, index: &Index) -> Value {
    let Value::Object(map) = fields else {
        return fields.clone();
    };
    let along = |said, ty| spelled_along(said, ty, registry, index);
    let elsewhere = |key, said| (spelled(key, index), respelled(said, index));
    Value::Object(match MetaTypeName::create(ty) {
        MetaTypeName::NonNull(ty) => return along(fields, ty),
        MetaTypeName::List(item) => map
            .iter()
            .map(|(key, said)| match is_position(key) {
                true => (key.clone(), along(said, item)),
                false => elsewhere(key, said),
            })
            .collect(),
        MetaTypeName::Named(name) => match registry.types.get(name) {
            Some(MetaType::InputObject { input_fields, .. }) => {
                let own = index_of(input_fields.keys());
                map.iter()
                    .map(|(key, said)| {
                        let field = spelled(key, &own);
                        match input_fields.get(field.as_str()) {
                            Some(input) => (field, along(said, &input.ty)),
                            None => elsewhere(key, said),
                        }
                    })
                    .collect()
            }
            Some(_) => return fields.clone(),
            None => return respelled(fields, index),
        },
    })
}

/// `key` as the schema spells it, or as it was said when no input spells it.
/// GraphQL reserves `__`, so `__all__`, validator's key for a rule over a whole
/// struct, is no field whatever its word; nor is a list's position, whatever
/// field a schema spells `_0`.
fn spelled(key: &Name, index: &Index) -> Name {
    if key.starts_with("__") || is_position(key) {
        return key.clone();
    }
    spelling(key, index).map_or_else(|| key.clone(), Name::new)
}

/// A list's failing item is keyed by its decimal position
/// (`nest_rs_pipes::validation_details`), which no GraphQL name is: a name
/// starts with a letter or `_`.
fn is_position(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit())
}

/// How the schema spells `key`, when it serves its word under another spelling. A key
/// one of the schema's own spellings stays, since names under two rules can both
/// serve its word.
fn spelling<'i>(key: &str, index: &'i Index) -> Option<&'i str> {
    index
        .get(&word_of(key))
        .filter(|spellings| !spellings.iter().any(|spelling| spelling == key))
        .and_then(|spellings| spellings.first())
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use async_graphql::{InputObject, InputType, OutputType, SimpleObject};

    use super::*;

    #[derive(InputObject)]
    struct CamelInput {
        org_id: String,
        get_2fa: String,
    }

    #[derive(InputObject)]
    #[graphql(rename_fields = "snake_case")]
    struct SnakeInput {
        org_id: String,
        tax_code: String,
    }

    #[derive(InputObject)]
    struct PositionalInput {
        #[graphql(name = "_0")]
        first: String,
        #[graphql(name = "_1")]
        second: String,
    }

    #[derive(InputObject)]
    struct OrderInput {
        line_items: Vec<CamelInput>,
        legacy: Option<SnakeInput>,
        extra_data: async_graphql::Json<serde_json::Value>,
        #[graphql(name = "shipTo")]
        home_address: CamelInput,
    }

    /// The registry of a schema declaring `inputs`.
    fn registry(inputs: &[fn(&mut Registry) -> String]) -> Registry {
        let mut registry = Registry::default();
        for register in inputs {
            register(&mut registry);
        }
        registry
    }

    /// What a schema declaring `inputs` serves.
    fn index(inputs: &[fn(&mut Registry) -> String]) -> Index {
        inputs_of(&registry(inputs))
    }

    fn field_map(json: serde_json::Value) -> Value {
        Value::from_json(json).expect("plain JSON converts")
    }

    #[test]
    fn a_key_takes_the_spelling_its_input_declares_at_every_depth() {
        let answered = respelled(
            &field_map(serde_json::json!({
                "org_id": [{ "code": "length" }],
                "get_2fa": [{ "code": "length", "org_id": "not a key" }],
                "nested": { "org_id": { "0": { "org_id": [] } } },
            })),
            &index(&[CamelInput::create_type_info]),
        );

        assert_eq!(
            answered.into_json().expect("converts back"),
            serde_json::json!({
                "orgId": [{ "code": "length" }],
                "get2Fa": [{ "code": "length", "org_id": "not a key" }],
                "nested": { "orgId": { "0": { "orgId": [] } } },
            }),
        );
    }

    #[test]
    fn a_column_takes_the_spelling_its_object_declares_and_no_input_says_it() {
        #[derive(SimpleObject)]
        struct Camel {
            volume_id: String,
        }

        #[derive(SimpleObject)]
        #[graphql(rename_fields = "snake_case")]
        struct Snake {
            tax_code: String,
        }

        let mut registry = Registry::default();
        Camel::create_type_info(&mut registry);
        Snake::create_type_info(&mut registry);
        CamelInput::create_type_info(&mut registry);
        let outputs = outputs_of(&registry);

        assert_eq!(spelling("volume_id", &outputs), Some("volumeId"));
        assert_eq!(spelling("tax_code", &outputs), None, "its own spelling");
        assert_eq!(spelling("org_id", &outputs), None, "an input's alone");
    }

    #[test]
    fn a_list_position_is_no_field_whatever_a_schema_spells() {
        let answered = respelled(
            &field_map(serde_json::json!({
                "0": { "org_id": [{ "code": "length" }] },
                "items": { "1": { "org_id": [{ "code": "length" }] } },
            })),
            &index(&[
                CamelInput::create_type_info,
                PositionalInput::create_type_info,
            ]),
        );

        assert_eq!(
            answered.into_json().expect("converts back"),
            serde_json::json!({
                "0": { "orgId": [{ "code": "length" }] },
                "items": { "1": { "orgId": [{ "code": "length" }] } },
            }),
        );
    }

    #[test]
    fn a_key_no_input_serves_stays_as_it_was_said() {
        assert_eq!(
            spelled(
                &Name::new("tax_code"),
                &index(&[CamelInput::create_type_info])
            )
            .as_str(),
            "tax_code"
        );
    }

    #[test]
    fn validators_key_for_a_whole_struct_is_no_field() {
        #[derive(InputObject)]
        struct WithAll {
            all: String,
        }

        assert_eq!(
            spelled(&Name::new("__all__"), &index(&[WithAll::create_type_info])).as_str(),
            "__all__"
        );
    }

    #[test]
    fn a_key_one_of_two_rules_spells_stays_where_a_schema_mixes_them() {
        let index = index(&[CamelInput::create_type_info, SnakeInput::create_type_info]);

        assert_eq!(spelled(&Name::new("org_id"), &index).as_str(), "org_id");
        assert_eq!(spelled(&Name::new("tax_code"), &index).as_str(), "tax_code");
    }

    #[test]
    fn a_refused_arguments_keys_are_read_along_its_type() {
        let registry = registry(&[OrderInput::create_type_info]);
        let index = inputs_of(&registry);
        let along = |fields, ty| {
            spelled_along(&field_map(fields), ty, &registry, &index)
                .into_json()
                .expect("converts back")
        };
        let refused = serde_json::json!({ "1": { "org_id": [{ "code": "length" }] } });
        let served = serde_json::json!({ "1": { "orgId": [{ "code": "length" }] } });

        let held = serde_json::json!({ "1": { "get_2fa": [{ "code": "length" }] } });

        for scalar in ["JSON", "[JSON!]", "[JSON!]!"] {
            assert_eq!(along(held.clone(), scalar), held, "along {scalar}");
        }
        assert_eq!(along(refused.clone(), "[SnakeInput!]"), refused);
        assert_eq!(along(refused.clone(), "[CamelInput!]!"), served);
        assert_eq!(
            along(
                serde_json::json!({
                    "__all__": [{ "code": "order" }],
                    "line_items": refused,
                    "legacy": { "org_id": [] },
                    "extra_data": held,
                    "home_address": { "tax_code": [], "get_2fa": [] },
                }),
                "OrderInput!",
            ),
            serde_json::json!({
                "__all__": [{ "code": "order" }],
                "lineItems": served,
                "legacy": { "org_id": [] },
                "extraData": held,
                "home_address": { "tax_code": [], "get2Fa": [] },
            }),
            "what `#[graphql(name)]` moved is spelled off every input",
        );
    }
}
