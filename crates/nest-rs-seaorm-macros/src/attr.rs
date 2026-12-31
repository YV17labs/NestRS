//! Parse `#[expose(...)]` into a [`ResourceModel`] and strip the per-field
//! annotations so the ORM macros see a clean entity.

use nest_rs_codegen::__private::{
    missing_argument, require_str_lit, site, takes_value, ungrouped_expr, unknown_value,
    worded_rules,
};
use nest_rs_codegen::{Arg, Grammar};
use proc_macro2::TokenStream as TokenStream2;
use quote::{ToTokens, format_ident, quote};
use syn::ext::IdentExt;
use syn::parse::Parse;
use syn::{
    Expr, Fields, GenericArgument, Ident, ItemStruct, LitStr, Path, PathArguments, Token, Type,
    TypePath,
};

/// SeaORM marker on a relation field: `HasOne<T>` ⇔ `belongs_to`,
/// `HasMany<T>` ⇔ `has_many`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cardinality {
    One,
    Many,
}

/// What kind of SeaORM association the field declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RelationKind {
    /// Owner of the foreign key — `#[sea_orm(belongs_to, from = …, to = …)]`
    /// paired with `HasOne<T>`. Resolves to one target via its PK loader.
    BelongsTo {
        /// FK column on the current entity (e.g. `org_id`).
        from: Ident,
        /// `crate::orgs::Entity` (the path written between `HasOne<…>`).
        target: Path,
    },
    /// Inverse side — `#[sea_orm(has_many)]` on a `HasMany<T>`. The target's
    /// own `belongs_to` macro is responsible for emitting the FK loader; this
    /// side only consumes `RelatedTo<Self::Entity, Via>::Loader`.
    HasMany {
        /// `crate::users::Entity`.
        target: Path,
        /// `#[expose(via = "author_id")]`; `None` ⇒ `SoleForeignKey`. Kept as the
        /// [`LitStr`](struct@LitStr) written so a bad column name reports at the string.
        via: Option<LitStr>,
    },
}

pub(crate) struct ResourceField {
    pub ident: Ident,
    pub ty: Type,
    /// Whether the field carries `#[expose]` in any form; without it the field
    /// is hidden from every transport.
    pub read: bool,
    pub in_create: bool,
    pub in_update: bool,
    /// The `#[sea_orm(primary_key)]` column — seeded with UUID v7 on insert,
    /// when unset and its type is `Uuid`.
    pub is_pk: bool,
    /// Re-emitted verbatim as `#[validate(...)]` on the input field.
    pub validate: Vec<TokenStream2>,
    /// What `pipe(...)` lists, re-emitted as `#[pipe(...)]` on the input field.
    pub pipe: Option<TokenStream2>,
    /// What says a rule's sentence in the reader's language, emitted once beside the inputs.
    pub messages: TokenStream2,
    /// Detected `HasOne<T>` / `HasMany<T>` association; `None` on a scalar column.
    pub relation: Option<RelationKind>,
    /// Override async-graphql's per-field complexity for the auto-emitted
    /// field resolver; `None` ⇒ a default per relation kind (`relations::emit`).
    /// Read under `graphql` alone.
    pub complexity: Option<Expr>,
    /// `#[expose(nullable)]`: a column of a type with no null that a reply's grant
    /// may withhold, so its wire field is an `Option` and its schema nullable on
    /// every edge.
    pub nullable: bool,
    /// `#[expose(default = expr)]`: the value an insert leaving the column
    /// unset stores.
    pub default: Option<Expr>,
    /// The `Column` variant `DeriveEntityModel` generates for this field; `None`
    /// for a relation or an `ignore`d field, which have none.
    pub column: Option<Ident>,
}

impl ResourceField {
    pub(crate) fn in_output_struct(&self) -> bool {
        self.read && self.relation.is_none()
    }

    /// Whether a reply's grant may withhold this column, which its wire field then
    /// answers `null`: an `Option` column, or one `#[expose(nullable)]` declares.
    pub(crate) fn withholdable(&self) -> bool {
        self.nullable || crate::lifecycle::is_option_type(&self.ty)
    }

    /// The key serde writes this field under: its ident, without an `r#`.
    pub(crate) fn key(&self) -> LitStr {
        LitStr::new(&self.ident.unraw().to_string(), self.ident.span())
    }
}

/// The `Column` variant sea-orm names a field: its `enum_name`, else the field
/// through heck's UpperCamelCase, as sea-orm's derive converts it, with `Self`
/// escaped as sea-orm escapes it. `None` for a name that is no identifier,
/// which sea-orm's derive refuses itself.
fn column_variant(field: &Ident, enum_name: Option<&LitStr>) -> Option<Ident> {
    use heck::ToUpperCamelCase;

    let mut variant = match enum_name {
        Some(lit) => lit.parse::<Ident>().ok()?,
        None => syn::parse_str::<Ident>(&field.unraw().to_string().to_upper_camel_case()).ok()?,
    };
    if variant == "Self" {
        variant = format_ident!("Self_");
    }
    variant.set_span(field.span());
    Some(variant)
}

