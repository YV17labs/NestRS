//! The HTML a mail is written in: a template beside it, read, checked and turned into the
//! code writing it as the mail is compiled, so nothing of it is parsed when one is sent.

mod expression;
mod file;
mod html;
mod write;

use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use nest_rs_codegen::snake_case;
use proc_macro2::{Ident, Span, TokenStream};
use quote::quote_spanned;

use file::{File, Read};
use html::Reader;
pub(crate) use write::Known;
use write::Writer;

/// The code of a mail's HTML, an expression, and the names of the fields it reads.
pub(crate) struct Html {
    pub(crate) code: TokenStream,
    pub(crate) read: Vec<String>,
}

/// What opens each mail, up to its title. Outlook draws an image at its size once told how
/// many points an inch holds.
const HEAD: &str = include_str!("head.html");

/// The HTML of `mail`, whose `html` stands at `key`, over the fields it has, `known` and
/// listed in `fields`.
pub(crate) fn html(
    mail: &Ident,
    key: Span,
    known: Vec<Known>,
    fields: String,
) -> syn::Result<Html> {
    let refuse = |said: String| syn::Error::new(key, format!("#[mail] `html`: {said}"));
    let named = mail.to_string();
    let name = snake_case(named.strip_suffix("Mail").unwrap_or(&named)) + ".html";
    let beside = beside(key, &name);
    let file = open(&beside).map_err(|error| {
        let beside = beside.display();
        refuse(format!("`{mail}` is written in `{beside}`: {error}"))
    })?;

    let span = Span::call_site().located_at(key);
    let mut writer = Writer {
        key,
        span,
        fields,
        known,
        read: Vec::new(),
        raw: String::new(),
    };
    let written =
        written(&file, &mut writer).map_err(|refused| syn::Error::new(key, refused.to_string()))?;
    let path = std::path::absolute(&file.path).unwrap_or_default();
    let path = path.display().to_string();
    Ok(Html {
        code: quote_spanned!(span=> {
            // Read by rustc too, so that a change to it builds the mail again.
            const _: &[u8] = ::core::include_bytes!(#path);
            let mut page = ::nest_rs_mail::__private::MailPage::default();
            #written
            page
        }),
        read: writer.read,
    })
}

fn open(path: &Path) -> io::Result<Rc<File>> {
    let text = std::fs::read_to_string(path)?;
    Ok(Rc::new(File {
        path: path.to_owned(),
        text: text.trim_start_matches('\u{feff}').to_owned(),
    }))
}

/// `name` in the folder of the file `key` stands in. An editor names no file: there it is
/// the first one so named in the crate.
fn beside(key: Span, name: &str) -> PathBuf {
    if let Some(file) = key.unwrap().local_file() {
        return file.with_file_name(name);
    }
    let folders = [root().join("src"), root().join("tests")];
    let sought = folders.iter().find_map(|folder| sought(folder, name));
    sought.unwrap_or_else(|| name.into())
}

fn sought(folder: &Path, name: &str) -> Option<PathBuf> {
    let held = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|held| held.path());
    let (folders, files): (Vec<_>, Vec<_>) = held.partition(|path| path.is_dir());
    let is_named = |path: &PathBuf| path.file_name().is_some_and(|known| known == name);
    let file = files.into_iter().find(is_named);
    file.or_else(|| folders.iter().find_map(|folder| sought(folder, name)))
}

/// The crate compiled, from the folder rustc runs in, as it prints a path.
#[expect(
    clippy::disallowed_methods,
    reason = "cargo's own variable, naming the crate being compiled"
)]
fn root() -> PathBuf {
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let here = std::env::current_dir().unwrap_or_default();
    let root = Path::new(&root);
    root.strip_prefix(here).unwrap_or(root).to_owned()
}

