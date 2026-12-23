//! `#[mail(subject = "…", text = "…", secrets(…))]` — what a mail is written
//! with, checked against the fields of the struct declaring it.

use nest_rs_codegen::__private::{
    invalid_mail_name, invalid_mail_subject, invalid_mail_text, is_valid_mail_name,
    is_valid_mail_subject, is_valid_mail_text, item_shape, missing_argument, takes_value,
};
use nest_rs_codegen::{Grammar, Refusals};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Fields, Item, ItemStruct, LitStr, Token};

use crate::placeholder;

/// Every key `#[mail]` takes, in the order its unknown-key refusal lists them.
const MAIL: Grammar = Grammar::new("mail", &["subject", "text", "secrets"]);

const SUBJECT: &str = "Your post is published";
const TEXT: &str = "Hello {author}";

pub(crate) fn mail(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let args: MailArgs = syn::parse2(args)?;
    let item = declared(syn::parse2(input)?)?;
    let Written { subject, text } = args.checked(&item)?;

    let ItemStruct {
        ident,
        vis,
        generics,
        ..
    } = &item;
    let name = ident.unraw().to_string();
    let (impl_generics, type_generics, where_clause) = generics.split_for_impl();
    let addressed = quote! {
        ::nest_rs_mail::__private::addressed(
            <Self as ::nest_rs_mail::Mail>::NAME,
            address,
            #subject,
            #text,
        )
    };
    let (message, answer) = if args.secrets.is_empty() {
        (quote!(::nest_rs_mail::MailMessage), addressed)
    } else {
        (
            quote!(::nest_rs_mail::MailSecretMessage),
            quote!(#addressed.map(::nest_rs_mail::MailSecretMessage::from)),
        )
    };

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
            ) -> ::core::result::Result<#message, ::nest_rs_mail::MailError> {
                #answer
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
    secrets: Vec<Ident>,
}

/// The two parts of a mail, each an expression writing it.
struct Written {
    subject: TokenStream,
    text: TokenStream,
}

impl Parse for MailArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let (mut subject, mut text, mut secrets) = (None, None, Vec::new());
        MAIL.parse(input, |arg| {
            match arg.key() {
                "subject" => subject = Some(arg.str_lit(SUBJECT)?),
                "text" => text = Some(arg.str_lit(TEXT)?),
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
            secrets,
        })
    }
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

impl MailArgs {
    /// The two literals held to `item`'s fields, every refusal at once.
    fn checked(&self, item: &ItemStruct) -> syn::Result<Written> {
        let fields: Vec<&Ident> = item
            .fields
            .iter()
            .filter_map(|field| field.ident.as_ref())
            .collect();
        let known = Known {
            mail: item.ident.unraw(),
            fields,
        };
        let mut refusals = Refusals::default();
        if !is_valid_mail_name(&known.mail.to_string()) {
            refusals.push(syn::Error::new(item.ident.span(), invalid_mail_name()));
        }
        let subject = known.written("subject", &self.subject, &mut refusals);
        if !is_valid_mail_subject(&placeholder::words(&self.subject)) {
            refusals.push(syn::Error::new(self.subject.span(), invalid_mail_subject()));
        }
        let text = known.written("text", &self.text, &mut refusals);
        if !is_valid_mail_text(&placeholder::words(&self.text)) {
            refusals.push(syn::Error::new(self.text.span(), invalid_mail_text()));
        }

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
            if !text.contains(&field) {
                refusals.push(syn::Error::new(
                    secret.span(),
                    format!(
                        "#[mail] `secrets({secret})` names a field `text` does not write: name \
                         only the fields the text reveals"
                    ),
                ));
            }
            secrets.push(field);
        }
        for field in subject.iter().filter(|field| secrets.contains(field)) {
            refusals.push(syn::Error::new(
                self.subject.span(),
                format!(
                    "#[mail] `subject` writes `{{{}}}`, a field `secrets(…)` names: a mailbox \
                     lists a subject and a notification shows it, so a secret is written in \
                     `text` alone",
                    field.unraw()
                ),
            ));
        }
        refusals.finish()?;
        Ok(Written {
            subject: rendered("subject", &self.subject, &subject, &secrets),
            text: rendered("text", &self.text, &text, &secrets),
        })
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

/// One part, written off the struct's fields. An implicit capture resolves by
/// its literal's span, so each field is bound under it, and a type no mail
/// writes is refused there; the block keeps a field named `address` off the
/// argument of that name.
fn rendered(key: &str, literal: &LitStr, fields: &[&Ident], secrets: &[&Ident]) -> TokenStream {
    let bound = fields.iter().map(|field| {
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
        ::nest_rs_mail::__private::written(#key, ::core::format_args!(#literal))?
    })
}