pub(crate) fn complexity_attr(user: &Option<Expr>, default: Option<&str>) -> TokenStream2 {
    if let Some(expr) = user {
        return quote! { #[graphql(complexity = #expr)] };
    }
    if let Some(s) = default {
        let lit = LitStr::new(s, proc_macro2::Span::call_site());
        return quote! { #[graphql(complexity = #lit)] };
    }
    TokenStream2::new()
}

pub(crate) struct ResourceModel {
    pub source_ident: Ident,
    pub output_ident: Ident,
    pub create_ident: Ident,
    pub update_ident: Ident,
    pub fields: Vec<ResourceField>,
    /// Path to the entity's service, used as the receiver of auto-generated
    /// `#[dataloader]` impls. Read under `graphql` alone, and required there once
    /// a relation is exposed.
    pub service: Option<Path>,
    /// The `complex` key as written: the app adds fields of its own to the
    /// GraphQL object.
    pub complex: Option<Ident>,
    /// When set, emit GraphQL surface types (SimpleObject, loaders, relations).
    pub graphql: bool,
    /// `soft_delete`'s tombstone: the `Column` variant of `deleted_at`, which a
    /// delete stamps and every `Repo` read filters on.
    pub deleted_at: Option<Ident>,
    /// Emit the entity's `ActiveModelBehavior`, whose `before_save` stamps
    /// `created_at` on insert.
    pub timestamps: bool,
    /// Under `timestamps`, whether the entity has an `updated_at` to stamp on
    /// every save; an append-only entity has none.
    pub updated_at: bool,
}

impl ResourceModel {
    pub(crate) fn has_auto_relations(&self) -> bool {
        self.fields.iter().any(|f| f.read && f.relation.is_some())
    }

    /// Whether the output takes `#[graphql(complex)]`: `complex`, or implied by an
    /// exposed relation.
    pub(crate) fn is_complex(&self) -> bool {
        self.complex.is_some() || self.has_auto_relations()
    }

    /// Refuse what only `graphql` reads, on an entity without it: an exposed relation, and
    /// the header's own keys. A field's `complexity` is none of them: the flag may be
    /// another build's, in a second header behind a `#[cfg_attr]`, and a field's `#[expose]`
    /// has no such spelling.
    fn refuse_graphql_keys(&self) -> syn::Result<()> {
        if self.has_auto_relations() {
            return Err(syn::Error::new_spanned(
                &self.source_ident,
                "an exposed SeaORM relation requires `#[expose(..., graphql)]` on the entity — use scalar FK columns for HTTP-only entities, or leave the relation unexposed (no `#[expose]`)",
            ));
        }
        if let Some(service) = &self.service {
            return Err(refusal(
                service,
                "service",
                "the entity's dataloaders are emitted on it, and only under `graphql` — add \
                 `graphql`, or drop `service`",
            ));
        }
        if let Some(complex) = &self.complex {
            return Err(refusal(
                complex,
                "complex",
                "it opens the GraphQL object to your own fields, and only `graphql` emits one — \
                 add `graphql`, or drop `complex`",
            ));
        }
        Ok(())
    }
}

/// The refusal of `key` at `at`, for what makes it read by nothing.
fn refusal(at: &impl ToTokens, key: &str, why: &str) -> syn::Error {
    syn::Error::new_spanned(at, format!("{}: {why}", site("expose", Some(key))))
}

/// The refusal of an input's `kind` on a column `timestamps` writes on that save.
fn stamped(at: &impl ToTokens, kind: &str) -> syn::Error {
    refusal(
        at,
        "input",
        &format!(
            "`timestamps` stamps this column with the save's instant, over what an input \
             carries — drop `{kind}`, or drop `timestamps`"
        ),
    )
}

pub(crate) fn parse(args: TokenStream2, item: &mut ItemStruct) -> syn::Result<ResourceModel> {
    let mut name: Option<String> = None;
    let mut service: Option<Path> = None;
    let mut complex: Option<Ident> = None;
    let mut graphql = false;
    let mut soft_delete = false;
    let mut timestamps = false;
    MODEL.parse2(args, |arg| {
        match arg.key() {
            "name" => name = Some(type_name(&arg.expr()?)?),
            "service" => {
                service = Some(arg.value()?.parse::<Path>().map_err(|stopped| {
                    syn::Error::new(
                        stopped.span(),
                        takes_value(
                            "expose",
                            Some("service"),
                            "the path of the entity's service, e.g. `service = UsersService`",
                        ),
                    )
                })?);
            }
            "complex" => complex = Some(arg.ident().clone()),
            "graphql" => graphql = true,
            "soft_delete" => soft_delete = true,
            "timestamps" => timestamps = true,
            // The grammar hands over only its own keys.
            _ => {}
        }
        Ok(())
    })?;

    let name = name.ok_or_else(|| {
        syn::Error::new_spanned(
            &item.ident,
            format!(
                "{} (the wire DTO and OpenAPI schema name)",
                missing_argument("expose", "name", "\"User\""),
            ),
        )
    })?;
    let name_ident = format_ident!("{}", name);
    let source_ident = item.ident.clone();

    let Fields::Named(named) = &mut item.fields else {
        return Err(syn::Error::new_spanned(
            &item.fields,
            "#[expose] requires a struct with named fields (a SeaORM entity `Model`)",
        ));
    };

    let mut fields = Vec::new();
    for field in &mut named.named {
        #[expect(
            clippy::expect_used,
            reason = "a compile-time invariant of the parse above; a panic in a proc macro is a compile error"
        )]
        let ident = field.ident.clone().expect("named field has an ident");
        let ty = field.ty.clone();
        let mut read = false;
        let mut in_create = false;
        let mut in_update = false;
        let mut validate = Vec::new();
        let mut pipe: Option<TokenStream2> = None;
        let mut messages = TokenStream2::new();
        let mut complexity: Option<Expr> = None;
        let mut via: Option<LitStr> = None;
        let mut default: Option<Expr> = None;
        let mut nullable: Option<Ident> = None;
        let mut input_key: Option<Ident> = None;
        let mut validate_key: Option<Ident> = None;
        let mut pipe_key: Option<Ident> = None;
        let mut is_pk = false;
        let mut is_belongs_to = false;
        let mut is_has_many = false;
        let mut from_col: Option<Ident> = None;
        let mut enum_name: Option<LitStr> = None;
        let mut ignored = false;
        for attr in field.attrs.iter().filter(|a| a.path().is_ident("sea_orm")) {
            #[expect(
                clippy::disallowed_methods,
                reason = "reads sea-orm's own #[sea_orm] attribute, whose keys are sea-orm's"
            )]
            attr.parse_nested_meta(|m| {
                if m.path.is_ident("primary_key") {
                    is_pk = true;
                } else if m.path.is_ident("belongs_to") {
                    is_belongs_to = true;
                    // Legacy `belongs_to = "Path"` form: accept and ignore the value.
                    if m.input.peek(Token![=]) {
                        let _: syn::Expr = m.value()?.parse()?;
                    }
                } else if m.path.is_ident("has_many") {
                    is_has_many = true;
                    if m.input.peek(Token![=]) {
                        let _: syn::Expr = m.value()?.parse()?;
                    }
                } else if m.path.is_ident("from") {
                    let written: Expr = m.value()?.parse()?;
                    from_col = Some(foreign_key(&written)?);
                } else if m.path.is_ident("enum_name") {
                    enum_name = Some(m.value()?.parse()?);
                } else if m.path.is_ident("ignore") {
                    ignored = true;
                } else if m.input.peek(Token![=]) {
                    // Consume any other value so the meta parser can advance.
                    let _: syn::Expr = m.value()?.parse()?;
                }
                Ok(())
            })?;
        }

        // Every `#[expose]` on the field is read as one list, so a key written
        // in two of them is a repeat the grammar refuses.
        let mut written = TokenStream2::new();
        for attr in field.attrs.iter().filter(|a| a.path().is_ident("expose")) {
            read = true;
            if let syn::Meta::List(list) = &attr.meta
                && !list.tokens.is_empty()
            {
                if !written.is_empty() {
                    written.extend(quote!(,));
                }
                written.extend(list.tokens.clone());
            }
        }
        FIELD.parse2(written, |arg| {
            match arg.key() {
                "input" => {
                    let kinds = listed(
                        &arg,
                        "a list of `create` and `update`, e.g. `input(create, update)`",
                    )?;
                    if kinds.is_empty() {
                        return Err(syn::Error::new_spanned(
                            arg.ident(),
                            format!(
                                "{} declares nothing — drop it for a column the client only \
                                 reads, or list `create` and `update`",
                                site("expose", Some("input()")),
                            ),
                        ));
                    }
                    input_key = Some(arg.ident().clone());
                    for kind in kinds {
                        match ungrouped_expr(&kind) {
                            Expr::Path(p) if p.path.is_ident("create") => {
                                if timestamps && (ident == "created_at" || ident == "updated_at") {
                                    return Err(stamped(p, "create"));
                                }
                                in_create = true;
                            }
                            Expr::Path(p) if p.path.is_ident("update") => {
                                if soft_delete && ident == "deleted_at" {
                                    return Err(refusal(
                                        p,
                                        "input",
                                        "`soft_delete` stamps this column on a delete, which \
                                         alone writes it — drop `update`, or drop `soft_delete`",
                                    ));
                                }
                                if timestamps && ident == "updated_at" {
                                    return Err(stamped(p, "update"));
                                }
                                in_update = true;
                            }
                            other => {
                                return Err(syn::Error::new_spanned(
                                    other,
                                    unknown_value(
                                        "expose",
                                        "input",
                                        &other.to_token_stream().to_string(),
                                        &["create", "update"],
                                    ),
                                ));
                            }
                        }
                    }
                }
                "validate" => {
                    let content = declared(&arg, "`validator` rules", "length(min = 1)")?;
                    validate_key = Some(arg.ident().clone());
                    let (rules, items) = worded_rules(content)?;
                    validate.push(rules);
                    messages.extend(items);
                }
                "pipe" => {
                    pipe = Some(declared(&arg, "pipes", "Trim")?);
                    pipe_key = Some(arg.ident().clone());
                }
                // A literal int or an expression string async-graphql parses,
                // re-emitted verbatim; only a `HasMany` has `first`/`after` to name.
                "complexity" => complexity = Some(arg.expr()?),
                "via" => {
                    let lit = arg.str_lit("author_id")?;
                    if syn::parse_str::<Ident>(&lit.value()).is_err() {
                        return Err(syn::Error::new_spanned(
                            &lit,
                            format!(
                                "{}: {:?} is not a column name — it takes a snake_case column \
                                 of the child entity, e.g. `via = \"author_id\"`",
                                site("expose", Some("via")),
                                lit.value(),
                            ),
                        ));
                    }
                    via = Some(lit);
                }
                "default" => default = Some(arg.expr()?),
                "nullable" => nullable = Some(arg.ident().clone()),
                // The grammar hands over only its own keys.
                _ => {}
            }
            Ok(())
        })?;

        // Read by spelling, the one reading a macro has: an alias still meets
        // `Secret`'s missing `JsonSchema` in the wire DTO's derive.
        if read && holds_secret(&ty) {
            return Err(syn::Error::new_spanned(
                &field.ident,
                format!(
                    "{}: `{}` holds a `Secret`, which never crosses the wire — drop its \
                     `#[expose]`, and let its service read the column with `expose_secret()`",
                    site("expose", None),
                    ident.unraw(),
                ),
            ));
        }

        field.attrs.retain(|a| !a.path().is_ident("expose"));

        // The rebuild it fed is gone: a reply's rows are judged where they are built.
        if let Some(attr) = field
            .attrs
            .iter()
            .find(|a| a.path().is_ident("wire_default"))
        {
            return Err(syn::Error::new_spanned(
                attr,
                "`#[wire_default]` is gone: a wire row is judged on the whole row where it is \
                 built, so a hidden column is never rebuilt — drop it",
            ));
        }

        // A type marker without its sea_orm marker is refused: as a scalar it
        // fails inside the `SimpleObject` expansion with a cryptic span.
        let card = relation_cardinality(&ty);
        let relation = match (card, is_belongs_to, is_has_many) {
            (Some((Cardinality::One, target)), true, _) => {
                let from = from_col.ok_or_else(|| {
                    syn::Error::new_spanned(
                        &field.ident,
                        "`belongs_to` relation needs `#[sea_orm(from = \"...\")]`",
                    )
                })?;
                Some(RelationKind::BelongsTo { from, target })
            }
            (Some((Cardinality::Many, target)), _, true) => Some(RelationKind::HasMany {
                target,
                via: via.take(),
            }),
            (Some((Cardinality::One, _)), false, _) => {
                return Err(syn::Error::new_spanned(
                    &field.ident,
                    "`HasOne<T>` field is missing its `#[sea_orm(belongs_to, from = \"...\", to = \"...\")]` marker",
                ));
            }
            (Some((Cardinality::Many, _)), _, false) => {
                return Err(syn::Error::new_spanned(
                    &field.ident,
                    "`HasMany<T>` field is missing its `#[sea_orm(has_many)]` marker",
                ));
            }
            _ => None,
        };

        // The `HasMany` arm consumed `via`; one left is misplaced.
        if let Some(via) = via {
            let hint = match &relation {
                Some(RelationKind::BelongsTo { from, .. }) => format!(
                    "a `HasOne` already names its foreign key: `#[sea_orm(belongs_to, from = \"{from}\", …)]`. `via` belongs on the inverse `HasMany` field, which has nothing else to name the column with",
                ),
                _ => "`via` names which of a child's foreign keys a `HasMany` relation follows; this field declares no `HasMany`".to_owned(),
            };
            return Err(syn::Error::new_spanned(&via, hint));
        }

        // `input(...)` on a relation would emit `Set(self.<rel>)` against its
        // marker and fail deep in expansion.
        if relation.is_some() && (in_create || in_update) {
            return Err(syn::Error::new_spanned(
                &field.ident,
                "a relation field cannot be an `input` — expose the scalar FK column (e.g. `org_id`) as the input instead",
            ));
        }

        if let Some(input) = &input_key {
            let refused = if is_pk {
                Some(
                    "the primary key is seeded on insert — a `Uuid` key with a v7 UUID, any \
                     other by the database — and names its row on an update, so no generated \
                     input sets it: drop `input`, and take a key the caller chooses through a \
                     `CreateModel` of your own",
                )
            } else if ignored {
                Some("an `ignore`d field is no column, so no write stores it — drop `input`")
            } else {
                None
            };
            if let Some(refused) = refused {
                return Err(refusal(input, "input", refused));
            }
        }

        if let Some(default) = &default {
            let refused = if is_pk {
                Some(
                    "the primary key is seeded on insert — a `Uuid` key with a v7 UUID, any \
                     other by the database",
                )
            } else if relation.is_some() {
                Some("a relation is no column — set its foreign key column's `default` instead")
            } else if ignored {
                Some("an `ignore`d field is no column, so no insert stores it — drop `default`")
            } else if in_create {
                Some(
                    "the create input carries this column, so the insert always holds its \
                     value — drop `default`, or drop `create` from `input(...)`",
                )
            } else if timestamps && (ident == "created_at" || ident == "updated_at") {
                Some(
                    "`timestamps` stamps this column with the save's instant — drop \
                     `default`, or drop `timestamps`",
                )
            } else {
                None
            };
            if let Some(refused) = refused {
                return Err(refusal(default, "default", refused));
            }
        }

        if let Some(nullable) = &nullable {
            let refused = if is_pk {
                Some(
                    "the primary key names its row, which no grant withholds — every reply's \
                     `.fields` grants it",
                )
            } else if relation.is_some() {
                Some(
                    "a relation is no column — declare its foreign key column `nullable` \
                     instead",
                )
            } else if ignored {
                Some("an `ignore`d field is no column, so no grant withholds it — drop `nullable`")
            } else if crate::lifecycle::is_option_type(&ty) {
                Some("an `Option` column already answers `null` where a grant withholds it")
            } else {
                None
            };
            if let Some(refused) = refused {
                return Err(refusal(nullable, "nullable", refused));
            }
        }

        for (key, runs, instead) in [
            (
                &validate_key,
                "a rule is checked",
                "validate its foreign key column instead",
            ),
            (&pipe_key, "a pipe runs", "drop `pipe`"),
        ] {
            let Some(key) = key else { continue };
            let refused = if relation.is_some() {
                format!("a relation is no column — {instead}")
            } else if in_create || in_update {
                continue;
            } else if is_pk || ignored {
                format!(
                    "{runs} on an input, and no generated input carries this field — drop `{key}`"
                )
            } else {
                format!(
                    "{runs} on an input, and no input carries this column — drop `{key}`, or add \
                     the column to one with `input(...)`"
                )
            };
            return Err(refusal(key, &key.to_string(), &refused));
        }

        let column = if relation.is_some() || ignored {
            None
        } else {
            column_variant(&ident, enum_name.as_ref())
        };

        fields.push(ResourceField {
            ident,
            ty,
            read,
            in_create,
            in_update,
            is_pk,
            validate,
            pipe,
            messages,
            relation,
            complexity,
            nullable: nullable.is_some(),
            default,
            column,
        });
    }

    let mut deleted_at = None;
    if soft_delete {
        let Some(field) = fields.iter().find(|f| f.ident == "deleted_at") else {
            return Err(syn::Error::new_spanned(
                &source_ident,
                "`#[expose(..., soft_delete)]` requires a `deleted_at: Option<DateTimeWithTimeZone>` column",
            ));
        };
        let Some(column) = &field.column else {
            return Err(syn::Error::new_spanned(
                &field.ident,
                "`#[expose(..., soft_delete)]` stamps `deleted_at`, so it must be a column, not a relation or an `ignore`d field",
            ));
        };
        deleted_at = Some(column.clone());
    }
    if timestamps && !fields.iter().any(|f| f.ident == "created_at") {
        return Err(syn::Error::new_spanned(
            &source_ident,
            "`#[expose(..., timestamps)]` stamps `created_at` on insert, and `updated_at` on \
             every save when the entity has one: add a `created_at` column, or drop `timestamps`",
        ));
    }
    let updated_at = timestamps && fields.iter().any(|f| f.ident == "updated_at");

    let model = ResourceModel {
        source_ident,
        output_ident: name_ident.clone(),
        create_ident: format_ident!("Create{}", name_ident),
        update_ident: format_ident!("Update{}", name_ident),
        fields,
        service,
        complex,
        graphql,
        deleted_at,
        timestamps,
        updated_at,
    };
    if !model.graphql {
        model.refuse_graphql_keys()?;
    }
    Ok(model)
}

