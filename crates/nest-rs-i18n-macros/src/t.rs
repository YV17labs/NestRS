//! `t!` — a call holds its own sentence, read and checked in every language.

use std::path::Path;

use nest_rs_codegen::__private::SentenceCall;
use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{Expr, Ident, LitStr};

use crate::catalog::{Catalog, Sentence, names_in, widening};
use crate::forms;

const COUNT: &str = "count";

/// What a call says in one language.
type Said<'a> = (&'a str, Sentence<'a>);

pub(crate) fn expand(input: TokenStream, root: &Path) -> TokenStream {
    let call = match syn::parse2(input) {
        Ok(call) => Call(call),
        Err(error) => return error.into_compile_error(),
    };
    match call.expanded(root) {
        Ok(said) => said,
        Err(why) => syn::Error::new(call.0.key.span(), why).into_compile_error(),
    }
}

/// A call, held to the files.
struct Call(SentenceCall);

impl Call {
    fn expanded(&self, root: &Path) -> Result<TokenStream, String> {
        let Some(catalog) = Catalog::of(root)? else {
            return Err(
                "no sentence is written yet: a file of `locales/`, beside this crate's \
                        `Cargo.toml`, holds one language, `locales/en.toml`"
                    .into(),
            );
        };
        if let Some(why) = catalog.refusal() {
            return Err(why);
        }
        let (said, mut wrong) = self.checked(&catalog);
        wrong.extend(self.unspoken_within());
        if wrong.is_empty() {
            Ok(self.written(&catalog, &said))
        } else {
            Err(wrong.join("\n"))
        }
    }

