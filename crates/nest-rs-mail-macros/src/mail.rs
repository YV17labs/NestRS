//! `#[mail(subject = "…", text = "…")]` — what a mail is written with, checked
//! against the fields of the struct declaring it.

use nest_rs_codegen::__private::{
    cfg_attrs, invalid_mail_line, invalid_mail_name, invalid_mail_text, is_valid_mail_line,
    is_valid_mail_name, is_valid_mail_text, item_shape, mail_header_refusal, missing_argument,
    takes_value, ungrouped_expr,
};
use nest_rs_codegen::{Arg, Grammar, Refusals};
use proc_macro2::{Ident, Literal, Span, TokenStream, TokenTree};
use quote::{ToTokens, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::{Expr, ExprLit, ExprMacro, Fields, Item, ItemStruct, Lit, LitStr, Token};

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
    subject: Said,
    /// Where `html` stands, for the template beside the mail.
    html: Option<Span>,
    text: Option<Said>,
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
                "subject" => subject = Some(Said::of(&arg, SUBJECT)?),
                "html" => html = Some(arg.ident().span()),
                "text" => text = Some(Said::of(&arg, TEXT)?),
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

/// What `subject` or `text` says.
enum Said {
    /// Words over the mail's fields, in one language.
    Words(LitStr),
    /// A sentence of the crate's `locales/`, in each of its languages.
    Sentence(Box<Sentence>),
}

impl Said {
    fn of(arg: &Arg<'_>, example: &str) -> syn::Result<Self> {
        let value = arg.expr()?;
        match ungrouped_expr(&value) {
            Expr::Lit(ExprLit {
                lit: Lit::Str(words),
                ..
            }) => Ok(Self::Words(words.clone())),
            Expr::Macro(call) if last_segment(call) == "t" => {
                Ok(Self::Sentence(Box::new(Sentence::of(call)?)))
            }
            other => {
                let key = arg.key();
                Err(syn::Error::new_spanned(
                    other,
                    takes_value(
                        "mail",
                        Some(key),
                        &format!(
                            "words, or a sentence of `locales/`, e.g. `{key} = {example:?}` or \
                             `{key} = t!(\"mails.welcome\")`"
                        ),
                    ),
                ))
            }
        }
    }

    const fn is_sentence(&self) -> bool {
        matches!(self, Self::Sentence(_))
    }

    fn span(&self) -> Span {
        match self {
            Self::Words(words) => words.span(),
            Self::Sentence(sentence) => sentence.call.span(),
        }
    }
}

fn last_segment(call: &ExprMacro) -> String {
    let name = call.mac.path.segments.last();
    name.map(|name| name.ident.to_string()).unwrap_or_default()
}

/// A `t!` over the mail's fields.
struct Sentence {
    call: ExprMacro,
    /// Absent where `t!` refuses the call.
    key: Option<LitStr>,
    values: Vec<Expr>,
}

impl Sentence {
    fn of(call: &ExprMacro) -> syn::Result<Self> {
        let given = Punctuated::<Expr, Token![,]>::parse_terminated;
        let mut sentence = Self {
            call: call.clone(),
            key: None,
            values: Vec::new(),
        };
        for value in call.mac.parse_body_with(given).unwrap_or_default() {
            match value {
                Expr::Assign(value) if value.left.to_token_stream().to_string() == "locale" => {
                    return Err(syn::Error::new_spanned(
                        value,
                        "#[mail] a sentence of a mail names no `locale`: the field `locale` says \
                         which language its reader reads",
                    ));
                }
                Expr::Assign(value) => sentence.values.push(*value.right),
                Expr::Lit(ExprLit {
                    lit: Lit::Str(key), ..
                }) if sentence.key.is_none() => sentence.key = Some(key),
                value => sentence.values.push(value),
            }
        }
        Ok(sentence)
    }

    /// Whether a value names `field`, as a variable and not as what another holds.
    fn reads(&self, field: &Ident) -> bool {
        self.values
            .iter()
            .any(|value| names(value.to_token_stream(), field))
    }
}

fn names(value: TokenStream, field: &Ident) -> bool {
    let mut is_held = false;
    value.into_iter().any(|tree| {
        let found = match &tree {
            TokenTree::Ident(name) => !is_held && name.unraw() == field.unraw(),
            TokenTree::Group(group) => names(group.stream(), field),
            _ => false,
        };
        is_held = matches!(&tree, TokenTree::Punct(dot) if dot.as_char() == '.');
        found
    })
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

/// One part a declaration writes: the key it is given to, and the fields it reads.
struct Written<'a> {
    key: &'static str,
    words: Words<'a>,
    fields: Vec<&'a Ident>,
}

#[derive(Clone, Copy)]
enum Words<'a> {
    Literal(&'a LitStr),
    Sentence(&'a Sentence),
}

impl Words<'_> {
    fn span(self) -> Span {
        match self {
            Self::Literal(literal) => literal.span(),
            Self::Sentence(sentence) => sentence.call.span(),
        }
    }
}

/// The keys whose literal reveals what `secrets(…)` names.
const REVEALING: [&str; 2] = ["text", "unsubscribe"];

impl MailArgs {
    /// What `subject` and `text` say, by key.
    fn said(&self) -> impl Iterator<Item = (&'static str, &Said)> {
        let text = self.text.as_ref().map(|text| ("text", text));
        std::iter::once(("subject", &self.subject)).chain(text)
    }

    /// Each literal, `headers` giving one a header, in one order.
    fn literals(&self) -> Vec<(&'static str, &LitStr)> {
        let one = |key, literal| Option::map(literal, |literal| (key, literal));
        let said = self.said().filter_map(|(key, said)| match said {
            Said::Words(words) => Some((key, words)),
            Said::Sentence(_) => None,
        });
        said.chain(one("unsubscribe", self.unsubscribe.as_ref()))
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
                words: Words::Literal(literal),
                fields,
            });
        }
        for (key, said) in self.said() {
            if let Said::Sentence(sentence) = said {
                let fields = known.fields.iter().copied();
                written.push(Written {
                    key,
                    words: Words::Sentence(sentence),
                    fields: fields.filter(|field| sentence.reads(field)).collect(),
                });
            }
        }
        self.check_headers(&mut refusals);
        let is_translated = self.subject.is_sentence();
        if let Some(text) = &self.text
            && text.is_sentence() != is_translated
        {
            let (one, several) = match is_translated {
                true => ("text", "subject"),
                false => ("subject", "text"),
            };
            refusals.push(syn::Error::new(
                text.span(),
                format!(
                    "#[mail] `{one}` is written in one language and `{several}` in each of \
                     `locales/`: both are words, or both a `t!(…)`"
                ),
            ));
        }
        let reader = known.field("locale").filter(|_| is_translated);
        if is_translated && reader.is_none() {
            refusals.push(syn::Error::new(
                self.subject.span(),
                "#[mail] `subject` is said in each language of `locales/`, and no field says which \
                 its reader reads: `locale: Locale`, or `locale: Option<Locale>` where it may be \
                 the app's default",
            ));
        }
        let html = self.html.and_then(|key| {
            let (read, fields) = (self.read(&known), known.said());
            let html = template::html(&known.mail, key, is_translated, &read, &fields);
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
        let pages = self.pages(html.as_ref());
        let html = match html.and_then(in_its_language) {
            Some(html) => quote!(::core::option::Option::Some(#html)),
            None => quote!(::core::option::Option::None),
        };
        let names = self.headers.iter().map(|(name, _)| name);
        let values = written
            .iter()
            .filter(|it| it.key == "headers")
            .map(|it| it.rendered("header", &secrets));
        let parts = quote!(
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
        );
        let Some(reader) = reader else {
            return Ok(parts);
        };
        let at = Span::call_site().located_at(reader.span());
        Ok(quote_spanned!(at=>
            #pages
            ::nest_rs_mail::__private::read_in(&mail.#reader, || { #parts })
        ))
    }

    /// What holds a subject said in several languages to the mail's pages, `t!` saying the
    /// rest it refuses.
    fn pages(&self, html: Option<&template::Html>) -> Option<TokenStream> {
        let Said::Sentence(sentence) = &self.subject else {
            return None;
        };
        let subject = sentence.key.as_ref()?;
        let pages = html.zip(self.html).map(|(html, key)| {
            let stem = LitStr::new(&html.stem, key);
            let languages = html.pages.iter().map(|(language, _)| language);
            quote!(, #stem #(, #languages)*)
        });
        Some(quote!(::nest_rs_i18n::__private::pages!(#subject #pages);))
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
            for Written { key, words, .. } in showing {
                refusals.push(syn::Error::new(
                    words.span(),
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

/// The page in the reader's language, of one a language.
fn in_its_language(html: template::Html) -> Option<TokenStream> {
    let (languages, mut pages): (Vec<_>, Vec<_>) = html.pages.into_iter().unzip();
    let last = pages.pop()?;
    if pages.is_empty() {
        return Some(last);
    }
    let at = (0..).map(Literal::usize_unsuffixed);
    Some(
        quote!(match ::nest_rs_mail::__private::page_in(&[#(#languages),*]) {
            #(#at => #pages,)*
            _ => #last,
        }),
    )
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
        let span = match self.words {
            Words::Literal(literal) => literal.span(),
            // As the values reading them, which stand in the call.
            Words::Sentence(_) => Span::call_site(),
        };
        let at = Span::call_site().located_at(self.words.span());
        let bound = self.fields.iter().map(|field| {
            let mut captured = (*field).clone();
            captured.set_span(span);
            let read = match self.words {
                _ if secrets.contains(field) => {
                    quote_spanned!(at=> ::nest_rs_mail::__private::revealed(&mail.#field))
                }
                Words::Literal(_) => {
                    quote_spanned!(at=> ::nest_rs_mail::__private::shown(&mail.#field))
                }
                // `t!` writes what it is given, or counts by it.
                Words::Sentence(_) => quote_spanned!(at=> &mail.#field),
            };
            quote!(let #captured = #read;)
        });
        let written = match self.words {
            Words::Literal(literal) => quote!(::core::format_args!(#literal)),
            Words::Sentence(Sentence { call, .. }) => quote!(::core::format_args!("{}", #call)),
        };
        quote!({
            #(#bound)*
            ::nest_rs_mail::__private::written(#name, #written)?
        })
    }
}