/// `#[expose(name = "User")]`'s value: the type the wire DTO is declared as,
/// and the stem of its `Create…` / `Update…` inputs and OpenAPI schema.
/// Refused unless an identifier, since `format_ident!` panics on one that is not.
fn type_name(written: &Expr) -> syn::Result<String> {
    let lit = require_str_lit(written, "expose", "name", "User")?;
    let name = lit.value();
    if syn::parse_str::<Ident>(&name).is_err() {
        return Err(syn::Error::new_spanned(
            &lit,
            format!(
                "{}: {name:?} is not a Rust identifier — the wire DTO is declared under it, and \
                 its `Create`/`Update` inputs and OpenAPI schema are named from it",
                site("expose", Some("name")),
            ),
        ));
    }
    Ok(name)
}

/// The entity's own `#[sea_orm(from = "org_id")]`, which `#[expose]` reads to
/// find the field holding a `HasOne` relation's foreign key. The ident keeps the
/// literal's span, so a later refusal of the column lands on the name.
fn foreign_key(written: &Expr) -> syn::Result<Ident> {
    let lit = require_str_lit(written, "sea_orm", "from", "org_id")?;
    let column = lit.value();
    if syn::parse_str::<Ident>(&column).is_err() {
        return Err(syn::Error::new_spanned(
            &lit,
            format!(
                "{}: {column:?} is not a column name — `#[expose]` reads it as the field holding \
                 this relation's foreign key, e.g. `from = \"org_id\"`",
                site("sea_orm", Some("from")),
            ),
        ));
    }
    Ok(Ident::new(&column, lit.span()))
}

