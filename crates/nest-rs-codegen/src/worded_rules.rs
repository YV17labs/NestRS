//! The sentence of each `validator` rule a decorator re-emits, written into the rule's own
//! `message`: a refusal reads no other part of it, since a parameter echoes the input.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Expr, ExprLit, ExprMacro, ExprUnary, Lit, LitStr, Meta, Token, UnOp};

use crate::root::with_i18n;
use crate::sentence_call::SentenceCall;

type Metas = Punctuated<Meta, Token![,]>;

macro_rules! rule_sentences {
    ($($name:ident = $text:literal;)*) => {
        $(const $name: &str = $text;)*

        /// Every sentence a rule may carry, which `nest-rs-core` lists among the framework's.
        pub const RULE_SENTENCES: &[&str] = &[$($name),*];
    };
}

rule_sentences! {
    EMAIL = "must be a valid email address";
    URL = "must be a valid URL";
    IP = "must be a valid IP address";
    IP_V4 = "must be a valid IPv4 address";
    IP_V6 = "must be a valid IPv6 address";
    CREDIT_CARD = "must be a valid credit card number";
    NON_CONTROL_CHARACTER = "must hold no control character";
    MUST_MATCH = "does not match the other field";
    REGEX = "has an invalid format";
    CONTAINS = "must contain `%{pattern}`";
    DOES_NOT_CONTAIN = "must not contain `%{pattern}`";
    // Of a text's characters or a list's items, which a macro cannot tell apart.
    LENGTH = "length is out of bounds";
    LENGTH_BETWEEN = "length must be between %{min} and %{max}";
    LENGTH_AT_LEAST = "length must be at least %{min}";
    LENGTH_AT_MOST = "length must be at most %{max}";
    LENGTH_EQUAL = "length must be %{equal}";
    RANGE = "is out of range";
    RANGE_BETWEEN = "must be between %{min} and %{max}";
    RANGE_AT_LEAST = "must be at least %{min}";
    RANGE_AT_MOST = "must be at most %{max}";
    RANGE_WITHIN = "must be greater than %{exclusive_min} and less than %{exclusive_max}";
    RANGE_GREATER = "must be greater than %{exclusive_min}";
    RANGE_LESS = "must be less than %{exclusive_max}";
}

