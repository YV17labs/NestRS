//! `#[mail(subject = "…", text = "…")]` — what a mail is written with, checked
//! against the fields of the struct declaring it.

use nest_rs_codegen::__private::{
    cfg_attrs, invalid_mail_line, invalid_mail_name, invalid_mail_text, is_valid_mail_line,
    is_valid_mail_name, is_valid_mail_text, item_shape, mail_header_refusal, missing_argument,
    takes_value,
};
use nest_rs_codegen::{Grammar, Refusals};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::{Fields, Item, ItemStruct, LitStr, Token};

use crate::placeholder;

/// Every key `#[mail]` takes, in the order its unknown-key refusal lists them.
const MAIL: Grammar = Grammar::new(
    "mail",
    &[
        "subject",
        "text",
        "unsubscribe",
        "in_reply_to",
        "headers",
        "secrets",
    ],
);

const SUBJECT: &str = "Your post is published";
const TEXT: &str = "Hello {author}";

pub(crate) fn mail(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let args: MailArgs = syn::parse2(args)?;
    let item = declared(syn::parse2(input)?)?;
    let parts = args.checked(&item)?;

    let ItemStruct {
        ident,
        vis,
        generics,
        ..
    } = &item;
    let name = ident.unraw().to_string();
    let (impl_generics, type_generics, where_clause) = generics.split_for_impl();

    Ok(quote! {
        #item

        impl #impl_generics ::nest_rs_mail::Mail for #ident #type_generics #where_clause {
            const NAME: &'static str = #name;
        }

        impl #impl_generics #ident #type_generics #where_clause {
            #[doc = "This mail, written to `address`."]
            #vis fn to(
                &self,
                address: impl ::core::convert::TryInto<
                    ::nest_rs_mail::Mailbox,
                    Error: ::core::convert::Into<::nest_rs_mail::MailError>,
                >,
            ) -> ::core::result::Result<::nest_rs_mail::MailMessage, ::nest_rs_mail::MailError> {
                ::nest_rs_mail::__private::addressed(
                    <Self as ::nest_rs_mail::Mail>::NAME,
                    address,
                    #parts,
                )
            }
        }
    })
}

/// The struct a mail is declared by, or the refusal naming the shape written.
fn declared(item: Item) -> syn::Result<ItemStruct> {
    let shape = match item {
        Item::Struct(item) if !matches!(item.fields, Fields::Unnamed(_)) => return Ok(item),
        Item::Struct(_) => "a tuple struct",
        ref other => item_shape(other).unwrap_or("not a struct"),
    };
    Err(syn::Error::new_spanned(
        &item,
        format!(
            "#[mail] applies to a struct with named fields or a unit struct, and this is {shape} \
             — a mail is declared by its type, and each value its subject and its text write is \
             one of its fields (e.g. `#[mail(subject = \"{SUBJECT}\", text = \"{TEXT}\")] pub \
             struct PostPublishedMail {{ author: String }}`)"
        ),
    ))
}

struct MailArgs {
    subject: LitStr,
    text: LitStr,
    unsubscribe: Option<LitStr>,
    in_reply_to: Option<LitStr>,
    headers: Vec<(LitStr, LitStr)>,
    secrets: Vec<Ident>,
}

impl Parse for MailArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let (mut subject, mut text, mut unsubscribe, mut in_reply_to) = (None, None, None, None);
        let (mut headers, mut secrets) = (Vec::new(), Vec::new());
        MAIL.parse(input, |arg| {
            match arg.key() {
                "subject" => subject = Some(arg.str_lit(SUBJECT)?),
                "text" => text = Some(arg.str_lit(TEXT)?),
                "unsubscribe" => unsubscribe = Some(arg.str_lit("{leave}")?),
                "in_reply_to" => in_reply_to = Some(arg.str_lit("{question}")?),
                "headers" => headers = header_pairs(arg.input(), arg.ident().span())?,
                _ => secrets = secret_names(arg.input(), arg.ident().span())?,
            }
            Ok(())
        })?;
        let required = |key, example: &str| {
            syn::Error::new(
                input.span(),
                missing_argument("mail", key, &format!("{example:?}")),
            )
        };
        Ok(Self {
            subject: subject.ok_or_else(|| required("subject", SUBJECT))?,
            text: text.ok_or_else(|| required("text", TEXT))?,
            unsubscribe,
            in_reply_to,
            headers,
            secrets,
        })
    }
}

/// The headers inside `headers(…)`, each a name and what it says, at least one.
#[expect(
    clippy::map_err_ignore,
    reason = "the refusal names the grammar the decorator accepts; syn's own message would name a token"
)]
fn header_pairs(input: ParseStream, at: Span) -> syn::Result<Vec<(LitStr, LitStr)>> {
    let refusal = || {
        syn::Error::new(
            at,
            format!(
                "{} — write `headers(\"X-Entity-Ref-ID\" = \"{{order}}\")`",
                takes_value("mail", Some("headers"), "a list")
            ),
        )
    };
    if !input.peek(syn::token::Paren) {
        return Err(refusal());
    }
    let content;
    syn::parenthesized!(content in input);
    let pair = |input: ParseStream| {
        let name = input.parse()?;
        input.parse::<Token![=]>()?;
        Ok((name, input.parse()?))
    };
    let pairs = content
        .parse_terminated(pair, Token![,])
        .map_err(|_| refusal())?;
    if pairs.is_empty() {
        return Err(refusal());
    }
    Ok(pairs.into_iter().collect())
}