/// The struct half's key set — the `#[expose]` written on the `Model` — in the
/// order its refusals list them.
const MODEL: Grammar = Grammar::new(
    "expose",
    &[
        "name",
        "service",
        "graphql",
        "soft_delete",
        "timestamps",
        "complex",
    ],
);

/// The field half's key set — the `#[expose]` written on a column, as opposed
/// to the one on the `Model`.
const FIELD: Grammar = Grammar::new(
    "expose",
    &[
        "input",
        "pipe",
        "validate",
        "complexity",
        "via",
        "default",
        "nullable",
    ],
);

/// A field key's list value — `input(create, update)` — each element read as
/// written, or the key refused naming what its list takes when no list follows.
fn listed(arg: &Arg<'_>, takes: &str) -> syn::Result<Vec<Expr>> {
    let input = arg.input();
    let refused =
        |at: proc_macro2::Span| syn::Error::new(at, takes_value("expose", Some(arg.key()), takes));
    if !input.peek(syn::token::Paren) {
        return Err(refused(arg.ident().span()));
    }
    let content;
    syn::parenthesized!(content in input);
    let listed = content
        .parse_terminated(Expr::parse, Token![,])
        .map_err(|stopped| refused(stopped.span()))?;
    Ok(listed.into_iter().collect())
}

