//! `pages!` — a mail's sentence held to its pages: one in each language the crate's
//! `locales/` says, and none in another.

use std::path::Path;

use nest_rs_codegen::__private::{invalid_mail_line, is_valid_mail_line};
use proc_macro2::TokenStream;
use syn::parse::{Parse, ParseStream};
use syn::{LitStr, Token};

use crate::catalog::{Catalog, widening};

/// `pages!("mails.welcome", "welcome", "en", "fr")`: what a mail's subject says, then the
/// mail's page and the languages it is written in, or nothing where it has none.
struct Pages {
    subject: LitStr,
    page: Option<(LitStr, Vec<LitStr>)>,
}

impl Parse for Pages {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let subject = input.parse()?;
        let next = |input: ParseStream| {
            input.parse::<Token![,]>()?;
            input.parse::<LitStr>()
        };
        let mut page = None;
        if !input.is_empty() {
            let stem = next(input)?;
            let mut languages = Vec::new();
            while !input.is_empty() {
                languages.push(next(input)?);
            }
            page = Some((stem, languages));
        }
        Ok(Self { subject, page })
    }
}

pub(crate) fn expand(input: TokenStream, root: &Path) -> TokenStream {
    let pages: Pages = match syn::parse2(input) {
        Ok(pages) => pages,
        Err(error) => return error.into_compile_error(),
    };
    let catalog = match Catalog::of(root) {
        // Said by the `t!` beside it.
        Err(_) | Ok(None) => return TokenStream::new(),
        Ok(Some(catalog)) if catalog.is_refused() => return TokenStream::new(),
        Ok(Some(catalog)) => catalog,
    };
    let (subject, page) = pages.wrong(&catalog);
    let mut refused = nest_rs_codegen::Refusals::default();
    if !subject.is_empty() {
        refused.push(syn::Error::new(pages.subject.span(), subject.join("\n")));
    }
    if let Some((stem, _)) = &pages.page
        && !page.is_empty()
    {
        refused.push(syn::Error::new(stem.span(), page.join("\n")));
    }
    match refused.finish() {
        Ok(()) => TokenStream::new(),
        Err(refused) => refused.into_compile_error(),
    }
}

impl Pages {
    /// What refuses the subject, then the pages.
    fn wrong(&self, catalog: &Catalog) -> (Vec<String>, Vec<String>) {
        let key = self.subject.value();
        let spoken = catalog.languages();
        let mut subject = Vec::new();
        for (file, sentence) in spoken.iter().filter_map(|l| catalog.said(l, &key)) {
            if !sentence.texts().into_iter().all(is_valid_mail_line) {
                let why = invalid_mail_line("subject");
                subject.push(format!("{why}, `{key}` in `{file}`"));
            }
        }
        let Some((stem, written)) = &self.page else {
            return (subject, Vec::new());
        };
        let stem = stem.value();
        let written: Vec<String> = written.iter().map(LitStr::value).collect();
        let covers = |languages: &[&str], asked: &str| {
            widening(asked).any(|wider| languages.contains(&wider))
        };
        let pages: Vec<&str> = written.iter().map(String::as_str).collect();
        let languages: Vec<&str> = spoken.iter().copied().collect();
        let mut page = Vec::new();
        for language in languages.iter().filter(|it| !covers(&pages, it)) {
            page.push(format!(
                "`{key}` is said in `{language}`, and the mail has no page in it: write \
                 `{stem}.{language}.html`"
            ));
        }
        for language in pages.iter().filter(|it| !covers(&languages, it)) {
            page.push(format!(
                "`{stem}.{language}.html` is in `{language}`, which `{key}` is not said in: write \
                 it in `{}`",
                catalog.home(language, &key)
            ));
        }
        (subject, page)
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;
    use tempfile::TempDir;

    use super::*;

    fn refused(files: &[(&str, &str)], pages: TokenStream) -> String {
        let root = TempDir::new().unwrap();
        std::fs::create_dir(root.path().join("locales")).unwrap();
        for (name, subject) in files {
            let text = format!("[mails]\nwelcome = \"{subject}\"\n");
            std::fs::write(root.path().join("locales").join(name), text).unwrap();
        }
        expand(quote!("mails.welcome" #pages), root.path()).to_string()
    }

    #[test]
    fn a_mail_has_a_page_in_each_language_its_subject_is_said_in_and_no_other() {
        let app = [("en.toml", "Welcome"), ("fr.toml", "Bienvenue")];
        assert_eq!(refused(&app, quote!(, "welcome", "en", "fr")), "");
        let said = refused(&app, quote!(, "welcome", "en", "de"));
        for why in [
            "`mails.welcome` is said in `fr`, and the mail has no page in it: write `welcome.fr.html`",
            "`welcome.de.html` is in `de`, which `mails.welcome` is not said in: write it in \
             `locales/de.toml`",
        ] {
            assert!(said.contains(why), "{said}");
        }
        let said = refused(&app, quote!(, "welcome"));
        assert!(said.contains("`welcome.en.html`") && said.contains("`welcome.fr.html`"));
    }

    #[test]
    fn a_variant_reads_the_page_or_the_subject_of_its_language() {
        let app = [("fr.toml", "Bienvenue"), ("fr-CA.toml", "Allô")];
        assert_eq!(refused(&app, quote!(, "welcome", "fr")), "");
        let app = [("fr.toml", "Bienvenue")];
        assert_eq!(refused(&app, quote!(, "welcome", "fr", "fr-CA")), "");
    }

    #[test]
    fn a_subject_breaking_its_line_in_one_language_is_refused_with_its_file() {
        let app = [("en.toml", "Welcome"), ("fr.toml", "Bienvenue\\nà vous")];
        let said = refused(&app, quote!());
        assert!(
            said.contains(
                "the mail's subject holds a control character, `mails.welcome` in `locales/fr.toml`"
            ),
            "{said}"
        );
    }
}