    /// The sentence in each language, and what refuses it.
    fn checked<'a>(&self, catalog: &'a Catalog) -> (Vec<Said<'a>>, Vec<String>) {
        let key = self.0.key.value();
        let mut said = Vec::new();
        let mut wrong = Vec::new();
        let languages = catalog.languages();
        for language in &languages {
            let Some((file, sentence)) = catalog.said(language, &key) else {
                let mut wider = widening(language).skip(1);
                if !wider.any(|wider| languages.contains(wider)) {
                    let home = catalog.home(language, &key);
                    wrong.push(format!(
                        "`{key}` is not said in `{language}`: write it in `{home}`"
                    ));
                }
                continue;
            };
            if let Sentence::Forms(forms) = &sentence {
                let forms: Vec<&str> = forms.iter().map(|(form, _)| *form).collect();
                let refused = forms::refusals(language, &key, &forms);
                wrong.extend(refused.into_iter().map(|why| format!("`{file}`: {why}")));
            }
            wrong.extend(self.mismatched(file, language, &sentence));
            said.push((*language, sentence));
        }
        if said.is_empty() {
            return (said, vec![format!("`{key}` is in no file of `locales/`")]);
        }
        if is_counted(&said) && self.value(COUNT).is_none() {
            wrong.push(format!(
                "`{key}` is said by its number, which `count = …` gives"
            ));
        }
        (said, wrong)
    }

    fn value(&self, name: &str) -> Option<&Expr> {
        let given = self.0.values.iter().find(|(given, _)| given == name);
        given.map(|(_, value)| value)
    }

    /// Where `sentence` and the values given disagree.
    fn mismatched(&self, file: &str, language: &str, sentence: &Sentence<'_>) -> Vec<String> {
        let key = self.0.key.value();
        let texts = sentence.texts();
        let says = |text: &str, name: &str| names_in(text).any(|said| said == name);
        let mut wrong = Vec::new();
        for name in texts.iter().flat_map(|text| names_in(text)) {
            if self.value(name).is_none() {
                wrong.push(format!(
                    "`{file}`: `{key}` says `%{{{name}}}`, which this call does not give"
                ));
            }
        }
        wrong.dedup();
        for (given, _) in &self.0.values {
            let given = given.unraw().to_string();
            let marker = format!("%{{{given}}}");
            let bare = format!("{{{given}}}");
            if texts
                .iter()
                .any(|text| text.replace(&marker, "").contains(&bare))
            {
                wrong.push(format!(
                    "`{file}`: `{key}` holds `{bare}`: a value is written `{marker}`"
                ));
                continue;
            }
            let forms = match sentence {
                Sentence::Text(text) if !says(text, &given) => {
                    wrong.push(format!(
                        "`{file}`: `{key}` never says `{marker}`, which this call gives"
                    ));
                    continue;
                }
                Sentence::Text(_) => continue,
                Sentence::Forms(forms) => forms,
            };
            let held: Vec<&str> = forms.iter().map(|(form, _)| *form).collect();
            let is_count = given == COUNT;
            let leaves_out = |form: &str| {
                forms::is_literal(form) || is_count && forms::is_said_once(language, form, &held)
            };
            let mut taken = forms.iter().filter(|(form, _)| !leaves_out(form));
            // A sentence may be said by a number it never writes.
            if is_count && !taken.clone().any(|(_, text)| says(text, &given)) {
                continue;
            }
            if let Some((form, _)) = taken.find(|(_, text)| !says(text, &given)) {
                let alone = if is_count {
                    "a form one number takes"
                } else {
                    "`0` and `1`"
                };
                wrong.push(format!(
                    "`{file}`: `{key}.{form}` never says `{marker}`, which this call gives: only \
                     {alone} may leave it out"
                ));
            }
        }
        wrong
    }

    /// A `t!` given as a value beside `locale`, naming none: it would be said in the
    /// reader's language, inside a sentence in another.
    fn unspoken_within(&self) -> Option<String> {
        self.0.locale.as_ref()?;
        let (name, _) = self
            .0
            .values
            .iter()
            .find(|(_, value)| says_unspoken(quote!(#value)))?;
        Some(format!(
            "the `t!` given as `{name}` names no `locale`, and this call does: give it the same"
        ))
    }

    fn written(&self, catalog: &Catalog, said: &[Said<'_>]) -> TokenStream {
        // Each value is read before any is held as a `dyn`, which no `.await` of a later one
        // could then cross in a handler.
        let (mut given, mut held) = (Vec::new(), Vec::new());
        let (mut count, mut values) = (None, Vec::new());
        for (at, (name, value)) in self.0.values.iter().enumerate() {
            let name = name.unraw().to_string();
            let span = value.span();
            let hygienic = Span::mixed_site().located_at(span);
            let read = Ident::new(&format!("value_{at}"), hygienic);
            if is_counted(said) && name == COUNT {
                count = Some(quote_spanned! {span=>
                    ::nest_rs_i18n::__private::WholeNumber::whole(#read)
                });
            } else {
                values.push(quote_spanned!(span=> (#name, #read as &dyn ::core::fmt::Display)));
            }
            given.push(quote_spanned!(span=> &(#value)));
            held.push(read);
        }
        let locale = match &self.0.locale {
            Some(locale) => {
                let read = Ident::new("locale", Span::mixed_site());
                given.push(quote!(#locale));
                held.push(read.clone());
                quote!(#read)
            }
            None => quote!(::core::option::Option::None),
        };
        let body = if let Some(count) = count {
            let said = said.iter().map(|(language, sentence)| {
                let forms = match sentence {
                    Sentence::Text(text) => vec![("other", *text)],
                    Sentence::Forms(forms) => forms.clone(),
                };
                let forms = forms.iter().map(|(form, text)| quote!((#form, #text)));
                quote!((#language, &[#(#forms),*]))
            });
            quote!(::nest_rs_i18n::__private::counted(&[#(#said),*], #locale, #count, &[#(#values),*]))
        } else {
            let texts = said.iter().flat_map(|(language, sentence)| {
                sentence
                    .texts()
                    .into_iter()
                    .map(move |text| quote!((#language, #text)))
            });
            if values.is_empty() {
                quote!(::nest_rs_i18n::__private::said(&[#(#texts),*], #locale))
            } else {
                quote!(::nest_rs_i18n::__private::filled(&[#(#texts),*], #locale, &[#(#values),*]))
            }
        };
        let watched = watched(catalog);
        if held.is_empty() {
            return quote!({ #watched #body });
        }
        quote!({ #watched match (#(#given,)*) { (#(#held,)*) => #body } })
    }
}

/// The files, watched: a unit constant, since one holding the bytes would copy them
/// into the crate's library at each call.
pub(crate) fn watched(catalog: &Catalog) -> TokenStream {
    let paths = catalog
        .paths()
        .map(|path| LitStr::new(path, Span::call_site()));
    quote!(#(const _: () = { let _ = ::core::include_bytes!(#paths); };)*)
}

fn is_counted(said: &[Said<'_>]) -> bool {
    said.iter()
        .any(|(_, sentence)| matches!(sentence, Sentence::Forms(_)))
}

/// Whether `tokens` call a `t!` naming no `locale`.
fn says_unspoken(tokens: TokenStream) -> bool {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    trees.iter().enumerate().any(|(at, tree)| {
        let TokenTree::Group(group) = tree else {
            return false;
        };
        let called = at.checked_sub(2).map(|from| &trees[from..at]);
        let is_t = matches!(called, Some([TokenTree::Ident(name), TokenTree::Punct(bang)])
            if name == "t" && bang.as_char() == '!');
        // One it refuses says so itself.
        let is_unspoken = is_t
            && syn::parse2::<SentenceCall>(group.stream()).is_ok_and(|call| call.locale.is_none());
        is_unspoken || says_unspoken(group.stream())
    })
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    const ENGLISH: &str = r#"
        [orders]
        confirmed = "Your order %{id} is confirmed."
        greeting = "Hello."

        [orders.items]
        0 = "Your cart is empty."
        one = "%{count} item."
        other = "%{count} items."
    "#;

    const FRENCH: &str = r#"
        [orders]
        confirmed = "Votre commande %{id} est confirmée."
        greeting = "Bonjour."

        [orders.items]
        0 = "Votre panier est vide."
        one = "%{count} article."
        other = "%{count} articles."
    "#;

    /// What the build says of `call` in a crate whose `locales/` holds `files`.
    fn said_of(files: &[(&str, &str)], call: &str) -> Result<TokenStream, String> {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join("locales")).unwrap();
        for (name, text) in files {
            std::fs::write(root.path().join("locales").join(name), text).unwrap();
        }
        let call = syn::parse_str(call).map_err(|error| error.to_string())?;
        Call(call).expanded(root.path())
    }

    fn refused(files: &[(&str, &str)], call: &str) -> String {
        said_of(files, call).map_or_else(|why| why, |said| panic!("it compiles: {said}"))
    }

    #[test]
    fn a_sentence_said_in_every_language_compiles() {
        let app = [("en.toml", ENGLISH), ("fr.toml", FRENCH)];
        for call in [
            r#""orders.greeting""#,
            r#""orders.confirmed", id = 1042"#,
            r#""orders.confirmed", id"#,
            r#""orders.items", count = cart.len(), locale = reader"#,
        ] {
            let said = said_of(&app, call).unwrap_or_else(|why| panic!("{call}: {why}"));
            assert!(
                said.to_string().contains("include_bytes"),
                "{call} watches its files"
            );
        }
    }

    #[test]
    fn a_language_lacking_the_sentence_is_named_with_the_file_to_write() {
        let french = "[orders]\ngreeting = \"Bonjour.\"";
        assert_eq!(
            refused(
                &[("en.toml", ENGLISH), ("fr.toml", french)],
                r#""orders.confirmed", id"#
            ),
            "`orders.confirmed` is not said in `fr`: write it in `locales/fr.toml`"
        );
        assert_eq!(
            refused(
                &[("en.toml", ENGLISH), ("shop.fr.toml", french)],
                r#""orders.confirmed", id"#
            ),
            "`orders.confirmed` is not said in `fr`: write it in `locales/shop.fr.toml`",
            "the file already holding the section"
        );
        assert_eq!(
            refused(&[("en.toml", ENGLISH)], r#""orders.confirmd", id"#),
            "`orders.confirmd` is in no file of `locales/`"
        );
    }

    #[test]
    fn a_regional_variant_leaves_out_what_its_language_says() {
        let canadian = "[orders]\ngreeting = \"Allô.\"";
        let files = [
            ("en.toml", ENGLISH),
            ("fr.toml", FRENCH),
            ("fr-CA.toml", canadian),
        ];
        said_of(&files, r#""orders.confirmed", id"#).expect("`fr` says it");
        assert_eq!(
            refused(
                &[("en.toml", ENGLISH), ("fr-CA.toml", canadian)],
                r#""orders.confirmed", id"#
            ),
            "`orders.confirmed` is not said in `fr-CA`: write it in `locales/fr-CA.toml`",
            "no wider file says it"
        );
    }

    #[test]
    fn a_name_the_call_and_a_text_disagree_on_is_refused() {
        let written = |text: &str| format!("[orders]\nconfirmed = \"{text}\"");
        for (text, call, why) in [
            (
                "Order %{id} for %{who}",
                "id",
                "`locales/en.toml`: `orders.confirmed` says `%{who}`, which this call does not give",
            ),
            (
                "Confirmed",
                "id",
                "`locales/en.toml`: `orders.confirmed` never says `%{id}`, which this call gives",
            ),
            (
                "Order {id}",
                "id",
                "`locales/en.toml`: `orders.confirmed` holds `{id}`: a value is written `%{id}`",
            ),
            (
                "50% of {id}",
                "id",
                "`locales/en.toml`: `orders.confirmed` holds `{id}`: a value is written `%{id}`",
            ),
        ] {
            let call = format!(r#""orders.confirmed", {call}"#);
            assert_eq!(
                refused(&[("en.toml", &written(text))], &call),
                why,
                "{text}"
            );
        }
    }

    #[test]
    fn a_plural_form_a_number_takes_is_written_in_every_language() {
        let items = |forms: &str| format!("[orders.items]\n{forms}");
        let count = r#""orders.items", count"#;
        for (file, forms, why) in [
            (
                "pl.toml",
                "one = \"a\"\nmany = \"b\"\nother = \"c\"",
                "`locales/pl.toml`: `orders.items` lacks `few`, the form 2 takes in `pl`",
            ),
            (
                "en.toml",
                "one = \"a\"",
                "`locales/en.toml`: `orders.items` lacks `other`, which every counted sentence says",
            ),
            (
                "en.toml",
                "zero = \"a\"\none = \"b\"\nother = \"c\"",
                "`locales/en.toml`: `orders.items.zero` is never said in `en`: write `0`",
            ),
            (
                "en.toml",
                "2 = \"a\"\none = \"b\"\nother = \"c\"",
                "`locales/en.toml`: `orders.items.2` is no plural form: one of `0`, `1`, `zero`, \
                 `one`, `two`, `few`, `many`, `other`",
            ),
        ] {
            assert_eq!(refused(&[(file, &items(forms))], count), why);
        }
        for (file, forms) in [
            // `1` says all English gives `one`, `many` is a million's in French, and
            // Japanese has one form.
            ("en.toml", "1 = \"a\"\nother = \"b\""),
            ("fr.toml", "one = \"a\"\nother = \"b\""),
            ("ja.toml", "other = \"a\""),
        ] {
            said_of(&[(file, &items(forms))], count).unwrap_or_else(|why| panic!("{why}"));
        }
        assert_eq!(
            refused(&[("ja.toml", &items("other = \"a\""))], r#""orders.items""#),
            "`orders.items` is said by its number, which `count = …` gives"
        );
    }

    #[test]
    fn each_plural_form_says_every_value_and_the_number_where_several_take_it() {
        let items = |forms: &str| format!("[orders.items]\n{forms}");
        let call = r#""orders.items", count, who"#;
        let (once, literal) = ("a form one number takes", "`0` and `1`");
        for (file, forms, left_out, alone) in [
            (
                "pl.toml",
                "one = \"%{count} %{who}\"\nfew = \"%{count}\"\nmany = \"%{count} %{who}\"\n\
                 other = \"%{count} %{who}\"",
                "`locales/pl.toml`: `orders.items.few` never says `%{who}`",
                literal,
            ),
            // Whoever has one item is told whose too.
            (
                "en.toml",
                "one = \"%{count} item\"\nother = \"%{count} items, %{who}\"",
                "`locales/en.toml`: `orders.items.one` never says `%{who}`",
                literal,
            ),
            (
                "ar.toml",
                "zero = \"لا كتب, %{who}\"\none = \"كتاب, %{who}\"\ntwo = \"كتابان\"\n\
                 few = \"%{count} %{who}\"\nmany = \"%{count} %{who}\"\nother = \"%{count} %{who}\"",
                "`locales/ar.toml`: `orders.items.two` never says `%{who}`",
                literal,
            ),
            (
                "fr.toml",
                "one = \"un article, %{who}\"\nother = \"%{count} articles, %{who}\"",
                "`locales/fr.toml`: `orders.items.one` never says `%{count}`",
                once,
            ),
            (
                "ru.toml",
                "one = \"товар, %{who}\"\nfew = \"%{count} %{who}\"\n\
                 many = \"%{count} %{who}\"\nother = \"%{count} %{who}\"",
                "`locales/ru.toml`: `orders.items.one` never says `%{count}`",
                once,
            ),
            (
                "fr.toml",
                "one = \"%{count} %{who}\"\nmany = \"des millions, %{who}\"\n\
                 other = \"%{count} %{who}\"",
                "`locales/fr.toml`: `orders.items.many` never says `%{count}`",
                once,
            ),
        ] {
            assert_eq!(
                refused(&[(file, &items(forms))], call),
                format!("{left_out}, which this call gives: only {alone} may leave it out")
            );
        }
        let counted = "other = \"%{count} %{who}\"";
        for (file, forms) in [
            ("en.toml", "0 = \"none\"\n1 = \"an item, %{who}\""),
            ("en.toml", "one = \"an item, %{who}\""),
            ("he.toml", "one = \"יום, %{who}\"\ntwo = \"יומיים, %{who}\""),
            (
                "ar.toml",
                "zero = \"لا كتب, %{who}\"\none = \"كتاب, %{who}\"\ntwo = \"كتابان, %{who}\"\nfew = \"%{count} %{who}\"\n\
                 many = \"%{count} %{who}\"",
            ),
            // `0` takes one of the two French gives `one`.
            ("fr.toml", "0 = \"rien\"\none = \"un article, %{who}\""),
        ] {
            said_of(&[(file, &items(&format!("{forms}\n{counted}")))], call)
                .unwrap_or_else(|why| panic!("{file}: {why}"));
        }
        // Two forms, and no number said.
        let unsaid = "one = \"votre commande, %{who}\"\nother = \"vos commandes, %{who}\"";
        said_of(&[("fr.toml", &items(unsaid))], call).unwrap_or_else(|why| panic!("{why}"));
    }

    #[test]
    fn a_folder_holding_a_mistake_is_refused_whichever_sentence_is_called() {
        for (files, why) in [
            (
                [
                    ("fr.toml", "[orders]\ngreeting = \"\""),
                    ("en.toml", ENGLISH),
                ],
                "`locales/fr.toml`: `orders.greeting` is empty, or a list",
            ),
            (
                [
                    ("fr.toml", "[orders]\ngreeting = [\"a\"]"),
                    ("en.toml", ENGLISH),
                ],
                "`locales/fr.toml`: `orders.greeting` is empty, or a list",
            ),
            (
                [
                    ("fr.toml", FRENCH),
                    ("shop.fr.toml", "[orders]\ngreeting = \"Salut.\""),
                ],
                "`orders.greeting` is said twice in `fr`: in `locales/fr.toml` and in \
                 `locales/shop.fr.toml`",
            ),
            (
                [("fr_CA.toml", FRENCH), ("en.toml", ENGLISH)],
                "`locales/fr_CA.toml`: `fr_CA` is no language tag: write `fr-CA`",
            ),
            (
                [("french.old.toml", FRENCH), ("words of mine.toml", ENGLISH)],
                "`locales/words of mine.toml`: `words of mine` is no language tag; a file's name \
                 ends with one, as `fr.toml`",
            ),
            (
                [("en-UK.toml", ENGLISH), ("fr.toml", FRENCH)],
                "`locales/en-UK.toml`: `en-UK` is no language tag: write `en-GB`",
            ),
            (
                [("faq.toml", ENGLISH), ("fr.toml", FRENCH)],
                "`locales/faq.toml`: `faq` is no language tag; a file's name ends with one, as \
                 `fr.toml`",
            ),
            (
                [
                    ("fr.toml", "[orders]\nclosed = \"Fermé jusqu’à %{hour\""),
                    ("en.toml", ENGLISH),
                ],
                "`locales/fr.toml`: `orders.closed` holds a `%{` nothing closes",
            ),
            (
                [
                    ("es.yml", "orders:\n  greeting: Hola"),
                    ("en.toml", ENGLISH),
                ],
                "`locales/es.yml`: write it in TOML; YAML reads `No` as `false` and cuts a text \
                 at ` #`",
            ),
            (
                [
                    (
                        "all.json",
                        r#"{"_version": 2, "a": {"en": "a", "fr": "b"}}"#,
                    ),
                    ("en.toml", ENGLISH),
                ],
                "`locales/all.json` holds several languages: a file holds one, which its name \
                 ends with",
            ),
        ] {
            let said = refused(&files, r#""orders.greeting""#);
            assert_eq!(said, why);
        }
        let cut = refused(
            &[("fr.toml", "[orders\ngreeting = \"a\"")],
            r#""orders.greeting""#,
        );
        assert!(
            cut.contains("locales/fr.toml") && cut.contains("line 1"),
            "{cut}"
        );
        assert!(
            !cut.contains("/tmp"),
            "the folder is named as the crate reads it: {cut}"
        );
    }

    #[test]
    fn what_refuses_the_folder_is_said_at_each_call() {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join("locales")).unwrap();
        std::fs::write(root.path().join("locales/fr_CA.toml"), FRENCH).unwrap();
        let call = Call(syn::parse_str(r#""orders.confirmed", id"#).unwrap());
        for _ in 0..2 {
            let why = call.expanded(root.path()).unwrap_err();
            assert!(why.contains("write `fr-CA`"), "{why}");
        }
    }

    #[test]
    fn a_language_is_named_by_any_tag_the_unicode_consortium_knows() {
        for name in [
            "fr", "fr-CA", "pt-BR", "zh-Hant", "sr-Latn", "fil", "gsw", "es-419",
        ] {
            let file = format!("{name}.toml");
            said_of(
                &[(&file, "[orders]\ngreeting = \"a\"")],
                r#""orders.greeting""#,
            )
            .unwrap_or_else(|why| panic!("{why}"));
        }
    }

    #[test]
    fn a_sentence_inside_one_naming_its_language_names_its_own() {
        let app = [("en.toml", ENGLISH)];
        for inner in [
            r#"t!("orders.greeting")"#,
            r#"t!("orders.confirmed", id = locale)"#,
        ] {
            let call = format!(r#""orders.confirmed", id = {inner}, locale = reader"#);
            assert_eq!(
                refused(&app, &call),
                "the `t!` given as `id` names no `locale`, and this call does: give it the same"
            );
        }
        for call in [
            r#""orders.confirmed", id = t!("orders.greeting", locale = reader), locale = reader"#,
            r#""orders.confirmed", id = t!("orders.greeting", locale), locale = reader"#,
            r#""orders.confirmed", id = t!("orders.greeting")"#,
        ] {
            said_of(&app, call).unwrap_or_else(|why| panic!("{call}: {why}"));
        }
    }

    #[test]
    fn a_call_is_a_key_written_here_then_values_given_once() {
        for (call, why) in [
            ("key", "t! takes the key of a sentence, written here"),
            (r#""a", id = 1, id = 2"#, "t! is given `id` twice"),
            (r#""a", locale = x, locale"#, "t! is given `locale` twice"),
        ] {
            assert!(refused(&[], call).contains(why), "{call}");
        }
        assert!(refused(&[], r#""a""#).starts_with("no sentence is written yet"));
    }
}