/// What a field's key lists, `validate(length(min = 1))`, as written, or the key refused naming
/// `what` it lists, `e_g` one of them.
fn declared(arg: &Arg<'_>, what: &str, e_g: &str) -> syn::Result<TokenStream2> {
    let (input, key) = (arg.input(), arg.key());
    if !input.peek(syn::token::Paren) {
        let takes = format!("a list of {what}, e.g. `{key}({e_g})`");
        let why = takes_value("expose", Some(key), &takes);
        return Err(syn::Error::new(arg.ident().span(), why));
    }
    let content;
    syn::parenthesized!(content in input);
    if content.is_empty() {
        let empty = site("expose", Some(&format!("{key}()")));
        let why = format!("{empty} declares nothing — drop it, or list the {what} you want");
        return Err(syn::Error::new_spanned(arg.ident(), why));
    }
    content.parse()
}

/// Whether `ty` names `Secret` anywhere: bare, or inside another type's
/// arguments (`Option<Secret<String>>`).
pub(crate) fn holds_secret(ty: &Type) -> bool {
    let Type::Path(TypePath { path, .. }) = ty else {
        return false;
    };
    path.segments.iter().any(|segment| {
        segment.ident == "Secret"
            || match &segment.arguments {
                PathArguments::AngleBracketed(args) => args
                    .args
                    .iter()
                    .any(|arg| matches!(arg, GenericArgument::Type(inner) if holds_secret(inner))),
                _ => false,
            }
    })
}

