//! Shared parser for `#[crud(...)]`, consumed by the HTTP and GraphQL CRUD
//! generators: each reads every key [`CrudDeclaration`] carries, and the types
//! its operations name off the service the `service` key points at
//! ([`CrudDeclaration::types`]).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::{Ident, LitStr, Token, Type};

use crate::grammar::Grammar;

/// How a generated `list` op bounds its result set.
#[derive(Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2: `#[crud]`'s HTTP and GraphQL emitters match it, and a new mode must reach both"
)]
pub enum Paginate {
    /// Keyset over the primary key — the default.
    Cursor,
    /// Explicit opt-out: the full (ability-scoped) collection in one
    /// response, still backstopped by `CrudService::list`'s hard cap.
    None,
}

/// One CRUD operation a `#[crud]` block may generate. The write ops
/// (`Create`/`Update`/`Delete`) each require the service to implement the
/// matching opt-in trait (`Creatable`/`Updatable`/`Deletable`), whose input
/// type the op reads: a missing impl is refused naming the trait and the op.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum CrudOp {
    /// `GET /` — the collection, bounded by [`Paginate`].
    List,
    /// `GET /{id}` — one resource by primary key.
    Get,
    /// `POST /` — needs `Creatable`.
    Create,
    /// `PUT /{id}` — needs `Updatable`.
    Update,
    /// `DELETE /{id}` — needs `Deletable`.
    Delete,
}

impl CrudOp {
    /// The name `ops` and `api` give the op, and the method a controller
    /// writes to take it over.
    pub fn name(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Get => "get",
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }

    /// The method a resolver writes to take the op over, `noun` naming it.
    fn resolver_method(self, noun: &str) -> String {
        match self {
            Self::List | Self::Get => noun.to_owned(),
            Self::Create => format!("create_{noun}"),
            Self::Update => format!("update_{noun}"),
            Self::Delete => format!("delete_{noun}"),
        }
    }
}

/// What `api(<op>(summary = "…", description = "…"))` documents one generated
/// operation with, each `None` keeping the default.
#[derive(Default)]
#[non_exhaustive]
pub struct CrudOpApi {
    /// The operation's OpenAPI `summary`.
    pub summary: Option<LitStr>,
    /// The operation's OpenAPI `description`.
    pub description: Option<LitStr>,
}

/// Which operations a `#[crud]` block generates.
#[non_exhaustive]
pub enum OpsSelection {
    /// No `ops = [...]` given: all five, each resolving only when the service
    /// implements its trait.
    Default,
    /// Explicit `ops = [...]`: exactly the listed ops. Carries the `ops` key
    /// span for diagnostics.
    Explicit(Vec<CrudOp>, Span),
}

/// Resolved per-op generation decision — the answer the generators consume:
/// an op selected and not written by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one flag per operation `ops` names, read by both generators"
)]
pub struct GeneratedOps {
    /// Generate the collection read.
    pub list: bool,
    /// Generate the by-id read.
    pub get: bool,
    /// Generate the create.
    pub create: bool,
    /// Generate the update.
    pub update: bool,
    /// Generate the delete.
    pub delete: bool,
}

impl GeneratedOps {
    /// Whether any op is generated, so the block names the entity at all.
    pub fn any(self) -> bool {
        self.list || self.get || self.create || self.update || self.delete
    }

    /// Whether `op` is generated.
    pub fn generates(self, op: CrudOp) -> bool {
        match op {
            CrudOp::List => self.list,
            CrudOp::Get => self.get,
            CrudOp::Create => self.create,
            CrudOp::Update => self.update,
            CrudOp::Delete => self.delete,
        }
    }

    /// Whether a generated op answers the entity's wire type.
    pub fn answers_rows(self) -> bool {
        self.list || self.get || self.create || self.update
    }
}

/// The types a `#[crud]` block's generated operations name, each a hidden
/// alias [`CrudDeclaration::types`] declares beside the block: read off the
/// service's `CrudService`, `Creatable` and `Updatable` impls and the entity's
/// `Exposed` one, and the function every generated operation reaches the
/// service through.
pub struct CrudTypes {
    /// The hidden function taking the host and answering the service its
    /// `#[inject]` field holds.
    pub service: Ident,
    /// The service's `CrudService::Entity`.
    pub entity: Ident,
    /// The entity's `Exposed::Wire`.
    pub output: Ident,
    /// The service's `Creatable::Create`.
    pub create: Ident,
    /// The service's `Updatable::Update`.
    pub update: Ident,
    /// The aliases and the function, declared beside the block.
    pub aliases: TokenStream2,
}

/// The parsed `#[crud(...)]` declaration both surface generators consume.
pub struct CrudDeclaration {
    /// The entity's `CrudService`, which every generated op delegates to,
    /// through the host's `#[inject]` field of that type, and reads its types
    /// off.
    pub service: Type,
    /// The noun the block writes for `get`, `create`, `update` and `delete`.
    singular: Option<LitStr>,
    /// The noun the block writes for `list`.
    plural: Option<LitStr>,
    /// Which operations to generate.
    pub ops: OpsSelection,
    /// How the generated list op bounds its result set. Defaults to
    /// [`Paginate::Cursor`] — an unbounded list is an explicit opt-out
    /// (`paginate = none`), never the silent default.
    pub paginate: Paginate,
    /// Where `paginate` was written, for a refusal when `ops` leaves `list` out.
    paginate_written: Option<Span>,
    /// `api(…)`: each documented operation, its docs and where it was named.
    api: Vec<(CrudOp, CrudOpApi, Span)>,
    /// Where `api` was written, for an edge that documents no operation.
    api_written: Option<Span>,
}

