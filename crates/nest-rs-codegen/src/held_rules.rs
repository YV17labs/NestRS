//! The `Validate` a decorator writes on a struct: `validator`'s derive runs the rule of each
//! field, and this the rules of what each one holds.

use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::{ToTokens, quote, quote_spanned};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Attribute, Expr, ExprLit, ItemStruct, Lit, Meta, Path, Token, parse_quote};

use crate::args::{missing_argument, site, takes_value};
use crate::attrs::{cfg_attrs, written_attr};
use crate::grammar::Grammar;
use crate::inject::names_a_parameter;
use crate::refusals::Refusals;
use crate::ty::type_label;
use crate::validate::{any_declared, any_declares, passed_by, run_rules};

/// The impl of `Validate` for `item`, a struct of named fields, or each word of `validator`'s that
/// `decorator` leaves no meaning: `root` names the module re-exporting `nest-rs-core`'s `rules`, and
/// `item`'s derive is given its `NoContext` as `context`. A `schema` leaves `item`, whose derive
/// would run it before anything a field holds.
///
/// A field whose type names a parameter of `item` is asked with no last choice, so one nothing says
/// is `Validate` does not compile, where the probe would take it for a type with no rule. What
/// `Rules` passes by there, a map's key, is refused on its own.
pub fn held_rules(
    decorator: &'static str,
    root: &TokenStream,
    item: &mut ItemStruct,
) -> syn::Result<TokenStream> {
    let mut refusals = Refusals::default();
    let decorated = site(decorator, None);
    let mut judged = Vec::new();
    for rule in take_rules(&mut item.attrs, "schema") {
        if !refuse_context(&rule, &decorated, &mut refusals) {
            judged.extend(refusals.handle(schema(root, &rule, decorator)));
        }
    }
    for rule in words(&item.attrs, "validate") {
        if rule.path().is_ident("nest_all_fields") {
            let why = format!(
                "{decorated}: every field is held to the rules its type declares: take \
                 `nest_all_fields` off"
            );
            refusals.push(syn::Error::new_spanned(&rule, why));
        }
        refuse_context(&rule, &decorated, &mut refusals);
    }
    let types = item.generics.type_params();
    let types: HashSet<_> = types.map(|param| param.ident.to_string()).collect();
    let consts = item.generics.const_params();
    let consts: HashSet<_> = consts.map(|param| param.ident.to_string()).collect();
    let parameters: HashSet<_> = types.union(&consts).cloned().collect();
    let path = quote!(#root::rules);
    let mut held = Vec::new();
    let mut nested = Vec::new();
    for field in &mut item.fields {
        refuse_conditional(&field.attrs, &decorated, &mut refusals);
        let ty = &field.ty;
        let generic = names_a_parameter(ty.to_token_stream(), &types);
        for rule in take_rules(&mut field.attrs, "nested") {
            let runs = format!(
                "{decorated}: a field is held to the rules its type declares: take `nested` off"
            );
            if generic {
                refusals.push(syn::Error::new_spanned(&rule, runs));
                continue;
            }
            let none = format!(
                "{decorated}: `{}` declares no rule, and `nested` would run none: write \
                 `#[input]` on the struct it holds, or `impl Validate` for it, and take `nested` off",
                type_label(ty)
            );
            let cfgs = cfg_attrs(&field.attrs);
            let declared = any_declared(&path, ty, &consts);
            nested.push(quote_spanned! {rule.span()=>
                #(#cfgs)*
                const _: () = if #declared { ::core::panic!(#runs) } else { ::core::panic!(#none) };
            });
        }
        let rules = words(&field.attrs, "validate");
        for rule in &rules {
            refuse_context(rule, &decorated, &mut refusals);
        }
        if let Some(ident) = &field.ident
            && !rules.iter().any(skips)
        {
            let value = quote!(&self.#ident);
            let run = if generic {
                let why = format!(
                    "{decorated}: `{}` holds a value whose rules nothing would run, a map's key or \
                     a `Result`'s `Err`: give it a struct of its own that is an `#[input]`, or \
                     write `#[validate(skip)]`",
                    type_label(ty)
                );
                let stated = any_declares(&path, passed_by(ty), &parameters);
                let cfgs = cfg_attrs(&field.attrs);
                nested.push(quote_spanned! {ty.span()=>
                    #(#cfgs)*
                    const _: () = if #stated { ::core::panic!(#why) };
                });
                // Where the impl is used, and there alone, a type naming a parameter is known too;
                // `'static` for a lifetime of its own would bound that parameter.
                let owned =
                    passed_by(ty).filter(|held| !held.to_token_stream().to_string().contains('\''));
                let used = any_declares(&path, owned, &consts);
                quote_spanned! {ty.span()=> {
                    const { if #used { ::core::panic!(#why) } };
                    <#ty as #path::Rules<_>>::check(#value)
                }}
            } else {
                run_rules(&path, ty, &value, &consts)
            };
            let cfgs = cfg_attrs(&field.attrs);
            // As `validator` files the field's own.
            let key = ident.to_string();
            held.push(quote! {
                #(#cfgs)*
                #path::beneath(&mut errors, #key, || #run);
            });
        }
    }
    refusals.finish()?;

    let name = &item.ident;
    let (impl_generics, ty_generics, where_clause) = item.generics.split_for_impl();
    Ok(quote! {
        const _: () = {
            use #path::{DeclaresNone as _, HeldRun as _};

            #(#nested)*

            // A field of the item's may be one its own crate retires.
            #[allow(deprecated)]
            impl #impl_generics #root::validator::Validate for #name #ty_generics #where_clause {
                fn validate(&self) -> ::core::result::Result<(), #root::validator::ValidationErrors> {
                    let ruled = <Self as #root::validator::ValidateArgs<'_>>::validate_with_args(
                        self,
                        &#path::NoContext,
                    );
                    let mut errors = ruled.err().unwrap_or_default();
                    #(#held)*
                    #(#judged)*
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

/// What judges the value as a whole by `rule`, a `schema(…)`, read as `validator` reads it.
fn schema(root: &TokenStream, rule: &Meta, decorator: &'static str) -> syn::Result<TokenStream> {
    const KEYS: &[&str] = &["function", "code", "message", "skip_on_field_errors"];
    let takes = |key, what| takes_value(decorator, Some(key), what);
    let mut function = None;
    let mut always = false;
    let mut said = TokenStream::new();
    let grammar = Grammar::new(decorator, KEYS).under("schema");
    let list = rule.require_list()?;
    grammar.parse2(list.tokens.clone(), |arg| {
        match arg.key() {
            "function" => {
                function = Some(match arg.expr()? {
                    Expr::Path(path) => path.path,
                    Expr::Lit(ExprLit {
                        lit: Lit::Str(path),
                        ..
                    }) => path.parse()?,
                    other => {
                        let why = takes("schema(function)", "a path, `function = check`");
                        return Err(syn::Error::new_spanned(other, why));
                    }
                });
            }
            "skip_on_field_errors" => match arg.expr()? {
                Expr::Lit(ExprLit {
                    lit: Lit::Bool(skip),
                    ..
                }) => always = !skip.value,
                other => {
                    let why = takes("schema(skip_on_field_errors)", "`true` or `false`");
                    return Err(syn::Error::new_spanned(other, why));
                }
            },
            "code" => {
                let code = arg.str_lit("dates_in_order")?;
                said.extend(quote!(refused.code = ::std::borrow::Cow::Borrowed(#code);));
            }
            _ => {
                let message = arg.str_lit("must end after it starts")?;
                said.extend(quote! {
                    refused.message =
                        ::core::option::Option::Some(::std::borrow::Cow::Borrowed(#message));
                });
            }
        }
        Ok(())
    })?;
    let missing = || missing_argument(decorator, "schema(function)", "check");
    let function: Path = function.ok_or_else(|| syn::Error::new_spanned(rule, missing()))?;
    let said = (!said.is_empty()).then(|| quote!(.map_err(|mut refused| { #said refused })));
    Ok(quote! {
        #root::rules::whole(&mut errors, #always, || #function(self) #said);
    })
}

/// Refuse a `validate` under a field's `cfg_attr`: `validator` would read it, and nothing here
/// would. The struct's own are expanded before a decorator reads it.
fn refuse_conditional(attrs: &[Attribute], decorated: &str, refusals: &mut Refusals) {
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("cfg_attr")) {
        if written_attr(std::slice::from_ref(attr), "validate").is_some() {
            let why = format!(
                "{decorated}: `validate` is written on a line of its own, since this reads it \
                 before any condition is known: put the condition on the field as a `#[cfg]`"
            );
            refusals.push(syn::Error::new_spanned(attr, why));
        }
    }
}

/// The rules named `word` that the `#[validate(…)]` among `attrs` say, taken off them.
fn take_rules(attrs: &mut [Attribute], word: &str) -> Vec<Meta> {
    let mut taken = Vec::new();
    for attr in attrs {
        let said = words(std::slice::from_ref(attr), "validate");
        let (named, kept): (Vec<_>, Vec<_>) = said
            .into_iter()
            .partition(|rule| rule.path().is_ident(word));
        if !named.is_empty() {
            attr.meta = parse_quote!(validate(#(#kept),*));
            taken.extend(named);
        }
    }
    taken
}

/// Every word the `#[<named>(…)]` among `attrs` say, a `validate`'s rules. What the derive reading
/// them alone can refuse is left to it.
pub(crate) fn words(attrs: &[Attribute], named: &str) -> Vec<Meta> {
    let said = attrs.iter().filter(|attr| attr.path().is_ident(named));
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

/// Refuse a context `rule` declares, or asks for: whether it does.
fn refuse_context(rule: &Meta, decorated: &str, refusals: &mut Refusals) -> bool {
    let word = rule.path();
    let asks = |word: &Path| {
        let words = ["context", "mutable", "use_context"];
        words.iter().any(|key| word.is_ident(key))
    };
    let named = match rule {
        Meta::List(list) if word.is_ident("custom") || word.is_ident("schema") => {
            let keys = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated);
            keys.into_iter().flatten().find(|key| asks(key.path()))
        }
        _ => asks(word).then(|| rule.clone()),
    };
    if let Some(named) = &named {
        let why = format!(
            "{decorated}: nothing has a context to give a rule, and none of its rules would run: \
             write the rule as a function of the field alone, and judge the rest in a service"
        );
        refusals.push(syn::Error::new_spanned(named, why));
    }
    named.is_some()
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    /// What is written beside `item`, and what `item` is left as.
    fn written(mut item: ItemStruct) -> [String; 2] {
        let written = held_rules("input", &quote!(::nest_rs_core::__private), &mut item);
        let written = written.expect("nothing to refuse").to_string();
        [written, quote!(#item).to_string()]
    }

    #[test]
    fn each_field_is_asked_but_one_that_skips_its_rules() {
        let [written, _] = written(parse_quote! {
            struct OrderDto {
                #[validate(length(max = 3), skip = false)]
                lines: Vec<Line>,
                #[validate(skip)]
                draft: Option<Address>,
                #[cfg(windows)]
                r#type: String,
            }
        });
        assert!(
            written.contains("match & self . lines { held => (&"),
            "{written}"
        );
        assert!(!written.contains("draft"), "{written}");
        assert!(
            written.contains("# [cfg (windows)] :: nest_rs_core :: __private :: rules :: beneath (& mut errors , \"r#type\""),
            "{written}"
        );
    }

    #[test]
    fn a_field_naming_a_parameter_has_no_last_choice() {
        let [written, _] = written(parse_quote! {
            struct Page<T: Validate> { items: Vec<T>, total: u64 }
        });
        assert!(
            written.contains(
                "< Vec < T > as :: nest_rs_core :: __private :: rules :: Rules < _ >> :: check"
            ),
            "{written}"
        );
        assert!(
            written.contains("match & self . total { held => (&"),
            "{written}"
        );
    }

    #[test]
    fn a_type_passed_by_beside_a_parameter_is_asked_all_the_same() {
        let passed = |mut item: ItemStruct| {
            let written = held_rules("input", &quote!(root), &mut item).expect("nothing to refuse");
            let written = written.to_string().replace(' ', "");
            let (item, checked) = written.split_once("impl<").expect("an impl");
            let asked = |tokens: &str| {
                let (_, asked) = tokens.split_once("if").expect("a constant");
                let (asked, _) = asked.split_once('{').expect("a block");
                asked
                    .replace("root::rules::", "")
                    .replace("::__NESTRS_RULES", "")
            };
            [asked(item), asked(checked)]
        };
        for (item, stated, used) in [
            (
                parse_quote!(
                    struct A<T: Validate> {
                        by: BTreeMap<Code, T>,
                    }
                ),
                "Declares::<Code>",
                "Declares::<Code>",
            ),
            (
                parse_quote!(
                    struct A<T: Validate> {
                        by: Vec<Result<T, Address>>,
                    }
                ),
                "Declares::<Address>",
                "Declares::<Address>",
            ),
            (
                parse_quote!(
                    struct A<'a, K, const N: usize> {
                        by: HashMap<K, HashMap<Slot<N>, HashMap<Cow<'a, K>, u8>>>,
                    }
                ),
                "false",
                "Declares::<K>||Declares::<K>",
            ),
            (
                parse_quote!(
                    struct A<T: Validate> {
                        by: Vec<(Code, T)>,
                    }
                ),
                "false",
                "false",
            ),
        ] {
            assert_eq!(passed(item), [stated, used]);
        }
    }

    #[test]
    fn what_a_nested_rule_says_is_told_by_what_the_field_declares() {
        let [written, item] = written(parse_quote! {
            struct OrderDto { #[validate(length(max = 3), nested)] lines: Vec<Line> }
        });
        assert!(
            written.contains(
                "= if :: nest_rs_core :: __private :: rules :: Declares :: < Vec < Line > >"
            ),
            "{written}"
        );
        for said in [
            "#[input]: a field is held to the rules its type declares: take `nested` off",
            "#[input]: `Vec<Line>` declares no rule, and `nested` would run none",
        ] {
            assert!(written.contains(said), "{written}");
        }
        assert!(item.contains("# [validate (length (max = 3))]"), "{item}");
    }

    #[test]
    fn a_schema_leaves_the_struct_and_judges_it_last() {
        let [written, item] = written(parse_quote! {
            #[validate(schema(function = "dates::ordered"))]
            #[validate(schema(function = paid, skip_on_field_errors = false, code = "unpaid", message = "pay it"))]
            struct OrderDto { lines: Vec<Line> }
        });
        assert!(!item.contains("schema"), "{item}");
        let whole = written.replace(' ', "");
        let (fields, judged) = whole.split_once("rules::whole(").expect("judged");
        assert!(fields.contains("&self.lines"), "{written}");
        assert!(!judged.contains("&self.lines"), "{written}");
        for judges in [
            "&muterrors,false,||dates::ordered(self))",
            "&muterrors,true,||paid(self).map_err(|mutrefused|{refused.code=::std::borrow::Cow::Borrowed(\"unpaid\");",
            "Some(::std::borrow::Cow::Borrowed(\"payit\"));refused}))",
        ] {
            assert!(judged.contains(judges), "`{judges}`: {written}");
        }
    }

    #[test]
    fn a_schema_nothing_reads_whole_is_refused_by_its_key() {
        for (rule, said) in [
            (
                quote!(schema(function = check, codes = "x")),
                "unknown #[input] argument `schema(codes)`",
            ),
            (
                quote!(schema(function = 3)),
                "#[input] `schema(function)` takes a path",
            ),
            (
                quote!(schema(function = check, skip_on_field_errors = no)),
                "takes `true` or `false`",
            ),
            (quote!(schema(code = "x")), "requires `schema(function)`"),
            (
                quote!(schema(function = check, message = LATE)),
                "e.g. `schema(message = \"must end after it starts\")`",
            ),
            (
                quote!(schema),
                "expected attribute arguments in parentheses",
            ),
        ] {
            let mut item: ItemStruct = parse_quote!(
                #[validate(#rule)]
                struct OrderDto {
                    id: u8,
                }
            );
            let refused = held_rules("input", &quote!(root), &mut item).expect_err("refused");
            assert!(refused.to_string().contains(said), "{refused}");
        }
    }

    #[test]
    fn a_rule_under_a_condition_is_refused_where_it_is_written() {
        let mut item = parse_quote! {
            struct OrderDto {
                #[cfg_attr(all(), doc = "x", validate(skip))]
                draft: Option<Address>,
                #[cfg_attr(windows, serde(default))]
                note: String,
            }
        };
        let refused = held_rules("input", &quote!(root), &mut item).expect_err("refused");
        let refused: Vec<_> = refused.into_iter().map(|error| error.to_string()).collect();
        assert_eq!(refused.len(), 1, "{refused:#?}");
        assert!(refused[0].contains("`validate` is written on a line of its own"));
    }

    #[test]
    fn every_word_left_no_meaning_is_refused_at_once() {
        let mut item = parse_quote! {
            #[validate(nest_all_fields, context = Limits, schema(function = "s", use_context))]
            struct OrderDto<T: Validate> {
                #[validate(nested)]
                shipping: Option<T>,
                #[validate(custom(function = "c", use_context = true))]
                note: String,
            }
        };
        let refused = held_rules("config", &quote!(root), &mut item).expect_err("refused");
        let refused: Vec<_> = refused.into_iter().map(|error| error.to_string()).collect();
        assert_eq!(refused.len(), 5, "{refused:#?}");
        assert_eq!(
            refused[3],
            "#[config]: a field is held to the rules its type declares: take `nested` off"
        );
    }
}
