//! `#[column_enum(type = "…")]` — an enum, stored by its labels.

use nest_rs_codegen::__private::{item_shape, parse_each, site, written_attr};
use nest_rs_codegen::{Grammar, Refusals, snake_case};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::{Fields, Item, ItemEnum, LitStr, Variant};

use crate::entity::{LONGEST_NAME, qualified, taken, unconditional, underived};

/// Every key `#[column_enum]` takes.
const COLUMN_ENUM: Grammar = Grammar::new("column_enum", &["type"]);

/// Every key `#[column]` takes on a variant.
const COLUMN: Grammar = Grammar::new("column", &["name"]);

pub(crate) fn column_enum(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let mut item = declared(syn::parse2(input)?)?;
    let mut refusals = Refusals::default();
    let named = named(args, &mut refusals);
    // `#[wire_enum]` derives what an enum here does.
    let derives = if written_attr(&item.attrs, "wire_enum").is_some() {
        quote!()
    } else {
        let derived = ["Clone", "Copy", "Debug", "PartialEq", "Eq"];
        underived("column_enum", &derived, &item.attrs, &mut refusals);
        quote! {
            #[derive(
                ::core::clone::Clone,
                ::core::marker::Copy,
                ::core::fmt::Debug,
                ::core::cmp::PartialEq,
                ::core::cmp::Eq,
            )]
        }
    };
    let labels = labels(&mut item, &mut refusals);
    refusals.finish()?;
    let sql = match named {
        Some(name) => quote!(Enum(#name, &[#(#labels),*])),
        None => quote!(Text),
    };

    let ident = &item.ident;
    let variants: Vec<_> = item.variants.iter().map(|variant| &variant.ident).collect();
    Ok(quote! {
        #derives
        #item

        impl ::nest_rs_database::__private::Scalar for #ident {
            const SQL: ::nest_rs_database::__private::SqlType =
                ::nest_rs_database::__private::SqlType::#sql;

            fn into_value(self) -> ::nest_rs_database::__private::Value {
                ::nest_rs_database::__private::Value::Label(
                    <Self as ::nest_rs_database::__private::Scalar>::SQL,
                    match self {
                        #(Self::#variants => #labels),*
                    },
                )
            }

            fn from_value(
                value: ::nest_rs_database::__private::Value,
            ) -> ::core::result::Result<Self, ::std::string::String> {
                let label =
                    <::std::string::String as ::nest_rs_database::__private::Scalar>::from_value(
                        value,
                    )?;
                match label.as_str() {
                    #(#labels => ::core::result::Result::Ok(Self::#variants),)*
                    _ => ::core::result::Result::Err(
                        ::nest_rs_database::__private::is_no::<Self>(),
                    ),
                }
            }
        }

        impl ::nest_rs_database::__private::Whole for #ident {}
        impl ::nest_rs_database::__private::Equal for #ident {}
        impl ::nest_rs_database::__private::Listed for #ident {}
        impl ::nest_rs_database::__private::Ordered for #ident {}

        impl ::nest_rs_database::__private::WireType for #ident {
            type Wire = Self;

            fn wire(self) -> Self {
                self
            }
        }
    })
}

/// The enum declared, or the refusal naming what was written.
fn declared(item: Item) -> syn::Result<ItemEnum> {
    let data = |variant: &Variant| !matches!(variant.fields, Fields::Unit);
    let shape = match &item {
        Item::Enum(item) if !item.generics.params.is_empty() => "a generic enum",
        Item::Enum(item) if item.variants.is_empty() => "an enum of no variant",
        Item::Enum(item) if item.variants.iter().any(data) => "an enum whose variants hold data",
        Item::Enum(item) => return Ok(item.clone()),
        other => item_shape(other).unwrap_or("not an enum"),
    };
    Err(syn::Error::new_spanned(
        &item,
        format!(
            "#[column_enum] applies to an enum of unit variants, and this is {shape} (e.g. \
             `#[column_enum] pub enum Status {{ Open, Closed }}`)"
        ),
    ))
}

/// The type of the database `type` names: a text's column where it names none.
fn named(args: TokenStream, refusals: &mut Refusals) -> Option<LitStr> {
    let mut named = None;
    refusals.handle(COLUMN_ENUM.parse2(args, |arg| {
        let written = arg.str_lit("billing.post_status")?;
        qualified(
            &written.value(),
            written.span(),
            ("column_enum", "type"),
            "a type's name",
        )?;
        named = Some(written);
        Ok(())
    }));
    named
}

/// The label of each variant of `item`, each `#[column]` taken off.
fn labels(item: &mut ItemEnum, refusals: &mut Refusals) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for place in 0..item.variants.len() {
        let variant = &mut item.variants[place];
        unconditional("column_enum", "a variant", &variant.attrs, refusals);
        let (label, at) = label(variant, refusals);
        if let Some(first) = labels.iter().position(|first| *first == label) {
            refusals.push(syn::Error::new(
                at,
                format!(
                    "`{}`'s variants `{}` and `{}` are both the label `{label}`",
                    item.ident.unraw(),
                    item.variants[first].ident.unraw(),
                    item.variants[place].ident.unraw(),
                ),
            ));
        }
        labels.push(label);
    }
    labels
}

/// What `variant` is stored as, and where it is written.
fn label(variant: &mut Variant, refusals: &mut Refusals) -> (String, Span) {
    let ident = &variant.ident;
    let mut label = (snake_case(&ident.unraw().to_string()), ident.span());
    for attr in taken(&mut variant.attrs, "column", refusals) {
        refusals.handle(attr.parse_args_with(|input: ParseStream<'_>| {
            parse_each(&COLUMN, input, &mut true, |arg| {
                let written = arg.str_lit("in-review")?;
                label = (written.value(), written.span());
                Ok(())
            })
        }));
    }
    if !(1..=LONGEST_NAME).contains(&label.0.len()) || label.0.contains('\0') {
        refusals.push(syn::Error::new(
            label.1,
            format!(
                "{}: a label is 1 to {LONGEST_NAME} bytes, none of them a NUL",
                site("column", Some("name"))
            ),
        ));
    }
    label
}