impl CrudDeclaration {
    /// The docs `api(…)` gives `op`, when it names it.
    pub fn api(&self, op: CrudOp) -> Option<&CrudOpApi> {
        self.api
            .iter()
            .find_map(|(named, api, _)| (*named == op).then_some(api))
    }

    /// Take `api(…)` off the declaration, for an edge whose operations it documents
    /// none of: where it was written, if it was.
    pub fn take_api(&mut self) -> Option<Span> {
        self.api.clear();
        self.api_written.take()
    }

    /// The noun the block writes for `op`.
    fn noun(&self, op: CrudOp) -> Option<&LitStr> {
        match op {
            CrudOp::List => self.plural.as_ref(),
            CrudOp::Get | CrudOp::Create | CrudOp::Update | CrudOp::Delete => {
                self.singular.as_ref()
            }
        }
    }

    /// The method `op` is on the resolver `host`: named by the noun the block
    /// writes for it, or by the one read off `host`.
    pub fn resolver_method(&self, op: CrudOp, host: &Ident) -> String {
        let noun = self
            .noun(op)
            .map_or_else(|| read_noun(op, host), LitStr::value);
        op.resolver_method(&noun)
    }

    /// The noun wording `op`'s default summary on the controller `host`, in
    /// PascalCase: the one the block writes for it, or the one read off `host`.
    pub fn controller_noun(&self, op: CrudOp, host: &Ident) -> String {
        self.noun(op).map_or_else(
            || resource_noun(host, "Controller"),
            |noun| crate::casing::pascal_case(&Ident::new(&noun.value(), noun.span())).to_string(),
        )
    }

    /// Whether `ops` selects `op`; every op when it was not written.
    pub fn selects(&self, op: CrudOp) -> bool {
        match &self.ops {
            OpsSelection::Default => true,
            OpsSelection::Explicit(ops, _) => ops.contains(&op),
        }
    }

    /// Resolve which ops to generate beside the block's own methods —
    /// `written` holds their names, `method_of` names the method that takes an
    /// op over on this edge. A selected op the block writes is not generated.
    ///
    /// Refused, never a silently dropped declaration: a key configuring an op
    /// `ops` leaves out, `api(<op>(…))` or `paginate` beside the op written
    /// by hand, which nothing generated would read, and a written noun giving
    /// `list` and another selected op one method.
    pub fn generated_ops(
        &self,
        written: &HashSet<String>,
        method_of: impl Fn(CrudOp) -> String,
    ) -> syn::Result<GeneratedOps> {
        self.refuse_excluded_keys()?;
        self.refuse_one_name_for_two_ops(&method_of)?;
        let by_hand = |op: CrudOp| {
            let method = method_of(op);
            written.contains(&method).then_some(method)
        };
        if let (Some(at), Some(method)) = (self.paginate_written, by_hand(CrudOp::List)) {
            return Err(hand_written_op_key(
                at,
                "paginate",
                CrudOp::List,
                &method,
                "drop `paginate = …`: the method bounds its own list",
            ));
        }
        for (op, _, at) in &self.api {
            if let Some(method) = by_hand(*op) {
                return Err(hand_written_op_key(
                    *at,
                    "api",
                    *op,
                    &method,
                    &format!("drop `{}(…)`: give that method its own `#[api]`", op.name()),
                ));
            }
        }
        let generates = |op: CrudOp| self.selects(op) && by_hand(op).is_none();
        Ok(GeneratedOps {
            list: generates(CrudOp::List),
            get: generates(CrudOp::Get),
            create: generates(CrudOp::Create),
            update: generates(CrudOp::Update),
            delete: generates(CrudOp::Delete),
        })
    }

    /// Refuse a key that configures an op `ops` leaves out.
    fn refuse_excluded_keys(&self) -> syn::Result<()> {
        if let Some(written) = self.paginate_written
            && !self.selects(CrudOp::List)
        {
            return Err(excluded_op_key(written, "paginate", "list", "paginate = …"));
        }
        if let Some((op, _, written)) = self.api.iter().find(|(op, ..)| !self.selects(*op)) {
            let name = op.name();
            return Err(excluded_op_key(
                *written,
                "api",
                name,
                &format!("{name}(…)"),
            ));
        }
        Ok(())
    }

    /// Refuse a written noun giving `list` and another selected op one method;
    /// the two names read off a host never meet.
    fn refuse_one_name_for_two_ops(&self, method_of: impl Fn(CrudOp) -> String) -> syn::Result<()> {
        let (key, noun) = match (&self.plural, &self.singular) {
            (Some(plural), _) => ("plural", plural),
            (None, Some(singular)) => ("singular", singular),
            (None, None) => return Ok(()),
        };
        let list = method_of(CrudOp::List);
        let twin = BY_THE_SINGULAR
            .into_iter()
            .find(|op| self.selects(*op) && method_of(*op) == list);
        match twin {
            Some(twin) if self.selects(CrudOp::List) => Err(syn::Error::new(
                noun.span(),
                format!(
                    "{}: `list` and `{}` would both be named `{list}` — write two distinct \
                     nouns, e.g. `singular = \"news_item\", plural = \"news\"`",
                    crate::args::site("crud", Some(key)),
                    twin.name(),
                ),
            )),
            _ => Ok(()),
        }
    }