/// The content of one `#[validate(…)]`, each rule declaring no `message` given its
/// sentence, and the items saying in the reader's language those that are no plain text:
/// one holding a bound, and an app's `message = t!(…)`.
pub fn worded_rules(rules: TokenStream) -> syn::Result<(TokenStream, TokenStream)> {
    // What `validator` alone can refuse is left to it.
    let Ok(rules) = Metas::parse_terminated.parse2(rules.clone()) else {
        return Ok((rules, TokenStream::new()));
    };
    let mut items = TokenStream::new();
    let mut worded = Vec::new();
    for rule in &rules {
        worded.push(worded_rule(rule, &mut items)?);
    }
    Ok((quote!(#(#worded),*), items))
}

fn worded_rule(rule: &Meta, items: &mut TokenStream) -> syn::Result<TokenStream> {
    let name = rule.path();
    let keys = match rule {
        Meta::Path(_) => Some(Metas::new()),
        Meta::List(list) => list.parse_args_with(Metas::parse_terminated).ok(),
        Meta::NameValue(_) => None,
    };
    let (Some(ident), Some(mut keys)) = (name.get_ident(), keys) else {
        return Ok(rule.to_token_stream());
    };
    let message = keys.iter_mut().find_map(|key| match key {
        Meta::NameValue(pair) if pair.path.is_ident("message") => Some(&mut pair.value),
        _ => None,
    });
    match message {
        Some(message) => {
            if let Expr::Macro(call) = message
                && let Some(said) = SentenceCall::of(call)
            {
                let written = chosen(call, said, items)?;
                *message = syn::parse_quote!(#written);
            }
        }
        None => {
            let Some((sentence, bounds)) = sentence(&ident.to_string(), &keys) else {
                return Ok(rule.to_token_stream());
            };
            let filled = bounds.iter().fold(sentence.to_owned(), |said, bound| {
                said.replace(&format!("%{{{}}}", bound.name), &bound.written)
            });
            let written = LitStr::new(&filled, rule.span());
            if !bounds.is_empty() {
                let names = bounds.iter().map(|bound| bound.name);
                let values = bounds.iter().map(|bound| &bound.written);
                let said = match bounds.iter().any(|bound| bound.name == PATTERN) {
                    true => quote!(said()),
                    false => quote!(said_writing(
                        |bound| ::nest_rs_i18n::number(bound).to_string()
                    )),
                };
                items.extend(with_i18n(message_entry(
                    &written,
                    &quote! {
                        ::nest_rs_core::__private::Sentence::new(
                            #sentence,
                            [#((#names, ::std::borrow::Cow::Borrowed(#values))),*],
                        )
                        .#said
                    },
                )));
            }
            keys.push(syn::parse_quote!(message = #written));
        }
    }
    Ok(quote!(#name(#keys)))
}

/// `message = t!("…")`: the text standing for it until an answer says it, which names the
/// crate and the call, so no other rule of the binary writes it for another sentence.
#[expect(
    clippy::disallowed_methods,
    reason = "Cargo's own variable, read while compiling: no app's configuration"
)]
fn chosen(
    call: &ExprMacro,
    said: syn::Result<SentenceCall>,
    items: &mut TokenStream,
) -> syn::Result<LitStr> {
    let read = match &said {
        Ok(said) => {
            let values = said.values.iter().map(|(_, value)| value);
            let mut read = values.filter(|value| written(value).is_none());
            read.next().or(said.locale.as_ref()).map(Spanned::span)
        }
        Err(refused) => Some(refused.span()),
    };
    if let Some(read) = read {
        return Err(syn::Error::new(
            read,
            "a rule's `message = t!(…)` takes the key and values written here, e.g. \
             `t!(\"orders.quantity\", max = 10)`: it says the same to every caller, and \
             reads nothing while the app runs",
        ));
    }
    let krate = std::env::var("CARGO_PKG_NAME").unwrap_or_default();
    let written = LitStr::new(&format!("{krate}: {}", spelled(call)), call.span());
    items.extend(message_entry(
        &written,
        &quote!(::std::string::String::from(#call)),
    ));
    Ok(written)
}

/// `call` without the spaces a token stream prints.
fn spelled(call: &ExprMacro) -> String {
    let path = &call.mac.path;
    let given = call.mac.tokens.to_string();
    let path = quote!(#path).to_string().replace(' ', "");
    format!("{path}!({})", given.replace(" ,", ","))
}

fn message_entry(written: &LitStr, said: &TokenStream) -> TokenStream {
    quote! {
        ::nest_rs_core::inventory::submit! {
            ::nest_rs_core::__private::Message { written: #written, said: || #said }
        }
    }
}

/// The one bound that is a text, every other a number.
const PATTERN: &str = "pattern";

/// A rule's bound a sentence says, its value a literal of the source: one read from a
/// constant or another field is never quoted, since that field may be the input's.
struct Bound {
    name: &'static str,
    written: String,
}

/// Which of a rule's bounds are declared, and the value of each a literal writes.
struct Bounds<'a>(&'a Metas);

impl Bounds<'_> {
    fn value(&self, name: &str) -> Option<&Expr> {
        self.0.iter().find_map(|key| match key {
            Meta::NameValue(pair) if pair.path.is_ident(name) => Some(&pair.value),
            _ => None,
        })
    }

    /// The first of `sentences` whose bounds are those declared, each written.
    fn say(
        &self,
        names: &[&'static str],
        sentences: &[(&'static str, &[&'static str])],
        unwritten: &'static str,
    ) -> (&'static str, Vec<Bound>) {
        let declared = |name: &&str| self.value(name).is_some();
        let said = sentences.iter().find_map(|(sentence, says)| {
            if !names
                .iter()
                .all(|name| says.contains(name) == declared(name))
            {
                return None;
            }
            let bounds = says.iter().map(|&name| {
                let written = written(self.value(name)?)?;
                Some(Bound { name, written })
            });
            Some((*sentence, bounds.collect::<Option<Vec<_>>>()?))
        });
        said.unwrap_or((unwritten, Vec::new()))
    }

    /// Whether a flag is set, `v4` or `v4 = true`.
    fn flag(&self, name: &str) -> bool {
        self.0.iter().any(|key| match key {
            Meta::Path(path) => path.is_ident(name),
            Meta::NameValue(pair) => {
                let set = matches!(&pair.value, Expr::Lit(ExprLit { lit: Lit::Bool(set), .. }) if set.value);
                pair.path.is_ident(name) && set
            }
            Meta::List(_) => false,
        })
    }
}

fn sentence(rule: &str, keys: &Metas) -> Option<(&'static str, Vec<Bound>)> {
    let bounds = Bounds(keys);
    let plain = match rule {
        "email" => EMAIL,
        "url" => URL,
        "ip" => match (bounds.flag("v4"), bounds.flag("v6")) {
            (true, false) => IP_V4,
            (false, true) => IP_V6,
            _ => IP,
        },
        "credit_card" => CREDIT_CARD,
        "non_control_character" => NON_CONTROL_CHARACTER,
        "must_match" => MUST_MATCH,
        "regex" => REGEX,
        "contains" | "does_not_contain" => {
            let sentence = if rule == "contains" {
                CONTAINS
            } else {
                DOES_NOT_CONTAIN
            };
            return Some(bounds.say(&[PATTERN], &[(sentence, &[PATTERN])], REGEX));
        }
        "length" => {
            return Some(bounds.say(
                &["min", "max", "equal"],
                &[
                    (LENGTH_BETWEEN, &["min", "max"]),
                    (LENGTH_AT_LEAST, &["min"]),
                    (LENGTH_AT_MOST, &["max"]),
                    (LENGTH_EQUAL, &["equal"]),
                ],
                LENGTH,
            ));
        }
        "range" => {
            return Some(bounds.say(
                &["min", "max", "exclusive_min", "exclusive_max"],
                &[
                    (RANGE_BETWEEN, &["min", "max"]),
                    (RANGE_AT_LEAST, &["min"]),
                    (RANGE_AT_MOST, &["max"]),
                    (RANGE_WITHIN, &["exclusive_min", "exclusive_max"]),
                    (RANGE_GREATER, &["exclusive_min"]),
                    (RANGE_LESS, &["exclusive_max"]),
                ],
                RANGE,
            ));
        }
        // A check of the app's own, a value's own rules, and `required`, which schemars
        // refuses with any key: `nest-rs-pipes` says it, by its code.
        _ => return None,
    };
    Some((plain, Vec::new()))
}

/// A literal as a sentence says it: a number without its suffix, a text as it is.
fn written(value: &Expr) -> Option<String> {
    match value {
        Expr::Lit(ExprLit { lit, .. }) => match lit {
            Lit::Int(int) => Some(int.base10_digits().to_owned()),
            Lit::Float(float) => Some(float.base10_digits().to_owned()),
            Lit::Str(text) => Some(text.value()),
            _ => None,
        },
        Expr::Unary(ExprUnary {
            op: UnOp::Neg(_),
            expr,
            ..
        }) => Some(format!("-{}", written(expr)?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(rules: TokenStream) -> Vec<String> {
        let (rules, _) = worded_rules(rules).unwrap();
        let rules = Metas::parse_terminated.parse2(rules).unwrap();
        let messages = rules.iter().map(|rule| {
            let Meta::List(list) = rule else {
                return String::new();
            };
            let keys = list.parse_args_with(Metas::parse_terminated).unwrap();
            let message = keys.iter().find_map(|key| match key {
                Meta::NameValue(pair) if pair.path.is_ident("message") => written(&pair.value),
                _ => None,
            });
            message.unwrap_or_default()
        });
        messages.collect()
    }

    #[test]
    fn every_rule_carries_its_sentence_and_the_bounds_the_source_writes() {
        for (rule, said) in [
            (quote!(email), "must be a valid email address"),
            (quote!(url), "must be a valid URL"),
            (quote!(ip), "must be a valid IP address"),
            (quote!(ip(v4)), "must be a valid IPv4 address"),
            (quote!(ip(v6 = true)), "must be a valid IPv6 address"),
            (quote!(credit_card), "must be a valid credit card number"),
            (
                quote!(non_control_character),
                "must hold no control character",
            ),
            (
                quote!(must_match(other = "password")),
                "does not match the other field",
            ),
            (quote!(regex(path = *SLUG)), "has an invalid format"),
            (quote!(contains(pattern = "@")), "must contain `@`"),
            (
                quote!(does_not_contain(pattern = " ")),
                "must not contain ` `",
            ),
            (
                quote!(length(min = 1, max = 1_000)),
                "length must be between 1 and 1000",
            ),
            (quote!(length(min = 1u64)), "length must be at least 1"),
            (quote!(length(max = 10)), "length must be at most 10"),
            (quote!(length(equal = 2)), "length must be 2"),
            (
                quote!(range(min = -5, max = 5.5)),
                "must be between -5 and 5.5",
            ),
            (quote!(range(min = 0)), "must be at least 0"),
            (quote!(range(max = 9)), "must be at most 9"),
            (
                quote!(range(exclusive_min = 0, exclusive_max = 1)),
                "must be greater than 0 and less than 1",
            ),
            (quote!(range(exclusive_min = 0)), "must be greater than 0"),
            (quote!(range(exclusive_max = 1)), "must be less than 1"),
            (quote!(range(min = 0, exclusive_max = 1)), "is out of range"),
        ] {
            assert_eq!(message(rule.clone()), [said], "{rule}");
        }
    }

    #[test]
    fn a_bound_read_from_elsewhere_is_never_quoted() {
        for (rule, said) in [
            (
                quote!(length(min = 1, max = MAX)),
                "length is out of bounds",
            ),
            (quote!(length(equal = self.size)), "length is out of bounds"),
            (quote!(range(min = self.from)), "is out of range"),
            (quote!(range(max = limits::price())), "is out of range"),
        ] {
            assert_eq!(message(rule.clone()), [said], "{rule}");
        }
    }

    #[test]
    fn an_apps_own_message_and_its_own_checks_are_left_as_written() {
        let rules = quote!(length(min = 1, message = "name it"), nested, required);
        assert_eq!(message(rules.clone()), ["name it", "", ""]);
        let (worded, items) = worded_rules(rules.clone()).unwrap();
        assert_eq!(worded.to_string(), rules.to_string());
        assert!(items.is_empty(), "{items}");
    }

    #[test]
    fn a_sentence_of_the_app_s_stands_for_itself_until_it_is_said() {
        let (rules, items) =
            worded_rules(quote!(email(message = t!("orders.email", max = 3)))).unwrap();
        let written = "nest-rs-codegen: t!(\"orders.email\", max = 3)";
        assert_eq!(message(rules), [written]);
        assert!(items.to_string().contains("Message { written"), "{items}");

        for read in [
            quote!(max),
            quote!(max = MAX),
            quote!(max = self.max),
            quote!(locale = "fr"),
            quote!(max = 3, max = 4),
        ] {
            let refused = worded_rules(quote!(email(message = t!("orders.email", #read))));
            let why = refused.unwrap_err().to_string();
            assert!(
                why.contains("takes the key and values written here"),
                "{why}"
            );
        }
    }
}
