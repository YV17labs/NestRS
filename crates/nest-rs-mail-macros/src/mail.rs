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

use crate::{placeholder, template};

/// Every key `#[mail]` takes, in the order its unknown-key refusal lists them.
const MAIL: Grammar = Grammar::new(
    "mail",
    &[
        "subject",
        "html",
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
    // The mail stands whatever is refused, so that nothing using it is refused beside.
    let parts = args.checked(&item).unwrap_or_else(|refusal| {
        let refusal = refusal.to_compile_error();
        quote!(#refusal ::core::unreachable!())
    });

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
                // Apart from `to`, which is compiled once an address type.
                fn parts #impl_generics (
                    mail: &#ident #type_generics,
                ) -> ::core::result::Result<
                    ::nest_rs_mail::__private::MailParts,
                    ::nest_rs_mail::MailError,
                > #where_clause {
                    #parts
                }
                ::nest_rs_mail::__private::addressed(
                    <Self as ::nest_rs_mail::Mail>::NAME,
                    address,
                    parts(self)?,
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
    /// Where `html` stands, for the template beside the mail.
    html: Option<Span>,
    text: Option<LitStr>,
    unsubscribe: Option<LitStr>,
    in_reply_to: Option<LitStr>,
    headers: Vec<(LitStr, LitStr)>,
    secrets: Vec<Ident>,
}

impl Parse for MailArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let (mut subject, mut html, mut text) = (None, None, None);
        let (mut unsubscribe, mut in_reply_to) = (None, None);
        let (mut headers, mut secrets) = (Vec::new(), Vec::new());
        MAIL.parse(input, |arg| {
            match arg.key() {
                "subject" => subject = Some(arg.str_lit(SUBJECT)?),
                "html" => html = Some(arg.ident().span()),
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
        if html.is_none() && text.is_none() {
            return Err(syn::Error::new(
                input.span(),
                format!(
                    "#[mail] says nothing yet: `html`, for the template beside it, or \
                     `text = {TEXT:?}`"
                ),
            ));
        }
        Ok(Self {
            subject: subject.ok_or_else(|| required("subject", SUBJECT))?,
            html,
            text,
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
        std::iter::once(("subject", &self.subject))
            .chain(one("text", self.text.as_ref()))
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
            for name in placeholder::doubled(literal) {
                if known.field(&name).is_some() {
                    refusals.push(syn::Error::new(
                        literal.span(),
                        format!(
                            "#[mail] `{key}` writes `{{{{ {name} }}}}` as these words: a field is \
                             written `{{{name}}}` here"
                        ),
                    ));
                }
            }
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
        let html = self.html.and_then(|key| {
            let html = template::html(&known.mail, key, self.read(&known), known.said());
            refusals.handle(html)
        });
        let shown: Vec<&Ident> = match &html {
            Some(html) => {
                let read = html.read.iter().filter_map(|name| known.field(name));
                read.collect()
            }
            // Refused already, so nothing is said of what it would have read.
            None if self.html.is_some() => known.fields.clone(),
            None => Vec::new(),
        };
        let secrets = self.secrets(&known, &written, &shown, &mut refusals);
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
            let file = match shown.contains(&name) {
                true => {
                    quote_spanned!(at=> ::nest_rs_mail::__private::ReadField(&mail.#name).carried())
                }
                false => quote_spanned!(at=> ::nest_rs_mail::__private::carried(&mail.#name)),
            };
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
        let subject = part("subject");
        let text = part("text").unwrap_or_else(|| quote!(::std::string::String::new()));
        let (unsubscribe, in_reply_to) = (optional("unsubscribe"), optional("in_reply_to"));
        let html = match html {
            Some(template::Html { code, .. }) => quote!(::core::option::Option::Some(#code)),
            None => quote!(::core::option::Option::None),
        };
        let names = self.headers.iter().map(|(name, _)| name);
        let values = written
            .iter()
            .filter(|it| it.key == "headers")
            .map(|it| it.rendered("header", &secrets));
        Ok(quote!(
            let subject = #subject;
            let unsubscribe: ::core::option::Option<::std::string::String> = #unsubscribe;
            ::core::result::Result::Ok(::nest_rs_mail::__private::MailParts {
                html: #html,
                subject,
                text: #text,
                unsubscribe,
                in_reply_to: #in_reply_to,
                headers: ::std::vec![#((#names, #values)),*],
                attachments: #files,
            })
        ))
    }

    /// What a template reads: what the mail says of itself, for its layout, then each
    /// field, a secret as what it holds.
    fn read(&self, known: &Known<'_>) -> Vec<template::Known> {
        let own = ["subject", "unsubscribe"].map(|name| {
            let read = Ident::new(name, Span::call_site());
            template::Known {
                names: vec![name.to_owned()],
                read: quote!(&#read),
                is_field: false,
            }
        });
        let fields = known.fields.iter().map(|field| {
            let name = field.unraw();
            let is_secret = self.secrets.iter().any(|secret| secret.unraw() == name);
            template::Known {
                names: vec![name.to_string()],
                read: match is_secret {
                    true => quote!(::nest_rs_mail::__private::revealed(&mail.#field)),
                    false => quote!(&mail.#field),
                },
                is_field: true,
            }
        });
        own.into_iter().chain(fields).collect()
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
        shown: &[&'a Ident],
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
                         in `html`, `text` or `unsubscribe` alone",
                        field.unraw()
                    ),
                ));
            }
            if revealing.is_empty() && !shown.contains(&field) {
                refusals.push(syn::Error::new(
                    secret.span(),
                    format!(
                        "#[mail] `secrets({secret})` names a field neither `html`, `text` nor \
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

    /// The mail and its fields, as a template's refusal says them.
    fn said(&self) -> String {
        format!("`{}`: {}", self.mail, self.listed())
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
                quote_spanned!(at=> ::nest_rs_mail::__private::revealed(&mail.#field))
            } else {
                quote_spanned!(at=> ::nest_rs_mail::__private::shown(&mail.#field))
            };
            quote!(let #captured = #read;)
        });
        quote!({
            #(#bound)*
            ::nest_rs_mail::__private::written(#name, ::core::format_args!(#literal))?
        })
    }
}