    /// Refuse a noun when `reads` answers no for every op it names: nothing the
    /// block generates would read it.
    pub fn refuse_unread_nouns(&self, reads: impl Fn(CrudOp) -> bool) -> syn::Result<()> {
        if let Some(noun) = &self.plural
            && !reads(CrudOp::List)
        {
            return Err(unread_noun(noun, "plural", "the `list` op"));
        }
        if let Some(noun) = &self.singular
            && !BY_THE_SINGULAR.into_iter().any(&reads)
        {
            return Err(unread_noun(
                noun,
                "singular",
                "the `get`, `create`, `update` and `delete` ops",
            ));
        }
        Ok(())
    }

    /// The types `ops` name on the block `#[crud]` decorates, `self_ty` its
    /// host named `host`: aliases of the projections off the service, and the
    /// one function reaching the service through the host's `#[inject]` field
    /// of its type, so a host injecting none is refused once, at the block.
    /// The service is read through `edge`, a `usize` const of the trait the
    /// edge's struct half implements on its host: on another edge's struct that
    /// const is the block's one error, whatever the service offers.
    /// Only what a generated op reads is declared, so none is left unused.
    pub fn types(
        &self,
        host: &Ident,
        self_ty: &Type,
        edge: &TokenStream2,
        ops: GeneratedOps,
    ) -> CrudTypes {
        let host = host.unraw();
        let alias = |what: &str| format_ident!("__NestrsCrud{}{}", host, what);
        let written = &self.service;
        let accessor = format_ident!(
            "__nestrs_crud_{}_service",
            crate::casing::snake_case(&host.to_string())
        );
        let service = alias("Service");
        let entity = alias("Entity");
        let output = alias("Output");
        let create = alias("Create");
        let update = alias("Update");
        // An array's length is a body of its own: a host with no `edge` is refused there,
        // once, and rustc asks nothing of a type read off it. A reference, for a `dyn` service.
        let reached = ops.any().then(|| {
            quote! {
                #[doc(hidden)]
                type #service = <<[&'static #written; #edge] as ::core::iter::IntoIterator>::Item
                    as ::core::ops::Deref>::Target;
                #[doc(hidden)]
                fn #accessor(host: &#self_ty) -> &#service {
                    <#self_ty as ::nest_rs_core::__private::Injects<#service>>::injected(host)
                }
                #[doc(hidden)]
                type #entity = <#service as ::nest_rs_seaorm::CrudService>::Entity;
            }
        });
        let output_alias = ops.answers_rows().then(|| {
            quote! {
                #[doc(hidden)]
                type #output = <#entity as ::nest_rs_seaorm::Exposed>::Wire;
            }
        });
        let create_alias = ops.create.then(|| {
            quote! {
                #[doc(hidden)]
                type #create = <#service as ::nest_rs_seaorm::Creatable>::Create;
            }
        });
        let update_alias = ops.update.then(|| {
            quote! {
                #[doc(hidden)]
                type #update = <#service as ::nest_rs_seaorm::Updatable>::Update;
            }
        });
        CrudTypes {
            service: accessor,
            entity,
            output,
            create,
            update,
            aliases: quote! { #reached #output_alias #create_alias #update_alias },
        }
    }
}

/// The refusal of a key that configures one op, declared beside an `ops` that
/// leaves that op out.
fn excluded_op_key(written: Span, key: &str, op: &str, drop: &str) -> syn::Error {
    syn::Error::new(
        written,
        format!(
            "{} configures the `{op}` op, which `ops` leaves out — list `{op}` in `ops` to \
             generate it, or drop `{drop}`",
            crate::args::site("crud", Some(key)),
        ),
    )
}

/// The refusal of a key that configures one op, declared beside the method
/// the block writes to take that op over: nothing generated would read it.
fn hand_written_op_key(
    written: Span,
    key: &str,
    op: CrudOp,
    method: &str,
    remedy: &str,
) -> syn::Error {
    syn::Error::new(
        written,
        format!(
            "{} configures the `{}` op, which this block writes by hand as `fn {method}` — \
             {remedy}",
            crate::args::site("crud", Some(key)),
            op.name(),
        ),
    )
}

/// The refusal of a noun no generated op reads.
fn unread_noun(noun: &LitStr, key: &str, named: &str) -> syn::Error {
    syn::Error::new(
        noun.span(),
        format!(
            "{} is the noun of {named}, and nothing this block generates reads it — drop \
             `{key} = …`",
            crate::args::site("crud", Some(key)),
        ),
    )
}

/// Every key `#[crud]` takes, in declaration order.
const CRUD: Grammar = Grammar::new(
    "crud",
    &["service", "singular", "plural", "ops", "paginate", "api"],
);

/// The operations `singular` names; `plural` names the list alone.
const BY_THE_SINGULAR: [CrudOp; 4] = [CrudOp::Get, CrudOp::Create, CrudOp::Update, CrudOp::Delete];

/// The words Rust keeps even from a raw identifier, so no method is named by one.
const PATH_KEYWORDS: [&str; 3] = ["crate", "self", "super"];

/// The operations `api(…)` documents, named as `ops` names them.
const CRUD_API: Grammar =
    Grammar::new("crud", &["list", "get", "create", "update", "delete"]).under("api");

/// What `api(<op>(…))` sets on one operation.
const CRUD_OP_API: Grammar = Grammar::new("crud", &["summary", "description"]).under("api");

const API_LIST: &str = "each operation's docs, e.g. `api(get(summary = \"Get a user by id\"))`";

/// An operation by the name `ops` and `api` give it.
fn op_named(name: &str) -> Option<CrudOp> {
    match name {
        "list" => Some(CrudOp::List),
        "get" => Some(CrudOp::Get),
        "create" => Some(CrudOp::Create),
        "update" => Some(CrudOp::Update),
        "delete" => Some(CrudOp::Delete),
        _ => None,
    }
}