fn written(file: &Rc<File>, writer: &mut Writer) -> Read<TokenStream> {
    let file = Rc::clone(file);
    let nodes = Reader { file, at: 0 }.read()?;
    let mut code = quote_spanned!(writer.span=>
        page.raw(#HEAD);
        page.text(&subject);
    );
    writer.raw = "</title>\n</head>\n<body>\n".to_owned();
    code.extend(writer.nodes(&nodes)?);
    writer.raw += "</body>\n</html>\n";
    code.extend(writer.said());
    Ok(code)
}

#[cfg(test)]
mod tests {
    use proc_macro2::TokenTree;
    use quote::quote;

    use super::*;

    /// Every text `code` holds.
    fn said(code: TokenStream) -> String {
        let words = code.into_iter().map(|token| match token {
            TokenTree::Group(group) => said(group.stream()),
            TokenTree::Literal(literal) => syn::parse_str::<syn::LitStr>(&literal.to_string())
                .map_or(String::new(), |it| it.value()),
            _ => String::new(),
        });
        words.collect()
    }

    /// The HTML a mail whose template is `html` says itself, or what it is refused for.
    fn written(html: &str) -> Result<String, String> {
        let span = Span::call_site();
        let mut writer = Writer {
            key: span,
            span,
            fields: "`PostMail`: its one field is `name`".to_owned(),
            known: vec![Known {
                name: "name".to_owned(),
                read: quote!(&mail.name),
            }],
            read: Vec::new(),
            raw: String::new(),
        };
        let file = Rc::new(File {
            path: "src/posts/post.html".into(),
            text: html.to_owned(),
        });
        match super::written(&file, &mut writer) {
            Ok(code) => Ok(said(code)),
            Err(refused) => Err(refused.to_string()),
        }
    }

    #[test]
    fn what_a_template_does_wrong_is_refused_where_it_stands() {
        for (html, said, at) in [
            // Where no value stands.
            ("<p>\n<{{ name }}>", "`<` opens an element", "2:1"),
            ("<p {{ name }}>x</p>", "`<p` is still open here", "1:4"),
            (
                "<p title={{ name }}>x</p>",
                "`title` is written between quotes",
                "1:4",
            ),
            (
                "<p class=\"{{ name }}\">x</p>",
                "`class` holds no value",
                "1:11",
            ),
            (
                "<!--[if mso]>{{ name }}<![endif]-->",
                "a comment Outlook reads holds no value",
                "1:1",
            ),
            (
                "<p title=\"{{ name|safe }}\">x</p>",
                "`safe` writes HTML, which no attribute holds",
                "1:11",
            ),
            // What no client runs, or shows.
            (
                "<script>x</script>",
                "a mail holds no `<script>`: no client runs one",
                "1:1",
            ),
            (
                "<iframe></iframe>",
                "a mail holds no `<iframe>`: no client runs one",
                "1:1",
            ),
            (
                "<section>x</section>",
                "a mail holds no `<section>`, which Gmail",
                "1:1",
            ),
            ("<p onclick=\"x\">x</p>", "`onclick` holds a script", "1:4"),
            (
                "<body>x</body>",
                "the framework writes it around every mail",
                "1:1",
            ),
            (
                "x<!doctype html>",
                "the framework writes it around every mail",
                "1:2",
            ),
            // Where a link goes.
            (
                "<a href=\"/posts\">x</a>",
                "a mail stands on no site",
                "1:10",
            ),
            (
                "<table><tr><td background=\"bg.png\">x</td></tr></table>",
                "a mail stands on no site",
                "1:28",
            ),
            (
                "<a href=\"//acme.test\">x</a>",
                "a mail stands on no site",
                "1:10",
            ),
            (
                "<a href=\"javascript:x\">x</a>",
                "a mail stands on no site",
                "1:10",
            ),
            (
                "<a href=\"JAVASCRIPT:{{ name }}\">x</a>",
                "a mail stands on no site",
                "1:10",
            ),
            // What is open is closed where it was opened.
            (
                "<div>\n  <p>One\n</div>",
                "`<p>` is not closed before `</div>`, line 3",
                "2:3",
            ),
            ("<p>One</p></p>", "`</p>` closes nothing here", "1:11"),
            (
                "<p>One",
                "`<p>` is not closed before the end of the file",
                "1:1",
            ),
            (
                "<p title=\"one>x</p>",
                "`\"` never ends what is opened here",
                "1:10",
            ),
            ("{{ name", "`}}` never ends what is opened here", "1:1"),
            (
                "<p title=\"{{ name\">x</p>",
                "`}}` never ends what is opened here",
                "1:11",
            ),
            ("<p id=\"a\" id=\"b\">x</p>", "`<p` says `id` twice", "1:15"),
            // What is read.
            (
                "<p>{{ nmae }}</p>",
                "`nmae` is no field of `PostMail`: its one field is `name`",
                "1:7",
            ),
            ("{{ name|upper }}", "`safe` is the one filter", "1:4"),
            (
                "{{ name:>10 }}",
                "a number is written with the digits after its point",
                "1:4",
            ),
            (
                "{{ name.len() }}",
                "a field is read here, by its name",
                "1:4",
            ),
            ("{{ na²me }}", "a field is read here, by its name", "1:4"),
            (
                "{{ name.a//b }}",
                "a field is read here, by its name",
                "1:4",
            ),
            (
                "{% if name %}x",
                "a template writes the mail's fields",
                "1:1",
            ),
            (
                "<p title=\"{% if name %}\">x</p>",
                "a template writes the mail's fields",
                "1:11",
            ),
        ] {
            let refused = written(html).expect_err(html);
            let (sentence, place) = refused.split_once('\n').expect("where it stands");
            assert!(sentence.starts_with(said), "{html}: {sentence}");
            let place = place.lines().next().unwrap_or_default().trim_start();
            assert_eq!(place, format!("--> src/posts/post.html:{at}"), "{html}");
        }
    }

    #[test]
    fn a_value_is_a_host_or_a_part_of_one_and_never_adds_to_its_name() {
        let linking = |to: &str| written(&format!("<a href=\"{to}\">x</a>"));
        for to in [
            "{{ name }}",
            "{{ name }}/a/{{ name }}",
            "https://{{ name }}/a",
            "https://{{ name }}.acme.test",
            "https://app{{ name }}.acme.test/",
            "https://www.{{ name }}",
            "https://acme.test:{{ name }}",
            "mailto:a{{ name }}@acme.test",
        ] {
            assert!(linking(to).is_ok(), "{to}");
        }
        for to in [
            "https://acme.test{{ name }}",
            "https://acme.test{{ name }}:80/",
            "https://acme.test{{ name }}{{ name }}/a",
            "https://acme.test%{{ name }}",
            "https://acme.test\n{{ name }}",
            "https:///acme.test{{ name }}",
            "https://me:word@acme.test{{ name }}",
            "https://{{ name }}acme.test",
            "{{ name }}{{ name }}",
        ] {
            let refused = linking(to).expect_err(to);
            assert!(
                refused.starts_with("a value stands against the host here"),
                "{to}: {refused}"
            );
        }
    }

    #[test]
    fn a_refusal_draws_the_line_it_is_about() {
        let refused =
            written("<h1>One</h1>\n<p>Hello {{ nmae }}</p>\n").expect_err("no such field");
        assert_eq!(
            refused,
            "`nmae` is no field of `PostMail`: its one field is `name`\n \
             --> src/posts/post.html:2:13\n  |\n2 | <p>Hello {{ nmae }}</p>\n  |             ^^^^"
        );
    }
}
