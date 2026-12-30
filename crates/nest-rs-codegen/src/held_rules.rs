//! The `Validate` a decorator writes on a struct: `validator`'s derive runs the rule of each
//! field, and this the rules of what each one holds.

use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::{ToTokens, quote, quote_spanned};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Attribute, Expr, ExprLit, Field, ItemStruct, Lit, Meta, Token};

use crate::args::site;
use crate::attrs::cfg_attrs;
use crate::inject::names_a_parameter;
use crate::refusals::Refusals;
use crate::ty::type_label;

/// The impl of `Validate` for `item`, a struct of named fields, or each word of `validator`'s that
/// `decorator` leaves no meaning: `root` names the module holding `nest-rs-core`'s `rules`, and
/// `item`'s derive is given its `NoContext` as `context`.
///
/// A field whose type names a parameter of `item` is asked with no last choice, so one nothing says
/// is `Validate` does not compile, where the probe would take it for a type with no rule.
pub fn held_rules(
    decorator: &str,
    root: &TokenStream,
    item: &ItemStruct,
) -> syn::Result<TokenStream> {
    let mut refusals = Refusals::default();
    let decorated = site(decorator, None);
    for rule in rules(&item.attrs) {
        if rule.path().is_ident("nest_all_fields") {
            let why = format!(
                "{decorated}: the rules of what each field holds run already: take \
                 `nest_all_fields` off"
            );
            refusals.push(syn::Error::new_spanned(&rule, why));
        }
        refuse_context(&rule, &decorated, &mut refusals);
    }
    let params = item.generics.type_params();
    let params: HashSet<String> = params.map(|param| param.ident.to_string()).collect();
    let mut held = Vec::new();
    for field in &item.fields {
        let rules = rules(&field.attrs);
        for rule in &rules {
            if rule.path().is_ident("nested") {
                let why = format!(
                    "{decorated}: the rules of `{}` run already: take `nested` off",
                    type_label(&field.ty)
                );
                refusals.push(syn::Error::new_spanned(rule, why));
            }
            refuse_context(rule, &decorated, &mut refusals);
        }
        if !rules.iter().any(skips) {
            held.push(beneath(root, field, &params));
        }
    }
    refusals.finish()?;

    let name = &item.ident;
    let (impl_generics, ty_generics, where_clause) = item.generics.split_for_impl();
    Ok(quote! {
        const _: () = {
            use #root::{HeldRun as _, NothingHeld as _};

            impl #impl_generics #root::validator::Validate for #name #ty_generics #where_clause {
                fn validate(&self) -> ::core::result::Result<(), #root::validator::ValidationErrors> {
                    let ruled = <Self as #root::validator::ValidateArgs<'_>>::validate_with_args(
                        self,
                        &#root::NoContext,
                    );
                    let mut errors = ruled.err().unwrap_or_default();
                    #(#held)*
                    if errors.is_empty() {
                        ::core::result::Result::Ok(())
                    } else {
                        ::core::result::Result::Err(errors)
                    }
                }
            }
        };
    })
}

/// What runs the rules of what `field` holds.
fn beneath(root: &TokenStream, field: &Field, params: &HashSet<String>) -> TokenStream {
    let (Some(ident), ty) = (&field.ident, &field.ty) else {
        return TokenStream::new();
    };
    let cfgs = cfg_attrs(&field.attrs);
    // As `validator` files the field's own.
    let key = ident.to_string();
    let run = if names_a_parameter(ty.to_token_stream(), params) {
        quote_spanned!(ty.span()=> <#ty as #root::Rules<_>>::check(&self.#ident))
    } else {
        quote!((&#root::HeldRules(&self.#ident)).run())
    };
    quote! {
        #(#cfgs)*
        #root::beneath(&mut errors, #key, || #run);
    }
}

/// Every rule the `#[validate(…)]` among `attrs` say. What `validator` alone can refuse is left
/// to it.
fn rules(attrs: &[Attribute]) -> Vec<Meta> {
    let said = attrs.iter().filter(|attr| attr.path().is_ident("validate"));
    let said = said.filter_map(|attr| {
        attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .ok()
    });
    said.flatten().collect()
}

/// Whether `rule` is `skip`, as `validator` reads it.
fn skips(rule: &Meta) -> bool {
    match rule {
        Meta::Path(word) => word.is_ident("skip"),
        Meta::NameValue(said) => {
            let set = matches!(
                &said.value,
                Expr::Lit(ExprLit { lit: Lit::Bool(set), .. }) if set.value
            );
            said.path.is_ident("skip") && set
        }
        Meta::List(_) => false,
    }
}

/// Refuse a context `rule` declares, or asks for.
fn refuse_context(rule: &Meta, decorated: &str, refusals: &mut Refusals) {
    let word = rule.path();
    if let Meta::List(list) = rule
        && (word.is_ident("custom") || word.is_ident("schema"))
        && let Ok(keys) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
    {
        for key in keys.iter().filter(|key| key.path().is_ident("use_context")) {
            refuse_context(key, decorated, refusals);
        }
    }
    if ["context", "mutable", "use_context"]
        .iter()
        .any(|key| word.is_ident(key))
    {
        let why = format!(
            "{decorated}: nothing has a context to give a rule, and none of its rules would run: \
             write the rule as a function of the field alone, and judge the rest in a service"
        );
        refusals.push(syn::Error::new_spanned(rule, why));
    }
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    fn written(item: &ItemStruct) -> String {
        let written = held_rules("input", &quote!(::nest_rs_core::__private), item);
        written.expect("nothing to refuse").to_string()
    }

    #[test]
    fn each_field_is_asked_but_one_that_skips_its_rules() {
        let written = written(&parse_quote! {
            struct OrderDto {
                #[validate(length(max = 3), skip = false)]
                lines: Vec<Line>,
                #[validate(skip)]
                draft: Option<Address>,
                #[cfg(windows)]
                r#type: String,
            }
        });
        assert!(written.contains("HeldRules (& self . lines)"), "{written}");
        assert!(!written.contains("draft"), "{written}");
        assert!(
            written.contains("# [cfg (windows)] :: nest_rs_core :: __private :: beneath (& mut errors , \"r#type\""),
            "{written}"
        );
    }

    #[test]
    fn a_field_naming_a_parameter_has_no_last_choice() {
        let written = written(&parse_quote! {
            struct Page<T: Validate> { items: Vec<T>, total: u64 }
        });
        assert!(
            written
                .contains("< Vec < T > as :: nest_rs_core :: __private :: Rules < _ >> :: check"),
            "{written}"
        );
        assert!(written.contains("HeldRules (& self . total)"), "{written}");
    }

    #[test]
    fn every_word_left_no_meaning_is_refused_at_once() {
        let item = parse_quote! {
            #[validate(nest_all_fields, context = Limits, schema(function = "s", use_context))]
            struct OrderDto {
                #[validate(nested)]
                shipping: Option<Address>,
                #[validate(custom(function = "c", use_context = true))]
                note: String,
            }
        };
        let refused = held_rules("config", &quote!(root), &item).expect_err("refused");
        let refused: Vec<_> = refused.into_iter().map(|error| error.to_string()).collect();
        assert_eq!(refused.len(), 5, "{refused:#?}");
        assert_eq!(
            refused[3],
            "#[config]: the rules of `Option<Address>` run already: take `nested` off"
        );
    }
}