/// `api(get(summary = "…"), list(description = "…"))`, read at `arg`.
fn parse_api(arg: &crate::grammar::Arg<'_>) -> syn::Result<Vec<(CrudOp, CrudOpApi, Span)>> {
    let input = arg.input();
    if !input.peek(syn::token::Paren) {
        return Err(syn::Error::new(
            arg.ident().span(),
            crate::args::takes_value("crud", Some("api"), API_LIST),
        ));
    }
    let content;
    syn::parenthesized!(content in input);
    let mut documented = Vec::new();
    CRUD_API.parse(&content, |op_arg| {
        let Some(op) = op_named(op_arg.key()) else {
            return Ok(());
        };
        let input = op_arg.input();
        if !input.peek(syn::token::Paren) {
            return Err(syn::Error::new(
                op_arg.ident().span(),
                crate::args::takes_value("crud", Some("api"), API_LIST),
            ));
        }
        let docs;
        syn::parenthesized!(docs in input);
        let mut api = CrudOpApi::default();
        CRUD_OP_API.parse(&docs, |doc| {
            match doc.key() {
                "summary" => api.summary = Some(doc.str_lit("Get a user by id")?),
                "description" => api.description = Some(doc.str_lit("…")?),
                // The grammar hands over only its own keys.
                _ => {}
            }
            Ok(())
        })?;
        documented.push((op, api, op_arg.ident().span()));
        Ok(())
    })?;
    Ok(documented)
}

const PAGINATE: [&str; 2] = ["cursor", "none"];

const SERVICE: &str = "the type of the injected `CrudService`, e.g. `service = UsersService`";

/// `service`'s value: the service's type. A lone lowercase name reads as the
/// field holding it, the key's earlier spelling, and is refused naming what
/// to write.
fn service_type(input: ParseStream) -> syn::Result<Type> {
    let written: Type = value_of(input, "service", SERVICE)?;
    if let Type::Path(path) = &written
        && path.qself.is_none()
        && let Some(field) = path.path.get_ident()
        && field
            .unraw()
            .to_string()
            .starts_with(|first: char| first.is_ascii_lowercase() || first == '_')
    {
        return Err(syn::Error::new_spanned(
            field,
            format!(
                "{} names the service's type, not the field holding it — write the type of \
                 `{field}`, e.g. `service = UsersService`: every generated operation reaches \
                 the service through the host's `#[inject]` field of that type",
                crate::args::site("crud", Some("service")),
            ),
        ));
    }
    Ok(written)
}

/// `singular`'s or `plural`'s value: a noun as a method spells it.
fn written_noun(arg: &crate::grammar::Arg<'_>, example: &str) -> syn::Result<LitStr> {
    let written = arg.str_lit(example)?;
    let noun = written.value();
    let is_a_word = |word: &str| {
        !word.is_empty()
            && word
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    if noun.starts_with(|first: char| first.is_ascii_lowercase())
        && noun.split('_').all(is_a_word)
        && !PATH_KEYWORDS.contains(&noun.as_str())
    {
        return Ok(written);
    }
    let key = arg.key();
    Err(syn::Error::new(
        written.span(),
        format!(
            "{}: {noun:?} is not a method's name — it takes a snake_case noun other than \
             `crate`, `self` and `super`, e.g. `{key} = \"{example}\"`",
            crate::args::site("crud", Some(key)),
        ),
    ))
}

const OPS_LIST: &str = "a list of operations, e.g. `ops = [list, get]`";

/// Parse a key's value, refusing one of the wrong kind with the shared value
/// sentence rather than syn's `expected identifier`.
fn value_of<T: Parse>(input: ParseStream, key: &str, what: &str) -> syn::Result<T> {
    input.parse().map_err(|error| {
        syn::Error::new(
            error.span(),
            crate::args::takes_value("crud", Some(key), what),
        )
    })
}

impl Parse for CrudDeclaration {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut service = None;
        let mut singular = None;
        let mut plural = None;
        let mut ops = OpsSelection::Default;
        let mut paginate = Paginate::Cursor;
        let mut paginate_written = None;
        let mut api = Vec::new();
        let mut api_written = None;

        CRUD.parse(input, |arg| {
            match arg.key() {
                "service" => service = Some(service_type(arg.value()?)?),
                "singular" => singular = Some(written_noun(&arg, "blog_category")?),
                "plural" => plural = Some(written_noun(&arg, "blog_categories")?),
                "ops" => {
                    let ops_span = arg.ident().span();
                    let input = arg.value()?;
                    if !input.peek(syn::token::Bracket) {
                        return Err(syn::Error::new(
                            input.span(),
                            crate::args::takes_value("crud", Some("ops"), OPS_LIST),
                        ));
                    }
                    let content;
                    syn::bracketed!(content in input);
                    let idents = content.parse_terminated(
                        |element: ParseStream| value_of::<Ident>(element, "ops", OPS_LIST),
                        Token![,],
                    )?;
                    let mut selected = Vec::new();
                    for id in idents {
                        let Some(op) = op_named(&id.to_string()) else {
                            return Err(syn::Error::new(
                                id.span(),
                                crate::args::unknown_value(
                                    "crud",
                                    "op",
                                    &id.to_string(),
                                    CRUD_API.keys(),
                                ),
                            ));
                        };
                        selected.push(op);
                    }
                    if selected.is_empty() {
                        return Err(syn::Error::new(
                            ops_span,
                            format!(
                                "{} declares nothing — drop the argument to generate the \
                                 default set, or list the operations you want",
                                crate::args::site("crud", Some("ops = []")),
                            ),
                        ));
                    }
                    ops = OpsSelection::Explicit(selected, ops_span);
                }
                "paginate" => {
                    paginate_written = Some(arg.ident().span());
                    let mode: Ident = arg.value()?.parse().map_err(|error| {
                        syn::Error::new(
                            error.span(),
                            crate::args::takes_one_of("crud", "paginate", &PAGINATE),
                        )
                    })?;
                    paginate = match mode.to_string().as_str() {
                        "cursor" => Paginate::Cursor,
                        "none" => Paginate::None,
                        other => {
                            return Err(syn::Error::new(
                                mode.span(),
                                crate::args::unknown_value("crud", "paginate", other, &PAGINATE),
                            ));
                        }
                    };
                }
                "api" => {
                    api_written = Some(arg.ident().span());
                    api = parse_api(&arg)?;
                }
                // The grammar hands over only its own keys.
                _ => {}
            }
            Ok(())
        })?;

        let service = service.ok_or_else(|| {
            syn::Error::new(
                Span::call_site(),
                format!(
                    "{} (the injected `CrudService` every generated operation delegates to \
                     and reads its types off)",
                    crate::args::missing_argument("crud", "service", "UsersService"),
                ),
            )
        })?;

        Ok(CrudDeclaration {
            service,
            singular,
            plural,
            ops,
            paginate,
            paginate_written,
            api,
            api_written,
        })
    }
}

