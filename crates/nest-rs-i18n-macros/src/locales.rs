//! `locales!` — what a module says of its crate's `locales/`: the languages it speaks,
//! and that it runs on `I18nModule`.

use std::path::Path;

use nest_rs_codegen::__private::{HostMount, host_runtime_entry};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::Ident;

use crate::catalog::Catalog;
use crate::t::watched;

pub(crate) fn expand(input: TokenStream, root: &Path) -> TokenStream {
    let module: Ident = match syn::parse2(input) {
        Ok(module) => module,
        Err(error) => return error.into_compile_error(),
    };
    let refuse = |why: String| syn::Error::new(Span::call_site(), why).into_compile_error();
    let catalog = match Catalog::of(root) {
        Ok(Some(catalog)) => catalog,
        Ok(None) => return TokenStream::new(),
        Err(why) => return refuse(why),
    };
    if !catalog.is_written() {
        return TokenStream::new();
    }
    if let Some(why) = catalog.refusal() {
        return refuse(why);
    }
    let languages = catalog.languages();
    let languages = languages.iter();
    let other_names = catalog.other_names();
    let other_names = other_names
        .iter()
        .map(|(name, read)| quote!((#name, #read)));
    let worded = worded(&catalog);
    let watched = watched(&catalog);
    let runtime = host_runtime_entry(
        &module,
        &quote!(::nest_rs_i18n::__private::RUNTIME),
        HostMount::Linked,
        &[],
    );
    quote! {
        #watched
        ::nest_rs_core::inventory::submit! {
            ::nest_rs_i18n::__private::Locales {
                module: || ::core::any::TypeId::of::<#module>(),
                krate: ::core::env!("CARGO_PKG_NAME"),
                languages: &[#(#languages),*],
                other_names: &[#(#other_names),*],
                worded: #worded,
            }
        }
        #runtime
    }
}

/// The framework's own sentences the crate at `root` says.
pub(crate) fn shipped(root: &Path) -> TokenStream {
    let refuse = |why: &str| syn::Error::new(Span::call_site(), why).into_compile_error();
    match Catalog::of(root) {
        Ok(Some(catalog)) => match catalog.refusal() {
            Some(why) => refuse(&why),
            None => {
                let watched = watched(&catalog);
                let worded = worded(&catalog);
                quote!({ #watched #worded })
            }
        },
        Ok(None) => refuse("no `locales/`"),
        Err(why) => refuse(&why),
    }
}

fn worded(catalog: &Catalog) -> TokenStream {
    let worded = catalog.worded();
    let worded = worded.map(|(language, english, said)| quote!((#language, #english, #said)));
    quote!(&[#(#worded),*])
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn written_for(files: &[(&str, &str)]) -> String {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join("locales")).unwrap();
        for (name, text) in files {
            std::fs::write(root.path().join("locales").join(name), text).unwrap();
        }
        expand(quote!(OrdersModule), root.path()).to_string()
    }

    #[test]
    fn a_module_says_the_languages_its_crate_speaks() {
        let said = written_for(&[("fr.toml", "a = \"a\""), ("shop.en.toml", "a = \"a\"")]);
        assert!(said.contains(r#"languages : & ["en" , "fr"]"#), "{said}");
        assert!(
            said.contains("HostRuntime"),
            "it brings `I18nModule`: {said}"
        );
    }

    #[test]
    fn a_module_says_what_its_languages_are_called_otherwise() {
        for (language, names) in [
            ("he", r#"("heb" , "he") , ("iw" , "he")"#),
            ("id", r#"("in" , "id") , ("ind" , "id")"#),
            ("fil-PH", r#"("tgl" , "fil") , ("tl" , "fil")"#),
            // The CLDR writes Bokmål and Nynorsk as Norwegian's.
            (
                "no",
                r#"("nb" , "no") , ("nn" , "no") , ("nno" , "no") , ("nob" , "no") , ("nor" , "no")"#,
            ),
            // Whom no one writes for reads a Norwegian that is written.
            (
                "nb",
                r#"("nn" , "nb") , ("nno" , "nb") , ("no" , "nb") , ("nob" , "nb") , ("nor" , "nb")"#,
            ),
            (
                "sr-Latn",
                r#"("hbs" , "sr-Latn") , ("scc" , "sr") , ("sh" , "sr-Latn")"#,
            ),
        ] {
            let said = written_for(&[(&format!("{language}.toml"), "a = \"a\"")]);
            assert!(said.contains(names), "{language}: {said}");
        }
    }

    #[test]
    fn a_module_words_the_framework_s_sentences_with_the_same_values() {
        let worded = |said: &str| {
            let text = format!("[nest_rs]\n\"must be a valid %{{type}}\" = \"{said}\"");
            written_for(&[("pl.toml", &text)])
        };
        let said = worded("musi być typu %{type}");
        assert!(
            said.contains(
                r#"worded : & [("pl" , "must be a valid %{type}" , "musi być typu %{type}")]"#
            ),
            "{said}"
        );
        for other in ["źle", "%{typ}", "%{type}, a nie %{value}"] {
            let said = worded(other);
            let why = "`locales/pl.toml`: `must be a valid %{type}` is worded with other `%{…}`";
            assert!(said.contains(why), "{said}");
        }
    }

    #[test]
    fn a_folder_that_is_no_app_s_of_ours_brings_nothing() {
        assert_eq!(written_for(&[]), "");
        assert_eq!(written_for(&[("en.yml", "a: b")]), "", "another library's");
        let root = TempDir::new().unwrap();
        assert!(
            expand(quote!(OrdersModule), root.path()).is_empty(),
            "no folder"
        );
    }

    #[test]
    fn a_folder_holding_a_mistake_is_refused_where_no_sentence_is_called() {
        let said = written_for(&[("fr_CA.toml", "a = \"a\"")]);
        assert!(
            said.contains("compile_error") && said.contains("write `fr-CA`"),
            "{said}"
        );
    }
}