/// The fields inside `secrets(…)`, at least one.
#[expect(
    clippy::map_err_ignore,
    reason = "the refusal names the grammar the decorator accepts; syn's own message would name a token"
)]
fn secret_names(input: ParseStream, at: Span) -> syn::Result<Vec<Ident>> {
    let refusal = || {
        syn::Error::new(
            at,
            format!(
                "{} — write `secrets(token)`",
                takes_value("mail", Some("secrets"), "a list")
            ),
        )
    };
    if !input.peek(syn::token::Paren) {
        return Err(refusal());
    }
    let content;
    syn::parenthesized!(content in input);
    let names = Punctuated::<Ident, Token![,]>::parse_terminated_with(&content, Ident::parse_any)
        .map_err(|_| refusal())?;
    if names.is_empty() {
        return Err(refusal());
    }
    Ok(names.into_iter().collect())
}

/// One literal of a declaration: the key it is given to, and the fields it writes.
struct Written<'a> {
    key: &'static str,
    literal: &'a LitStr,
    fields: Vec<&'a Ident>,
}

/// The keys whose literal reveals what `secrets(…)` names.
const REVEALING: [&str; 2] = ["text", "unsubscribe"];

impl MailArgs {
    /// Each literal, `headers` giving one a header.
    fn literals(&self) -> Vec<(&'static str, &LitStr)> {
        let one = |key, literal| Option::map(literal, |literal| (key, literal));
        [("subject", &self.subject), ("text", &self.text)]
            .into_iter()
            .chain(one("unsubscribe", self.unsubscribe.as_ref()))
            .chain(one("in_reply_to", self.in_reply_to.as_ref()))
            .chain(self.headers.iter().map(|(_, value)| ("headers", value)))
            .collect()
    }