/// Parse a `#[crud(...)]` attribute's tokens into a [`CrudDeclaration`].
pub fn parse_crud_args(args: TokenStream2) -> syn::Result<CrudDeclaration> {
    syn::parse2(args)
}

/// The resource a `#[crud]` host serves, read off its name: its `role` suffix
/// dropped and the rest made [`singular`](crate::__private::singular) —
/// `UsersController` → `User`. A host named for its role alone keeps its
/// name.
fn resource_noun(host: &Ident, role: &str) -> String {
    let name = host.to_string();
    let stem = name
        .strip_suffix(role)
        .filter(|stem| !stem.is_empty())
        .unwrap_or(&name);
    crate::casing::singular(stem)
}

/// The snake-cased resource a `#[crud]` resolver serves, the base of the
/// operation names it generates (`UsersResolver` → `user`, so `users`, `user`,
/// `create_user`, …), which async-graphql camelCases.
///
/// Pluralization is naive (`Category` → `categorys`), and so is the singular a
/// host named in the singular over a noun ending in `s` reads (`StatusResolver`
/// → `statu`, where `StatusesResolver` → `status`); a block writes `singular`
/// or `plural` where that matters.
fn resolver_singular(host: &Ident) -> String {
    crate::casing::snake_case(&resource_noun(host, "Resolver"))
}