/// Match `HasOne<T>` / `HasMany<T>` on the last path segment.
fn relation_cardinality(ty: &Type) -> Option<(Cardinality, Path)> {
    let Type::Path(TypePath { path, .. }) = ty else {
        return None;
    };
    let last = path.segments.last()?;
    let card = match last.ident.to_string().as_str() {
        "HasOne" => Cardinality::One,
        "HasMany" => Cardinality::Many,
        _ => return None,
    };
    let PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    let GenericArgument::Type(Type::Path(target)) = args.args.first()? else {
        return None;
    };
    Some((card, target.path.clone()))
}

/// The framework's re-export of async-graphql — the root every emitted derive,
/// attribute and `crate = ` override is pinned to.
pub(crate) fn graphql_root() -> TokenStream2 {
    quote!(::nest_rs_seaorm::__private::async_graphql)
}

/// The same root as the **string** a `crate = ` argument takes, built from
/// [`graphql_root`]'s tokens: a stale string would parse fine and silently send
/// the expansion back to the call site's prelude.
pub(crate) fn graphql_root_str() -> String {
    graphql_root().into_iter().map(|t| t.to_string()).collect()
}

/// The trailing async-graphql derive (`SimpleObject` for output objects,
/// `InputObject` for inputs) to splice into a `#[derive(...)]` list.
pub(crate) fn graphql_object_derive(model: &ResourceModel, derive: &str) -> TokenStream2 {
    if !model.graphql {
        return TokenStream2::new();
    }
    let root = graphql_root();
    let derive = format_ident!("{derive}");
    quote! { #root::#derive, }
}

/// The `crate = ` override those derives need: without it async-graphql roots
/// its expansion in the call site's manifest. `#[ComplexObject]` takes it as an
/// argument (`relations::emit_field_resolvers`).
pub(crate) fn graphql_crate_attr(model: &ResourceModel) -> TokenStream2 {
    if !model.graphql {
        return TokenStream2::new();
    }
    let root = graphql_root_str();
    quote! { #[graphql(crate = #root)] }
}

/// Whether the type's last path segment is `Uuid`. Purely syntactic: an alias
/// keeps its own type.
pub(crate) fn is_uuid(ty: &Type) -> bool {
    matches!(ty, Type::Path(tp) if tp.path.segments.last().is_some_and(|s| s.ident == "Uuid"))
}

/// Whether the type is a chrono instant by its spelling: chrono's `DateTime<Tz>`,
/// or one of sea-orm's aliases for it. sea-orm's bare `DateTime` is the naive
/// one, which no edge spells differently. Purely syntactic: an alias of the
/// app's own keeps its own type.
pub(crate) fn is_instant(ty: &Type) -> bool {
    let Type::Path(tp) = ty else {
        return false;
    };
    let Some(last) = tp.path.segments.last() else {
        return false;
    };
    match last.ident.to_string().as_str() {
        "DateTimeWithTimeZone"
        | "DateTimeUtc"
        | "DateTimeLocal"
        | "ChronoDateTimeWithTimeZone"
        | "ChronoDateTimeUtc"
        | "ChronoDateTimeLocal" => true,
        "DateTime" => matches!(last.arguments, PathArguments::AngleBracketed(_)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    #[test]
    fn an_instant_is_read_off_chrono_and_sea_orm_spellings() {
        let instants: [Type; 8] = [
            parse_quote!(DateTimeWithTimeZone),
            parse_quote!(DateTimeUtc),
            parse_quote!(DateTimeLocal),
            parse_quote!(ChronoDateTimeWithTimeZone),
            parse_quote!(ChronoDateTimeUtc),
            parse_quote!(ChronoDateTimeLocal),
            parse_quote!(chrono::DateTime<chrono::Utc>),
            parse_quote!(sea_orm::prelude::DateTimeWithTimeZone),
        ];
        for ty in &instants {
            assert!(is_instant(ty), "{}", ty.to_token_stream());
        }
        let others: [Type; 6] = [
            parse_quote!(DateTime),
            parse_quote!(ChronoDateTime),
            parse_quote!(Date),
            parse_quote!(Time),
            parse_quote!(Option<DateTimeWithTimeZone>),
            parse_quote!(Stamp),
        ];
        for ty in &others {
            assert!(!is_instant(ty), "{}", ty.to_token_stream());
        }
    }

    #[test]
    fn an_update_input_on_the_soft_delete_stamp_is_refused_and_every_other_input_is_built() {
        let expose = |header: TokenStream2, input: TokenStream2| {
            let mut model: ItemStruct = parse_quote! {
                pub struct Model {
                    pub id: i32,
                    #[expose(input(update))]
                    pub name: String,
                    #[expose(input(#input))]
                    pub deleted_at: Option<DateTimeWithTimeZone>,
                }
            };
            parse(header, &mut model)
        };
        let field = |model: &ResourceModel, name: &str| {
            let found = model.fields.iter().find(|f| f.ident == name);
            found.map(|f| (f.in_create, f.in_update))
        };

        let refused = expose(quote!(name = "Thing", soft_delete), quote!(update))
            .err()
            .expect("an update input on the stamp is refused");
        assert_eq!(
            refused.to_string(),
            "#[expose] `input`: `soft_delete` stamps this column on a delete, which alone \
             writes it — drop `update`, or drop `soft_delete`",
        );

        let created = expose(quote!(name = "Thing", soft_delete), quote!(create))
            .expect("a create input on the stamp is built");
        assert_eq!(field(&created, "deleted_at"), Some((true, false)));
        assert_eq!(field(&created, "name"), Some((false, true)));

        let unstamped = expose(quote!(name = "Thing"), quote!(update))
            .expect("an update input on a deleted_at no soft delete stamps is built");
        assert_eq!(field(&unstamped, "deleted_at"), Some((false, true)));
    }

    /// `#[expose(#header)]` over a `Model` holding `fields`.
    fn exposed(header: TokenStream2, fields: TokenStream2) -> syn::Result<ResourceModel> {
        let mut model: ItemStruct = parse_quote! { pub struct Model { #fields } };
        parse(header, &mut model)
    }

    #[test]
    fn a_key_nothing_reads_is_refused_naming_what_to_add_or_drop() {
        let column = quote! { #[expose] pub name: String, };
        let cases = [
            (
                quote!(name = "Thing", service = ThingsService),
                column.clone(),
                "#[expose] `service`: the entity's dataloaders are emitted on it, and only under \
                 `graphql` — add `graphql`, or drop `service`",
            ),
            (
                quote!(name = "Thing", complex),
                column,
                "#[expose] `complex`: it opens the GraphQL object to your own fields, and only \
                 `graphql` emits one — add `graphql`, or drop `complex`",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[sea_orm(primary_key)] #[expose(input(create))] pub id: i32, },
                "#[expose] `input`: the primary key is seeded on insert — a `Uuid` key with a v7 \
                 UUID, any other by the database — and names its row on an update, so no \
                 generated input sets it: drop `input`, and take a key the caller chooses \
                 through a `CreateModel` of your own",
            ),
            (
                quote!(name = "Thing", timestamps),
                quote! { #[expose(input(create))] pub created_at: DateTimeWithTimeZone, },
                "#[expose] `input`: `timestamps` stamps this column with the save's instant, over \
                 what an input carries — drop `create`, or drop `timestamps`",
            ),
            (
                quote!(name = "Thing", timestamps),
                quote! {
                    pub created_at: DateTimeWithTimeZone,
                    #[expose(input(create))]
                    pub updated_at: DateTimeWithTimeZone,
                },
                "#[expose] `input`: `timestamps` stamps this column with the save's instant, over \
                 what an input carries — drop `create`, or drop `timestamps`",
            ),
            (
                quote!(name = "Thing", timestamps),
                quote! {
                    pub created_at: DateTimeWithTimeZone,
                    #[expose(input(update))]
                    pub updated_at: DateTimeWithTimeZone,
                },
                "#[expose] `input`: `timestamps` stamps this column with the save's instant, over \
                 what an input carries — drop `update`, or drop `timestamps`",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[sea_orm(ignore)] #[expose(input(create))] pub total: i32, },
                "#[expose] `input`: an `ignore`d field is no column, so no write stores it — drop \
                 `input`",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[sea_orm(ignore)] #[expose(default = 0)] pub total: i32, },
                "#[expose] `default`: an `ignore`d field is no column, so no insert stores it — \
                 drop `default`",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[sea_orm(ignore)] #[expose(nullable)] pub total: i32, },
                "#[expose] `nullable`: an `ignore`d field is no column, so no grant withholds it — \
                 drop `nullable`",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[expose(validate(email))] pub email: String, },
                "#[expose] `validate`: a rule is checked on an input, and no input carries this \
                 column — drop `validate`, or add the column to one with `input(...)`",
            ),
            (
                quote!(name = "Thing"),
                quote! {
                    #[sea_orm(primary_key)]
                    #[expose(validate(length(min = 1)))]
                    pub id: String,
                },
                "#[expose] `validate`: a rule is checked on an input, and no generated input \
                 carries this field — drop `validate`",
            ),
            (
                quote!(name = "Thing"),
                quote! {
                    #[sea_orm(ignore)]
                    #[expose(validate(length(min = 1)))]
                    pub label: String,
                },
                "#[expose] `validate`: a rule is checked on an input, and no generated input \
                 carries this field — drop `validate`",
            ),
            (
                quote!(name = "Thing", graphql, service = ThingsService),
                quote! {
                    #[sea_orm(belongs_to, from = "org_id", to = "id")]
                    #[expose(validate(length(min = 1)))]
                    pub org: HasOne<crate::orgs::Entity>,
                },
                "#[expose] `validate`: a relation is no column — validate its foreign key column \
                 instead",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[expose(pipe(Trim))] pub email: String, },
                "#[expose] `pipe`: a pipe runs on an input, and no input carries this column — \
                 drop `pipe`, or add the column to one with `input(...)`",
            ),
            (
                quote!(name = "Thing", graphql, service = ThingsService),
                quote! {
                    #[sea_orm(belongs_to, from = "org_id", to = "id")]
                    #[expose(pipe(Trim))]
                    pub org: HasOne<crate::orgs::Entity>,
                },
                "#[expose] `pipe`: a relation is no column — drop `pipe`",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[expose(input(create), pipe())] pub name: String, },
                "#[expose] `pipe()` declares nothing — drop it, or list the pipes you want",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[expose(input())] pub name: String, },
                "#[expose] `input()` declares nothing — drop it for a column the client only \
                 reads, or list `create` and `update`",
            ),
            (
                quote!(name = "Thing"),
                quote! { #[expose(input(create), validate())] pub name: String, },
                "#[expose] `validate()` declares nothing — drop it, or list the `validator` rules \
                 you want",
            ),
        ];
        for (header, fields, sentence) in cases {
            let site = format!("#[expose({header})] {fields}");
            match exposed(header, fields) {
                Ok(_) => panic!("built: {site}"),
                Err(refused) => assert_eq!(refused.to_string(), sentence, "{site}"),
            }
        }
    }

    #[test]
    fn a_complexity_is_built_without_the_flag_that_reads_it() {
        let model = exposed(
            quote!(name = "Thing"),
            quote! { #[expose(complexity = 5)] pub name: String, },
        )
        .expect("a weight another build's `graphql` reads is built");

        assert!(model.fields[0].complexity.is_some());
        let emitted = crate::dto::emit(&model).to_string();
        assert!(!emitted.contains("complexity"), "{emitted}");
    }

    #[test]
    fn a_key_something_reads_is_built() {
        let column = quote! { #[expose] pub name: String, };
        for (header, fields) in [
            (
                quote!(name = "Thing", service = ThingsService, graphql),
                column.clone(),
            ),
            (quote!(name = "Thing", complex, graphql), column),
            (
                quote!(name = "Thing", graphql),
                quote! { #[expose(complexity = 5)] pub name: String, },
            ),
            (
                quote!(name = "Thing"),
                quote! { #[expose(input(create), validate(email))] pub email: String, },
            ),
            (
                quote!(name = "Thing"),
                quote! { #[expose(input(update), validate(email))] pub email: String, },
            ),
            (
                quote!(name = "Thing", timestamps),
                quote! { #[expose(input(update))] pub created_at: DateTimeWithTimeZone, },
            ),
            (
                quote!(name = "Thing"),
                quote! { #[expose(input(create))] pub created_at: DateTimeWithTimeZone, },
            ),
        ] {
            let site = format!("#[expose({header})] {fields}");
            if let Err(refused) = exposed(header, fields) {
                panic!("{site}: {refused}");
            }
        }
    }
}