    /// The parts of the mail, its literals held to `item`'s fields and every refusal
    /// said at once.
    fn checked(&self, item: &ItemStruct) -> syn::Result<TokenStream> {
        let known = Known {
            mail: item.ident.unraw(),
            fields: item
                .fields
                .iter()
                .filter_map(|field| field.ident.as_ref())
                .collect(),
        };
        let mut refusals = Refusals::default();
        if !is_valid_mail_name(&known.mail.to_string()) {
            refusals.push(syn::Error::new(item.ident.span(), invalid_mail_name()));
        }
        let mut written = Vec::new();
        for (key, literal) in self.literals() {
            let fields = known.written(key, literal, &mut refusals);
            let words = placeholder::words(literal);
            if key == "text" && !is_valid_mail_text(&words) {
                refusals.push(syn::Error::new(literal.span(), invalid_mail_text()));
            }
            if !matches!(key, "text" | "in_reply_to") && !is_valid_mail_line(&words) {
                refusals.push(syn::Error::new(literal.span(), invalid_mail_line(key)));
            }
            if key == "unsubscribe" && fields.is_empty() {
                refusals.push(syn::Error::new(
                    literal.span(),
                    "#[mail] `unsubscribe` writes no field: a reader leaves by this URL alone, so \
                     it says who leaves which list (e.g. `unsubscribe = \"{leave}\"`)",
                ));
            }
            written.push(Written {
                key,
                literal,
                fields,
            });
        }
        self.check_headers(&mut refusals);
        let secrets = self.secrets(&known, &written, &mut refusals);
        refusals.finish()?;

        // Read under its type's own place, where one that is no file is refused.
        let mut files = Vec::new();
        for field in &item.fields {
            let Some(name) = &field.ident else { continue };
            if written.iter().any(|it| it.fields.contains(&name)) {
                continue;
            }
            let cfgs = cfg_attrs(&field.attrs);
            let at = Span::call_site().located_at(field.ty.span());
            let file = quote_spanned!(at=> ::nest_rs_mail::__private::carried(&self.#name));
            files.push(quote!(#(#cfgs)* #file));
        }
        let files = quote!(<[&[::nest_rs_mail::MailAttachment]]>::concat(&[#(#files),*]));
        let part = |key| {
            let part = written.iter().find(|it| it.key == key);
            part.map(|it| it.rendered(key, &secrets))
        };
        let optional = |key| match part(key) {
            Some(value) => quote!(::core::option::Option::Some(#value)),
            None => quote!(::core::option::Option::None),
        };
        let (subject, text) = (part("subject"), part("text"));
        let (unsubscribe, in_reply_to) = (optional("unsubscribe"), optional("in_reply_to"));
        let names = self.headers.iter().map(|(name, _)| name);
        let values = written
            .iter()
            .filter(|it| it.key == "headers")
            .map(|it| it.rendered("header", &secrets));
        Ok(quote! {
            ::nest_rs_mail::__private::MailParts {
                html: ::core::option::Option::None,
                subject: #subject,
                text: #text,
                unsubscribe: #unsubscribe,
                in_reply_to: #in_reply_to,
                headers: ::std::vec![#((#names, #values)),*],
                attachments: #files,
            }
        })
    }

    /// Refuse a header no mail adds, and one named twice.
    fn check_headers(&self, refusals: &mut Refusals) {
        for (at, (name, _)) in self.headers.iter().enumerate() {
            let said = name.value();
            if let Some(refusal) = mail_header_refusal(&said) {
                refusals.push(syn::Error::new(name.span(), refusal));
            }
            let mut before = self.headers[..at].iter();
            if before.any(|(known, _)| known.value().eq_ignore_ascii_case(&said)) {
                refusals.push(syn::Error::new(
                    name.span(),
                    format!("#[mail] `headers` names `{said}` twice"),
                ));
            }
        }
    }

    /// The fields `secrets(…)` names, each refused where it is none, stands twice, or is
    /// written where nothing is revealed.
    fn secrets<'a>(
        &self,
        known: &Known<'a>,
        written: &[Written<'a>],
        refusals: &mut Refusals,
    ) -> Vec<&'a Ident> {
        let mut secrets: Vec<&Ident> = Vec::new();
        for secret in &self.secrets {
            let Some(field) = known.field(&secret.unraw().to_string()) else {
                refusals.push(syn::Error::new(
                    secret.span(),
                    format!(
                        "#[mail] `secrets({secret})` names no field of `{}`: {}",
                        known.mail,
                        known.listed()
                    ),
                ));
                continue;
            };
            if secrets.contains(&field) {
                refusals.push(syn::Error::new(
                    secret.span(),
                    format!("#[mail] `secrets` names `{secret}` twice"),
                ));
                continue;
            }
            secrets.push(field);
            let (revealing, showing): (Vec<_>, Vec<_>) = written
                .iter()
                .filter(|it| it.fields.contains(&field))
                .partition(|it| REVEALING.contains(&it.key));
            for Written { key, literal, .. } in showing {
                refusals.push(syn::Error::new(
                    literal.span(),
                    format!(
                        "#[mail] `{key}` writes `{{{}}}`, a field `secrets(…)` names: a mailbox \
                         lists a subject and a server may log a header, so a secret is written \
                         in `text` or `unsubscribe` alone",
                        field.unraw()
                    ),
                ));
            }
            if revealing.is_empty() {
                refusals.push(syn::Error::new(
                    secret.span(),
                    format!(
                        "#[mail] `secrets({secret})` names a field neither `text` nor \
                         `unsubscribe` writes: name only the fields they reveal"
                    ),
                ));
            }
        }
        secrets
    }
}

/// The fields a mail may write.
struct Known<'a> {
    mail: Ident,
    fields: Vec<&'a Ident>,
}

impl<'a> Known<'a> {
    fn field(&self, name: &str) -> Option<&'a Ident> {
        self.fields
            .iter()
            .copied()
            .find(|field| field.unraw() == name)
    }

    fn listed(&self) -> String {
        if self.fields.is_empty() {
            return "it has none".to_owned();
        }
        let names: Vec<String> = self
            .fields
            .iter()
            .map(|field| format!("`{}`", field.unraw()))
            .collect();
        format!("its fields are {}", names.join(", "))
    }

    /// The fields `literal` writes; a name that is none is refused.
    fn written(&self, key: &str, literal: &LitStr, refusals: &mut Refusals) -> Vec<&'a Ident> {
        let mut fields = Vec::new();
        for name in placeholder::written(key, literal, |refusal| refusals.push(refusal)) {
            match self.field(&name) {
                Some(field) => fields.push(field),
                None => refusals.push(syn::Error::new(
                    literal.span(),
                    format!(
                        "#[mail] `{key}` writes `{{{name}}}`, which is no field of `{}`: {}",
                        self.mail,
                        self.listed()
                    ),
                )),
            }
        }
        fields
    }
}

impl Written<'_> {
    /// The part `name`, written off the struct's fields. An implicit capture resolves by
    /// its literal's span, so each field is bound under it, and a type no mail writes is
    /// refused there; the block keeps a field named `address` off the argument of that
    /// name.
    fn rendered(&self, name: &str, secrets: &[&Ident]) -> TokenStream {
        let literal = self.literal;
        let bound = self.fields.iter().map(|field| {
            let mut captured = (*field).clone();
            captured.set_span(literal.span());
            let at = Span::call_site().located_at(literal.span());
            let read = if secrets.contains(field) {
                quote_spanned!(at=> ::nest_rs_mail::__private::revealed(&self.#field))
            } else {
                quote_spanned!(at=> ::nest_rs_mail::__private::shown(&self.#field))
            };
            quote!(let #captured = #read;)
        });
        quote!({
            #(#bound)*
            ::nest_rs_mail::__private::written(#name, ::core::format_args!(#literal))?
        })
    }
}
