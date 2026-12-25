//! `#[mail(subject = "…", text = "…")]` — what a mail is written with, checked
//! against the fields of the struct declaring it.

use nest_rs_codegen::__private::{
    cfg_attrs, invalid_mail_line, invalid_mail_name, invalid_mail_text, is_valid_mail_line,
    is_valid_mail_name, is_valid_mail_text, item_shape, mail_header_refusal, missing_argument,
    takes_value,
};
use nest_rs_codegen::{Arg, Grammar, Refusals};
use proc_macro2::{Ident, Literal, Span, TokenStream};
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
    /// One a language, under its tag, the mail's own first, or one under none.
    subject: Vec<(String, LitStr)>,
    /// Where `html` stands, for the template beside the mail.
    html: Option<Span>,
    /// One a language too, or none.
    text: Vec<(String, LitStr)>,
    unsubscribe: Option<LitStr>,
    in_reply_to: Option<LitStr>,
    headers: Vec<(LitStr, LitStr)>,
    secrets: Vec<Ident>,
}

impl Parse for MailArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let (mut subject, mut html, mut text) = (Vec::new(), None, Vec::new());
        let (mut unsubscribe, mut in_reply_to) = (None, None);
        let (mut headers, mut secrets) = (Vec::new(), Vec::new());
        MAIL.parse(input, |arg| {
            match arg.key() {
                "subject" => subject = said(&arg, SUBJECT)?,
                "html" => html = Some(arg.ident().span()),
                "text" => text = said(&arg, TEXT)?,
                "unsubscribe" => unsubscribe = Some(arg.str_lit("{leave}")?),
                "in_reply_to" => in_reply_to = Some(arg.str_lit("{question}")?),
                "headers" => headers = pairs(&arg, "\"X-Entity-Ref-ID\" = \"{order}\"")?,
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
        if html.is_none() && text.is_empty() {
            return Err(syn::Error::new(
                input.span(),
                format!(
                    "#[mail] says nothing yet: `html`, for the template beside it, or \
                     `text = {TEXT:?}`"
                ),
            ));
        }
        if subject.is_empty() {
            return Err(required("subject", SUBJECT));
        }
        Ok(Self {
            subject,
            html,
            text,
            unsubscribe,
            in_reply_to,
            headers,
            secrets,
        })
    }
}

/// What `subject` or `text` says: one literal, whose language is not named, or one in each
/// `("en" = "…", "fr" = "…")` does, by its tag.
fn said(arg: &Arg<'_>, example: &str) -> syn::Result<Vec<(String, LitStr)>> {
    if !arg.input().peek(syn::token::Paren) {
        return Ok(vec![(String::new(), arg.str_lit(example)?)]);
    }
    let (mut said, mut refusals) = (Vec::new(), Refusals::default());
    for (language, literal) in pairs(arg, &format!("\"en\" = {example:?}"))? {
        let tag = language.value();
        let refusal = if !is_language(&tag) {
            format!("`{tag}` is no language: one is named by its tag, `fr` or `pt-BR` (RFC 5646)")
        } else if in_language(&said, &tag).is_some() {
            format!("#[mail] `{}` names `{tag}` twice", arg.key())
        } else {
            said.push((tag, literal));
            continue;
        };
        refusals.push(syn::Error::new(language.span(), refusal));
    }
    refusals.finish()?;
    Ok(said)
}

/// What `said` says in the language `tag`, which no case tells from another.
fn in_language<'a>(said: &'a [(String, LitStr)], tag: &str) -> Option<&'a LitStr> {
    let mut each = said.iter();
    let known = each.find(|(known, _)| known.eq_ignore_ascii_case(tag));
    known.map(|(_, literal)| literal)
}

/// The line naming each of `languages`, `subject("en" = "…", "fr" = "…")`.
pub(crate) fn named(languages: &[&str]) -> String {
    let each = languages.iter().map(|tag| format!("\"{tag}\" = \"…\""));
    format!("`subject({})`", each.collect::<Vec<_>>().join(", "))
}