/// The noun naming `op` on a resolver whose block writes none.
fn read_noun(op: CrudOp, host: &Ident) -> String {
    let singular = resolver_singular(host);
    match op {
        CrudOp::List => format!("{singular}s"),
        CrudOp::Get | CrudOp::Create | CrudOp::Update | CrudOp::Delete => singular,
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;
    use syn::parse_quote;

    use super::*;

    fn parse(args: proc_macro2::TokenStream) -> syn::Result<CrudDeclaration> {
        parse_crud_args(args)
    }

    /// The ops a controller block writing none by hand generates.
    fn resolve(cfg: &CrudDeclaration) -> syn::Result<GeneratedOps> {
        cfg.generated_ops(&HashSet::new(), |op| op.name().to_owned())
    }

    /// The method `op` is on the resolver `host` under `args`.
    fn method(args: TokenStream2, op: CrudOp, host: &str) -> String {
        parse(args)
            .expect("the arguments parse")
            .resolver_method(op, &Ident::new(host, Span::call_site()))
    }

    /// The ops the resolver `host`, writing none by hand, generates under `args`.
    fn resolve_on(args: TokenStream2, host: &str) -> syn::Result<GeneratedOps> {
        let host = Ident::new(host, Span::call_site());
        let cfg = parse(args)?;
        cfg.generated_ops(&HashSet::new(), |op| cfg.resolver_method(op, &host))
    }

    const OPS: [CrudOp; 5] = [
        CrudOp::List,
        CrudOp::Get,
        CrudOp::Create,
        CrudOp::Update,
        CrudOp::Delete,
    ];

    const ALL: GeneratedOps = GeneratedOps {
        list: true,
        get: true,
        create: true,
        update: true,
        delete: true,
    };

    #[test]
    fn the_service_alone_generates_all_five_ops() {
        let cfg = parse(quote! { service = UsersService }).expect("the service alone parses");
        assert_eq!(resolve(&cfg).expect("resolves"), ALL);
    }

    #[test]
    fn an_api_taken_off_the_declaration_configures_no_op() {
        let mut cfg = parse(quote! {
            service = UsersService, ops = [list], api(get(summary = "Get a user"))
        })
        .expect("parses");
        assert!(resolve(&cfg).is_err(), "`ops` leaves `get` out");

        assert!(cfg.take_api().is_some());

        assert!(cfg.api(CrudOp::Get).is_none());
        let ops = resolve(&cfg).expect("no key is left to configure an op");
        assert!(ops.list && !ops.get);
        assert!(cfg.take_api().is_none());
    }

    #[test]
    fn the_keys_restating_the_services_types_are_refused() {
        for key in ["entity", "output", "create", "update"] {
            let ident = Ident::new(key, Span::call_site());
            let Err(refusal) = parse(quote! { service = UsersService, #ident = T }) else {
                panic!("`{key}` is no `#[crud]` key");
            };
            assert_eq!(
                refusal.to_string(),
                format!(
                    "unknown #[crud] argument `{key}`; expected `service`, `singular`, \
                     `plural`, `ops`, `paginate` or `api`"
                ),
            );
        }
    }

    #[test]
    fn a_crud_without_its_service_is_refused_naming_the_key() {
        let Err(refusal) = parse(quote! { ops = [list] }) else {
            panic!("the service is required");
        };
        assert!(refusal.to_string().contains("`service`"), "{refusal}");
    }

    #[test]
    fn the_types_are_read_off_the_service_the_key_names() {
        let cfg = parse(quote! { service = UsersService }).expect("parses");
        let host: Ident = parse_quote!(UsersController);
        let self_ty: Type = parse_quote!(UsersController);
        let types = cfg.types(&host, &self_ty, &quote!(EDGE), ALL);
        let aliases = types.aliases.to_string();
        let service = quote! {
            type __NestrsCrudUsersControllerService =
                <<[&'static UsersService; EDGE] as ::core::iter::IntoIterator>::Item
                    as ::core::ops::Deref>::Target;
        };
        assert!(aliases.contains(&service.to_string()), "{aliases}");
        assert_eq!(
            aliases.matches("UsersService").count(),
            1,
            "nothing is read off the service as written: {aliases}"
        );
        assert!(
            aliases.contains(
                "fn __nestrs_crud_users_controller_service (host : & UsersController) -> & \
                 __NestrsCrudUsersControllerService { < UsersController as :: nest_rs_core :: \
                 __private :: Injects < __NestrsCrudUsersControllerService >> :: injected (host) }"
            ),
            "{aliases}",
        );
        for read in [
            "< __NestrsCrudUsersControllerService as :: nest_rs_seaorm :: CrudService > :: Entity",
            "< __NestrsCrudUsersControllerEntity as :: nest_rs_seaorm :: Exposed > :: Wire",
            "< __NestrsCrudUsersControllerService as :: nest_rs_seaorm :: Creatable > :: Create",
            "< __NestrsCrudUsersControllerService as :: nest_rs_seaorm :: Updatable > :: Update",
        ] {
            assert!(aliases.contains(read), "{read}: {aliases}");
        }
        assert_eq!(
            types.entity.to_string(),
            "__NestrsCrudUsersControllerEntity"
        );
        assert_eq!(
            types.service.to_string(),
            "__nestrs_crud_users_controller_service"
        );
    }

    #[test]
    fn a_block_naming_its_host_by_path_reaches_its_service_by_type() {
        let cfg = parse(quote! { service = crate::users::UsersService }).expect("parses");
        let host: Ident = parse_quote!(UsersController);
        let self_ty: Type = parse_quote!(super::http::UsersController);
        let aliases = cfg
            .types(&host, &self_ty, &quote!(EDGE), ALL)
            .aliases
            .to_string();
        let written = quote!([&'static crate::users::UsersService; EDGE]).to_string();
        assert!(aliases.contains(&written), "{aliases}");
        assert!(
            aliases.contains(
                "< super :: http :: UsersController as :: nest_rs_core :: __private :: Injects < \
                 __NestrsCrudUsersControllerService >> :: injected (host)"
            ),
            "{aliases}",
        );
    }

    #[test]
    fn a_field_written_for_the_service_is_refused_naming_the_type_to_write() {
        for field in [quote!(svc), quote!(svc_users), quote!(r#notes)] {
            let Err(refusal) = parse(quote! { service = #field }) else {
                panic!("`{field}` reads as a field");
            };
            assert!(
                refusal.to_string().starts_with(
                    "#[crud] `service` names the service's type, not the field holding it"
                ),
                "{refusal}",
            );
        }
        assert!(parse(quote! { service = users::UsersService }).is_ok());
    }

    #[test]
    fn only_the_types_a_generated_op_reads_are_declared() {
        let cfg = parse(quote! { service = UsersService }).expect("parses");
        let host: Ident = parse_quote!(NotesController);
        let self_ty: Type = parse_quote!(NotesController);
        let read_only = GeneratedOps {
            create: false,
            update: false,
            delete: false,
            ..ALL
        };
        let aliases = cfg
            .types(&host, &self_ty, &quote!(EDGE), read_only)
            .aliases
            .to_string();
        assert!(aliases.contains("Exposed"), "{aliases}");
        assert!(!aliases.contains("Creatable") && !aliases.contains("Updatable"));
        let delete_only = GeneratedOps {
            list: false,
            get: false,
            ..read_only
        };
        let delete_only = GeneratedOps {
            delete: true,
            ..delete_only
        };
        let aliases = cfg
            .types(&host, &self_ty, &quote!(EDGE), delete_only)
            .aliases
            .to_string();
        assert!(aliases.contains("CrudService") && !aliases.contains("Exposed"));
        let none = GeneratedOps {
            delete: false,
            ..delete_only
        };
        assert!(
            cfg.types(&host, &self_ty, &quote!(EDGE), none)
                .aliases
                .is_empty()
        );
    }

    /// The names a GraphQL client asks for, pinned: a host named in the
    /// singular over a noun ending in `s` loses the `s`, and its plural reads
    /// the noun whole.
    #[test]
    fn a_singular_host_over_a_noun_ending_in_s_reads_it_without_the_s() {
        let names = |host: &str| {
            [CrudOp::Get, CrudOp::List, CrudOp::Create]
                .map(|op| method(quote!(service = S), op, host))
        };
        assert_eq!(names("StatusResolver"), ["statu", "status", "create_statu"]);
        assert_eq!(
            names("StatusesResolver"),
            ["status", "statuss", "create_status"]
        );
        assert_eq!(names("AliasResolver"), ["alia", "alias", "create_alia"]);
        let controller = Ident::new("StatusController", Span::call_site());
        assert_eq!(resource_noun(&controller, "Controller"), "Statu");
    }

    #[test]
    fn the_resource_is_read_off_the_hosts_name() {
        for (host, role, noun) in [
            ("UsersController", "Controller", "User"),
            ("PostController", "Controller", "Post"),
            ("CategoriesResolver", "Resolver", "Category"),
            ("Things", "Controller", "Thing"),
            ("Controller", "Controller", "Controller"),
        ] {
            let host = Ident::new(host, Span::call_site());
            assert_eq!(resource_noun(&host, role), noun);
        }
        let host: Ident = parse_quote!(ArtistExhibitionsResolver);
        assert_eq!(resolver_singular(&host), "artist_exhibition");
    }

    #[test]
    fn a_key_beside_the_op_written_by_hand_is_refused_naming_the_method() {
        let written: HashSet<String> = ["users".to_owned(), "user".to_owned()].into();
        let host: Ident = parse_quote!(UsersResolver);
        let paginated = parse(quote! { service = UsersService, paginate = none }).expect("parses");
        let resolver = |op: CrudOp| paginated.resolver_method(op, &host);
        let Err(refusal) = paginated.generated_ops(&written, resolver) else {
            panic!("a `paginate` beside the hand-written list is refused");
        };
        assert_eq!(
            refusal.to_string(),
            "#[crud] `paginate` configures the `list` op, which this block writes by hand as \
             `fn users` — drop `paginate = …`: the method bounds its own list",
        );
        let documented = parse(quote! { service = UsersService, api(get(summary = "Get a user")) })
            .expect("parses");
        let resolver = |op: CrudOp| documented.resolver_method(op, &host);
        let Err(refusal) = documented.generated_ops(&written, resolver) else {
            panic!("an `api` for the hand-written op is refused");
        };
        assert!(
            refusal
                .to_string()
                .contains("`api` configures the `get` op")
                && refusal.to_string().contains("`fn user`"),
            "{refusal}",
        );
    }

    #[test]
    fn an_op_written_by_hand_is_not_generated() {
        let written: HashSet<String> = ["create".to_owned(), "delete".to_owned()].into();
        let cfg = parse(quote! { service = UsersService }).expect("parses");
        let ops = cfg
            .generated_ops(&written, |op| op.name().to_owned())
            .expect("the block's own methods resolve");
        assert!(ops.list && ops.get && ops.update);
        assert!(!ops.create && !ops.delete, "the block's own methods win");
    }

    #[test]
    fn each_op_is_named_as_ops_names_it_and_as_a_resolver_writes_it() {
        assert_eq!(
            OPS.map(CrudOp::name),
            ["list", "get", "create", "update", "delete"]
        );
        assert_eq!(
            OPS.map(|op| method(quote!(service = S), op, "ArtistExhibitionsResolver")),
            [
                "artist_exhibitions",
                "artist_exhibition",
                "create_artist_exhibition",
                "update_artist_exhibition",
                "delete_artist_exhibition",
            ]
        );
        for op in OPS {
            assert_eq!(op_named(op.name()), Some(op), "{op:?}");
        }
    }

    #[test]
    fn a_paginate_for_an_excluded_list_is_refused() {
        for mode in [quote!(none), quote!(cursor)] {
            let cfg = parse(quote! { service = UsersService, ops = [get], paginate = #mode })
                .expect("the arguments parse");
            let Err(refusal) = resolve(&cfg) else {
                panic!("a `paginate` for an excluded `list` is refused");
            };
            assert_eq!(
                refusal.to_string(),
                "#[crud] `paginate` configures the `list` op, which `ops` leaves out — list \
                 `list` in `ops` to generate it, or drop `paginate = …`",
            );
        }
        let reversed =
            parse(quote! { service = UsersService, paginate = none, ops = [get, delete] })
                .expect("the arguments parse");
        assert!(resolve(&reversed).is_err());
        let unwritten = parse(quote! { service = UsersService, ops = [get] }).expect("parses");
        assert!(resolve(&unwritten).is_ok());
        let listed = parse(quote! { service = UsersService, ops = [list], paginate = none })
            .expect("parses");
        assert!(resolve(&listed).is_ok_and(|ops| ops.list));
    }

    #[test]
    fn explicit_partial_selection_generates_only_listed_ops() {
        let cfg =
            parse(quote! { service = UsersService, ops = [list, get, delete] }).expect("parses");
        let ops = resolve(&cfg).expect("resolves");
        assert!(ops.list && ops.get && ops.delete);
        assert!(!ops.create && !ops.update);
        let cfg = parse(quote! { service = UsersService, ops = [get, create] }).expect("parses");
        let ops = resolve(&cfg).expect("resolves");
        assert!(ops.get && ops.create);
        assert!(!ops.list && !ops.update && !ops.delete);
    }

    #[test]
    fn unknown_op_name_is_rejected() {
        let err = match parse(quote! { service = UsersService, ops = [list, frobnicate] }) {
            Ok(_) => panic!("unknown op must fail to parse"),
            Err(e) => e,
        };
        assert!(err.to_string().contains("frobnicate"));
    }

    /// The names a published schema serves, which a block writing no noun keeps.
    #[test]
    fn a_block_writing_no_noun_reads_every_name_off_its_host() {
        assert_eq!(
            OPS.map(|op| method(quote!(service = S), op, "CountriesResolver")),
            [
                "countrys",
                "country",
                "create_country",
                "update_country",
                "delete_country",
            ]
        );
        for (host, list, get) in [
            ("CurrenciesResolver", "currencys", "currency"),
            ("StatusesResolver", "statuss", "status"),
            ("NewsResolver", "news", "new"),
        ] {
            assert_eq!(method(quote!(service = S), CrudOp::List, host), list);
            assert_eq!(method(quote!(service = S), CrudOp::Get, host), get);
        }
    }

    #[test]
    fn a_written_noun_names_its_own_ops_and_leaves_the_others_the_hosts() {
        let plural = quote!(service = S, plural = "countries");
        assert_eq!(
            OPS.map(|op| method(plural.clone(), op, "CountriesResolver")),
            [
                "countries",
                "country",
                "create_country",
                "update_country",
                "delete_country",
            ]
        );
        let both = quote!(service = S, singular = "status", plural = "statuses");
        assert_eq!(
            OPS.map(|op| method(both.clone(), op, "StatusResolver")),
            [
                "statuses",
                "status",
                "create_status",
                "update_status",
                "delete_status",
            ]
        );
        let singular = quote!(service = S, singular = "news_item");
        assert_eq!(
            method(singular.clone(), CrudOp::List, "NewsResolver"),
            "news"
        );
        assert_eq!(
            method(singular, CrudOp::Create, "NewsResolver"),
            "create_news_item"
        );
    }

    #[test]
    fn a_noun_is_snake_case_words_a_method_can_be_named_by() {
        for noun in ["country", "artist_exhibitions", "covid_19", "news2"] {
            assert!(parse(quote!(service = S, plural = #noun)).is_ok(), "{noun}");
        }
        for noun in [
            "",
            "Countries",
            "blogCategories",
            "blog-categories",
            "blog categories",
            "_countries",
            "countries_",
            "blog__categories",
            "2fa",
            "étés",
            "crate",
            "self",
            "super",
        ] {
            for (args, site) in [
                (
                    quote!(service = S, singular = #noun),
                    "#[crud] `singular`: ",
                ),
                (quote!(service = S, plural = #noun), "#[crud] `plural`: "),
            ] {
                let Err(refusal) = parse(args) else {
                    panic!("{noun:?} names no method");
                };
                assert!(refusal.to_string().starts_with(site), "{refusal}");
            }
        }
        let Err(refusal) = parse(quote!(service = S, plural = "blogCategories")) else {
            panic!("a camelCase noun is refused");
        };
        assert_eq!(
            refusal.to_string(),
            "#[crud] `plural`: \"blogCategories\" is not a method's name — it takes a snake_case \
             noun other than `crate`, `self` and `super`, e.g. `plural = \"blog_categories\"`",
        );
    }

    #[test]
    fn a_written_noun_giving_the_list_another_ops_name_is_refused() {
        for (args, host, site) in [
            (
                quote!(service = S, singular = "news", plural = "news"),
                "NewsResolver",
                "#[crud] `plural`: ",
            ),
            (
                quote!(service = S, singular = "news"),
                "NewsResolver",
                "#[crud] `singular`: ",
            ),
            (
                quote!(service = S, plural = "country"),
                "CountriesResolver",
                "#[crud] `plural`: ",
            ),
        ] {
            let refusal = resolve_on(args, host).expect_err("two ops of one name");
            assert!(refusal.to_string().starts_with(site), "{refusal}");
        }
        let news = quote!(service = S, singular = "news", plural = "news");
        assert_eq!(
            resolve_on(news.clone(), "NewsResolver")
                .expect_err("two ops of one name")
                .to_string(),
            "#[crud] `plural`: `list` and `get` would both be named `news` — write two distinct \
             nouns, e.g. `singular = \"news_item\", plural = \"news\"`",
        );
        assert!(
            resolve_on(quote!(#news, ops = [list, create]), "NewsResolver").is_ok(),
            "`get` is left out",
        );
        assert!(
            resolve(&parse(news).expect("parses")).is_ok(),
            "a controller names no method by its nouns",
        );
    }

    #[test]
    fn a_noun_no_generated_op_reads_is_refused() {
        let plural = parse(quote!(service = S, plural = "countries")).expect("parses");
        assert!(plural.refuse_unread_nouns(|op| op == CrudOp::List).is_ok());
        assert_eq!(
            plural
                .refuse_unread_nouns(|op| op != CrudOp::List)
                .expect_err("no list reads it")
                .to_string(),
            "#[crud] `plural` is the noun of the `list` op, and nothing this block generates \
             reads it — drop `plural = …`",
        );
        let singular = parse(quote!(service = S, singular = "country")).expect("parses");
        assert!(
            singular
                .refuse_unread_nouns(|op| op == CrudOp::Delete)
                .is_ok()
        );
        assert_eq!(
            singular
                .refuse_unread_nouns(|op| op == CrudOp::List)
                .expect_err("the list alone reads no singular")
                .to_string(),
            "#[crud] `singular` is the noun of the `get`, `create`, `update` and `delete` ops, \
             and nothing this block generates reads it — drop `singular = …`",
        );
    }

    #[test]
    fn a_controllers_noun_is_the_one_its_block_writes_or_the_hosts() {
        let host: Ident = parse_quote!(CountriesController);
        for (written, noun) in [
            ("countries", "Countries"),
            ("news_item", "NewsItem"),
            ("covid_19", "Covid19"),
        ] {
            let cfg = parse(quote!(service = S, plural = #written)).expect("parses");
            assert_eq!(cfg.controller_noun(CrudOp::List, &host), noun);
            assert_eq!(cfg.controller_noun(CrudOp::Get, &host), "Country");
        }
    }
}