/// Whether `tag` is written as RFC 5646 (2.1) writes one, whatever language it names.
pub(crate) fn is_language(tag: &str) -> bool {
    let is_subtag = |it: &str| {
        (1..=8).contains(&it.len()) && it.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    let first = tag.split('-').next().unwrap_or_default();
    let is_named = first.len() > 1 && first.bytes().all(|byte| byte.is_ascii_alphabetic());
    is_named && tag.split('-').all(is_subtag)
}

/// What stands inside a key's `(…)`, each a name and what it says, at least one.
#[expect(
    clippy::map_err_ignore,
    reason = "the refusal names the grammar the decorator accepts; syn's own message would name a token"
)]
fn pairs(arg: &Arg<'_>, example: &str) -> syn::Result<Vec<(LitStr, LitStr)>> {
    let (key, input) = (arg.key(), arg.input());
    let refusal = || {
        let takes = takes_value("mail", Some(key), "a list");
        syn::Error::new(
            arg.ident().span(),
            format!("{takes} — write `{key}({example})`"),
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
    /// Each literal, `headers` giving one a header, `subject` and `text` one a language, in
    /// one order.
    fn literals(&self) -> Vec<(&'static str, &LitStr)> {
        let one = |key, literal| Option::map(literal, |literal| (key, literal));
        let subject = self.subject.iter().map(|(_, literal)| ("subject", literal));
        let text = self
            .subject
            .iter()
            .filter_map(|(tag, _)| in_language(&self.text, tag));
        subject
            .chain(text.map(|literal| ("text", literal)))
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
        let in_each = written.iter().filter(|it| it.key == "text").count();
        if let Some((_, first)) = self.text.first()
            && [in_each, self.text.len()] != [self.subject.len(); 2]
        {
            let mut said = "#[mail] `text` is written in each language `subject` is, and in no \
                            other"
                .to_owned();
            if self.subject[0].0.is_empty() {
                let languages: Vec<&str> = self.text.iter().map(|(tag, _)| tag.as_str()).collect();
                said += &format!(": {}", named(&languages));
            }
            refusals.push(syn::Error::new(first.span(), said));
        }
        // The field saying which language its reader reads, one or several being written.
        let languages: Vec<&str> = self.subject.iter().map(|(tag, _)| tag.as_str()).collect();
        let is_translated = languages.len() > 1;
        let is_named = languages.iter().any(|tag| !tag.is_empty());
        let reader = known.field("language").filter(|_| is_named);
        if is_translated && reader.is_none() {
            refusals.push(syn::Error::new(
                self.subject[0].1.span(),
                format!(
                    "#[mail] `subject` is written in `{}`, and no field says which its reader \
                     reads: `language: String`",
                    languages.join("`, `")
                ),
            ));
        }
        let html = self.html.and_then(|key| {
            let (read, fields) = (self.read(&known), known.said());
            let html = template::html(&known.mail, key, &languages, &read, &fields);
            refusals.handle(html)
        });
        let mut shown: Vec<&Ident> = match &html {
            Some(html) => {
                let read = html.read.iter().filter_map(|name| known.field(name));
                read.collect()
            }
            // Refused already, so nothing is said of what it would have read.
            None if self.html.is_some() => known.fields.clone(),
            None => Vec::new(),
        };
        shown.extend(reader);
        let secrets = self.secrets(&known, &written, &shown, &mut refusals);
        refusals.finish()?;

        // Read under its type's own place, where one that is no file is refused.
        let mut files = Vec::new();
        for field in &item.fields {
            let Some(name) = &field.ident else { continue };
            // Among the mail's words already, or its images.
            let images = html.iter().flat_map(|html| &html.images);
            if written.iter().any(|it| it.fields.contains(&name))
                || images.into_iter().any(|image| name.unraw() == image)
            {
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
            let part = written.iter().filter(|it| it.key == key);
            in_its_language(part.map(|it| it.rendered(key, &secrets)))
        };
        let optional = |key| match part(key) {
            Some(value) => quote!(::core::option::Option::Some(#value)),
            None => quote!(::core::option::Option::None),
        };
        let subject = part("subject");
        let text = part("text").unwrap_or_else(|| quote!(::std::string::String::new()));
        let (unsubscribe, in_reply_to) = (optional("unsubscribe"), optional("in_reply_to"));
        let html = match html.and_then(|html| in_its_language(html.code)) {
            Some(html) => quote!(::core::option::Option::Some(#html)),
            None => quote!(::core::option::Option::None),
        };
        let language = reader.filter(|_| is_translated).map(|name| {
            let at = Span::call_site().located_at(name.span());
            quote_spanned!(at=>
                let language = ::nest_rs_mail::__private::language(&mail.#name, &[#(#languages),*]);
            )
        });
        let names = self.headers.iter().map(|(name, _)| name);
        let values = written
            .iter()
            .filter(|it| it.key == "headers")
            .map(|it| it.rendered("header", &secrets));
        Ok(quote!(
            #language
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
                field: None,
            }
        });
        let fields = known.fields.iter().map(|field| {
            let name = field.unraw();
            let is_secret = self.secrets.iter().any(|secret| secret.unraw() == name);
            let name = name.to_string();
            template::Known {
                names: vec![name.clone()],
                read: match is_secret {
                    true => quote!(::nest_rs_mail::__private::revealed(&mail.#field)),
                    false => quote!(&mail.#field),
                },
                field: Some(name),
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

/// Of `said`, one a language, what is said in the reader's, the first in any other.
fn in_its_language(said: impl IntoIterator<Item = TokenStream>) -> Option<TokenStream> {
    let mut said: Vec<TokenStream> = said.into_iter().collect();
    let others = said.split_off(said.len().min(1));
    let own = said.pop()?;
    if others.is_empty() {
        return Some(own);
    }
    let at = (1..).map(Literal::usize_unsuffixed);
    Some(quote!(match language { #(#at => #others,)* _ => #own }))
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
