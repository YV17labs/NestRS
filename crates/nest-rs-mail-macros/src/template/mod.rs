//! The HTML a mail is written in: a template beside it, read, checked and turned into the
//! code writing it as the mail is compiled, so nothing of it is parsed when one is sent.

mod css;
mod expression;
mod file;
mod html;
mod outlook;
mod write;

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use nest_rs_codegen::snake_case;
use proc_macro2::{Ident, Span, TokenStream};
use quote::quote_spanned;

use css::Sheet;
use file::{At, File, Refusals};
use html::Reader;
pub(crate) use write::Known;
use write::Writer;

/// A mail's HTML, and the names of the fields it reads.
pub(crate) struct Html {
    /// The name of its page, before the language's.
    pub(crate) stem: String,
    /// The code of each page, an expression, under the language it is written in; one
    /// under none where the mail is in one language.
    pub(crate) pages: Vec<(String, TokenStream)>,
    pub(crate) read: Vec<String>,
    /// Those an `<img>` shows, which are none of the mail's files.
    pub(crate) images: Vec<String>,
}

const DOCTYPE: &str = "<!doctype";

/// What opens each mail, up to its title. Outlook draws an image at its size once told how
/// many points an inch holds.
const HEAD: &str = include_str!("head.html");

/// The HTML of `mail`, whose `html` stands at `key`, over the fields it has, `known` and
/// listed in `fields`: `welcome.html`, or a page in each language it `is_translated` to,
/// `welcome.fr.html`.
pub(crate) fn html(
    mail: &Ident,
    key: Span,
    is_translated: bool,
    known: &[Known],
    fields: &str,
) -> syn::Result<Html> {
    let named = mail.to_string();
    let stem = snake_case(named.strip_suffix("Mail").unwrap_or(&named));
    let span = Span::call_site().located_at(key);
    let refusals = Refusals::default();
    let one = format!("{stem}.html");
    let beside = beside(&root(), key, |name| match is_translated {
        true => language_of(name, &stem).is_some(),
        false => name == one,
    });
    let beside = beside.with_file_name(&one);
    let translated = translations(&beside, &stem);
    if !is_translated && !translated.is_empty() {
        refusals.say(format!(
            "#[mail] `html`: `{mail}` is written in `{}` beside it, and its subject in one \
             language: `subject = t!(…)` says it in each",
            translated.join("`, `")
        ));
    }
    if is_translated && beside.exists() {
        refusals.say(format!(
            "#[mail] `html`: `{one}` names no language, and `{mail}` is written in several: name \
             it by its own, `{stem}.en.html`"
        ));
    }
    let languages = match is_translated {
        true => translated,
        false => vec![String::new()],
    };
    let mut html = Html {
        stem,
        pages: Vec::new(),
        read: Vec::new(),
        images: Vec::new(),
    };
    for language in languages {
        let templates = Templates {
            root: root(),
            language: &language,
            read: RefCell::default(),
        };
        let beside = match language.as_str() {
            "" => beside.clone(),
            language => beside.with_file_name(format!("{}.{language}.html", html.stem)),
        };
        let file = match templates.open(&beside) {
            Ok(file) => file,
            Err(error) => {
                let beside = beside.display();
                refusals.say(format!(
                    "#[mail] `html`: `{mail}` is written in `{beside}`: {error}"
                ));
                continue;
            }
        };
        let mut writer = Writer {
            key,
            span,
            fields,
            known: known.to_vec(),
            read: Vec::new(),
            images: Vec::new(),
            files: Vec::new(),
            raw: String::new(),
            named: 0,
            refusals: &refusals,
        };
        // Nothing where it is refused.
        let page = page(file, &templates, &mut writer);
        let places = writer.places();
        // Read by rustc too, so that a change to one builds the mail again.
        let files = templates.read.take();
        let files = files.iter().map(|path| path.display().to_string());
        let code = quote_spanned!(span=> {
            // A unit constant: one holding the bytes would keep a copy in the library.
            #(const _: () = { let _ = ::core::include_bytes!(#files); };)*
            #places
            let mut page = ::nest_rs_mail::__private::MailPage::default();
            #page
            page
        });
        html.read.append(&mut writer.read);
        html.images.append(&mut writer.images);
        html.pages.push((language, code));
    }
    let mut refused = nest_rs_codegen::Refusals::default();
    for said in refusals.take() {
        refused.push(syn::Error::new(key, said));
    }
    refused.finish()?;
    Ok(html)
}

/// The languages the mail `stem` is written in beside `page`, sorted: `fr` for
/// `welcome.fr.html`.
fn translations(page: &Path, stem: &str) -> Vec<String> {
    let held = page.parent().map(std::fs::read_dir);
    let names = held.into_iter().flatten().flatten().flatten();
    let names = names.filter_map(|held| held.file_name().into_string().ok());
    let languages = names.filter_map(|name| language_of(&name, stem).map(str::to_owned));
    let mut languages: Vec<String> = languages.collect();
    languages.sort_unstable();
    languages
}

/// The language the file `name` holds the page `stem` in, written as a tag is (RFC 5646,
/// 2.1), whatever language it names.
fn language_of<'a>(name: &'a str, stem: &str) -> Option<&'a str> {
    let name = name.strip_prefix(stem)?.strip_prefix('.')?;
    let tag = name.strip_suffix(".html")?;
    let is_subtag = |it: &str| {
        (1..=8).contains(&it.len()) && it.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    let first = tag.split('-').next().unwrap_or_default();
    let is_named = first.len() > 1 && first.bytes().all(|byte| byte.is_ascii_alphabetic());
    (is_named && tag.split('-').all(is_subtag)).then_some(tag)
}

/// The templates on the disk.
struct Templates<'a> {
    /// The crate they are of.
    root: PathBuf,
    /// The one its mail is written in, or nothing.
    language: &'a str,
    /// Each one read, by its whole path.
    read: RefCell<Vec<PathBuf>>,
}

impl Templates<'_> {
    fn open(&self, path: &Path) -> io::Result<Rc<File>> {
        let text = std::fs::read_to_string(path)?;
        let text = text.trim_start_matches('\u{feff}').to_owned();
        self.read.borrow_mut().push(std::path::absolute(path)?);
        let start = text.trim_start().get(..DOCTYPE.len());
        Ok(Rc::new(File {
            path: path.to_owned(),
            is_free: start.is_some_and(|start| start.eq_ignore_ascii_case(DOCTYPE)),
            text,
        }))
    }

    /// The template `name`, one every mail of the crate reads.
    fn shared(&self, name: &str) -> io::Result<Rc<File>> {
        self.find(&self.root.join("src/mails"), name, |path| self.open(path))
    }

    /// The file `name` in `folder`, or a shared one, as `open` reads it: in the mail's
    /// language, then in each wider one, `footer.pt-BR.html` and `footer.pt.html`, then in
    /// none (RFC 4647, 3.4).
    fn find<T>(
        &self,
        folder: &Path,
        name: &str,
        open: impl Fn(&Path) -> io::Result<T>,
    ) -> io::Result<T> {
        let shared = self.root.join("src/mails");
        let (stem, kind) = name.rsplit_once('.').unwrap_or((name, ""));
        let mut language = self.language;
        loop {
            let name = match language {
                "" => name.to_owned(),
                language => format!("{stem}.{language}.{kind}"),
            };
            for folder in [folder, &shared] {
                let is_last = language.is_empty() && folder == shared;
                match open(&folder.join(&name)) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound && !is_last => {}
                    found => return found,
                }
            }
            language = language.rsplit_once('-').map_or("", |(wider, _)| wider);
        }
    }
}

/// A path in the folder of the file `key` stands in. An editor names no file: there it is
/// the first file of the crate at `root` a mail's page `is_named` as.
fn beside(root: &Path, key: Span, is_named: impl Fn(&str) -> bool) -> PathBuf {
    if let Some(file) = key.unwrap().local_file() {
        return file;
    }
    let folders = [root.join("src"), root.join("tests")];
    let sought = folders.iter().find_map(|folder| sought(folder, &is_named));
    sought.unwrap_or_default()
}

fn sought(folder: &Path, is_named: &impl Fn(&str) -> bool) -> Option<PathBuf> {
    let held = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|held| held.path());
    let (folders, files): (Vec<_>, Vec<_>) = held.partition(|path| path.is_dir());
    let is_sought = |path: &PathBuf| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(is_named)
    };
    let file = files.into_iter().find(is_sought);
    file.or_else(|| folders.iter().find_map(|folder| sought(folder, is_named)))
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

/// A template of the framework's own.
fn ours(name: &str, text: &str) -> Rc<File> {
    Rc::new(File {
        path: name.into(),
        text: text.to_owned(),
        is_free: true,
    })
}

/// The code of a page, or nothing where one of its templates cannot be read to its end.
fn page(file: Rc<File>, templates: &Templates<'_>, writer: &mut Writer<'_>) -> Option<TokenStream> {
    let refusals = writer.refusals;
    let is_page = file.is_free;
    let layout = match templates.shared("layout.html") {
        Ok(layout) if layout.is_free && !is_page => {
            refusals.say(At::start(&layout).refused(html::WHOLE));
            return None;
        }
        Ok(layout) => layout,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            ours("layout.html", include_str!("layout.html"))
        }
        Err(error) => {
            let said = format!("the layout around it, `src/mails/layout.html`: {error}");
            refusals.say(At::start(&file).refused(said));
            return None;
        }
    };
    let fields = writer.known.iter().filter_map(|known| known.field.clone());
    let fields: Vec<String> = fields.collect();
    let mut reader = Reader {
        find: &|file, name| templates.find(file.folder(), name, |path| templates.open(path)),
        image: &|file, name| {
            templates.find(file.folder(), name, |path| {
                std::fs::metadata(path).and_then(|_| std::path::absolute(path))
            })
        },
        inner: Vec::new(),
        styles: Vec::new(),
        files: Vec::new(),
        at: 0,
        is_branch: false,
        fields: &fields,
        refusals,
    };
    if is_page {
        let nodes = refusals.kept(reader.read(file))?;
        let mut code = writer.nodes(&nodes);
        code.extend(writer.said());
        return Some(code);
    }
    reader.inner = vec![file, Rc::clone(&layout)];
    // Said of the column too: a client in a browser drops the `<html>`.
    let lang = match templates.language {
        "" => String::new(),
        language => format!(" lang=\"{language}\""),
    };
    let frame = include_str!("frame.html").replace("<div", &format!("<div{lang}"));
    let nodes = refusals.kept(reader.read(ours("frame.html", &frame)));
    if nodes.is_some() && !reader.inner.is_empty() {
        let said = "a layout writes `{{ content }}` once, where each mail stands";
        refusals.say(At::start(&layout).refused(said));
    }
    let mut sheet = Sheet::new(refusals);
    let base = At::whole(&ours("base.css", include_str!("base.css")));
    sheet.read(&css::plain(&base, refusals), "");
    // The mail's stand over its layout's, wherever the layout writes its own.
    reader.styles.sort_by_key(|(depth, _)| *depth);
    for (_, style) in &reader.styles {
        sheet.read(style, "");
    }
    let mut nodes = nodes?;
    sheet.dress(&mut nodes, &mut Vec::new());
    outlook::tell(&mut nodes);

    let head = HEAD.replace("<html", &format!("<html{lang}"));
    let mut code = quote_spanned!(writer.span=>
        page.raw(#head);
        page.text(&subject);
    );
    let head = match sheet.head() {
        nothing if nothing.is_empty() => "</title>\n</head>\n".to_owned(),
        head => format!("</title>\n<style>\n{head}</style>\n</head>\n"),
    };
    writer.raw = head;
    code.extend(writer.nodes(&nodes));
    writer.raw += "</html>\n";
    code.extend(writer.said());
    Some(code)
}

#[cfg(test)]
mod tests {
    use proc_macro2::TokenTree;
    use quote::quote;

    use super::*;

    /// A crate of its own, `files` in it, its mail `src/posts/post.html` in a language.
    struct Crate(tempfile::TempDir, &'static str);

    impl Crate {
        fn holding(files: &[(&str, &str)]) -> Self {
            let root = tempfile::tempdir().expect("a folder");
            for (path, text) in files {
                let path = root.path().join(path);
                std::fs::create_dir_all(path.parent().expect("a folder")).expect("made");
                std::fs::write(path, text).expect("written");
            }
            Self(root, "")
        }

        /// The HTML its mail says itself, or what it is refused for.
        fn written(&self) -> Result<String, String> {
            let templates = Templates {
                root: self.0.path().to_owned(),
                language: self.1,
                read: RefCell::default(),
            };
            let span = Span::call_site();
            let refusals = Refusals::default();
            let mut writer = Writer {
                key: span,
                span,
                fields: "`PostMail`: its one field is `name`",
                known: vec![Known {
                    names: vec!["name".to_owned()],
                    read: quote!(&mail.name),
                    field: Some("name".to_owned()),
                }],
                read: Vec::new(),
                images: Vec::new(),
                files: Vec::new(),
                raw: String::new(),
                named: 0,
                refusals: &refusals,
            };
            let file = templates.open(&self.0.path().join("src/posts/post.html"));
            let page = page(file.expect("a template"), &templates, &mut writer);
            let refused = refusals.take().join("\n\n");
            if !refused.is_empty() {
                let root = format!("{}/", self.0.path().display());
                return Err(refused.replace(&root, ""));
            }
            Ok(page.map(said).expect("a page, or what is refused of it"))
        }
    }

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

    fn written(html: &str) -> Result<String, String> {
        Crate::holding(&[("src/posts/post.html", html)]).written()
    }

    #[test]
    fn what_a_template_does_wrong_is_refused_where_it_stands() {
        for (html, said, at) in [
            // Where no value stands.
            ("<p>x</p>\n<{{ name }}>", "`<` opens an element", "2:1"),
            ("<p {{ name }}>x</p>", "`<p` is still open here", "1:4"),
            (
                "<p title={{ name }}>x</p>",
                "`title` is written between quotes",
                "1:4",
            ),
            (
                "<p style=\"color: {{ name }}\">x</p>",
                "`style` holds no value",
                "1:18",
            ),
            (
                "<p class=\"{{ name }}\">x</p>",
                "`class` holds no value",
                "1:11",
            ),
            (
                "<style>\np { color: {{ name }}; }</style>",
                "a style holds no value",
                "2:12",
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
            (
                "<img alt=\"x\" width=\"9\" src=\"img/x.png\">",
                "an image beside this template, or in `src/mails`, is named here, a PNG",
                "1:29",
            ),
            (
                "<img alt=\"x\" width=\"9\">",
                "this image has no `src`, which names it",
                "1:1",
            ),
            (
                "<img src=\"https://a.test/x.png\" srcset=\"x2.png 2x\" alt=\"x\" width=\"9\">",
                "no mail client reads `srcset`",
                "1:33",
            ),
            (
                "<img src=\"x.png\" alt=\"x\" width=\"9\">",
                "an image beside this template, or in `src/mails`, is named here: No such file",
                "1:11",
            ),
            (
                "<img src=\"https://acme.test/x.png\" width=\"9\">",
                "this image has no `alt`, which says what it shows",
                "1:1",
            ),
            (
                "<img src=\"https://acme.test/x.png\" alt=\"\">",
                "this image has no `width`, which holds it to its size",
                "1:1",
            ),
            (
                "<img src=\"cid:logo.png\" alt=\"x\" width=\"9\">",
                "an image beside this template, or in `src/mails`, is named here, a PNG",
                "1:11",
            ),
            (
                "<img src=\"data:image/png;base64,AA\" alt=\"x\" width=\"9\">",
                "an image beside this template, or in `src/mails`, is named here, a PNG",
                "1:11",
            ),
            (
                "<img src=\"img-{{ name }}.png\" alt=\"x\" width=\"9\">",
                "no value names an image beside this template",
                "1:11",
            ),
            (
                "<img src=\"cid:{{ name }}\" alt=\"x\" width=\"9\">",
                "no value names an image beside this template",
                "1:11",
            ),
            (
                "<img src=\"{{ asset('logo.png') }}\" alt=\"x\" width=\"9\">",
                "an image beside the template is shown by its name",
                "1:11",
            ),
            (
                "<img src=\"{{ $message->embed($path) }}\" alt=\"x\" width=\"9\">",
                "an image beside the template is shown by its name",
                "1:11",
            ),
            (
                "<img src=\"https://acme.test/x.png\" alt=x width=\"9\">",
                "`alt` is written between quotes",
                "1:36",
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
                "x<style>",
                "`</style>` never ends what is opened here",
                "1:2",
            ),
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
            // What is asked, and what is gone over.
            (
                "{% if name and nmae %}{% endif %}",
                "`nmae` is no field",
                "1:16",
            ),
            (
                "{% if name > %}{% endif %}",
                "an `{% if %}` asks a field",
                "1:13",
            ),
            (
                "{% if name.len() > 1 %}{% endif %}",
                "an `{% if %}` asks a field",
                "1:15",
            ),
            (
                "{% if name && name %}{% endif %}",
                "an `{% if %}` asks a field",
                "1:12",
            ),
            (
                "{% if (name %}{% endif %}",
                "an `{% if %}` asks a field",
                "1:12",
            ),
            (
                "{% if name == 'x %}{% endif %}",
                "an `{% if %}` asks a field",
                "1:15",
            ),
            (
                "{% if 'x' %}{% endif %}",
                "an `{% if %}` asks a field",
                "1:10",
            ),
            (
                "{% for (a, b) in name %}{% endfor %}",
                "a loop is written",
                "1:8",
            ),
            (
                "{% for a in name.b() %}{% endfor %}",
                "a field is read here",
                "1:13",
            ),
            (
                "{% if name %}<p>",
                "`<p>` is not closed before the end",
                "1:14",
            ),
            (
                "{% if name %}",
                "`{% if name %}` is not closed before the end",
                "1:1",
            ),
            (
                "<p>{% if name %}</p>{% endif %}",
                "`{% if name %}` is not closed before `</p>`, line 1",
                "1:4",
            ),
            (
                "{% unless name %}",
                "`{% unless name %}` closes nothing here",
                "1:1",
            ),
            (
                "{%{ if name %}x{% endif %}",
                "`{%{ if name %}` closes nothing here",
                "1:1",
            ),
            (
                "{% include \"x.html\" %}",
                "a template beside this one, or in `src/mails`",
                "1:12",
            ),
            (
                "{% include \"post.html\" %}",
                "this template would include itself",
                "1:12",
            ),
            // What another engine writes.
            (
                "{{#if name}}x",
                "a condition is written `{% if note %}",
                "1:1",
            ),
            (
                "{{#each names}}x",
                "a loop is written `{% for post in posts %}",
                "1:1",
            ),
            ("x{{/if}}", "a condition ends with `{% endif %}`", "1:2"),
            (
                "{{{ name }}}",
                "HTML the app made is written `{{ body|safe }}`",
                "1:1",
            ),
            (
                "{!! $name !!}",
                "HTML the app made is written `{{ body|safe }}`",
                "1:1",
            ),
            (
                "{{> footer}}",
                "another template is written `{% include",
                "1:1",
            ),
            ("{{!-- x --}}", "a note is written `{# a note #}`", "1:1"),
            ("{{- name -}}", "a tag is written without a dash", "1:1"),
            ("{{ name -}}", "a tag is written without a dash", "1:1"),
            (
                "<p title=\"{{- name }}\">x</p>",
                "a tag is written without a dash",
                "1:11",
            ),
            (
                "<p title=\"{{{ name }}}\">x</p>",
                "HTML the app made is written `{{ body|safe }}`",
                "1:11",
            ),
            (
                "{%- if name %}x{% elif name %}y{% endif %}",
                "a tag is written without a dash",
                "1:1",
            ),
            (
                "{% extends \"a.html\" %}",
                "a mail stands in the layout",
                "1:1",
            ),
            ("{% block a %}x", "a mail stands in the layout", "1:1"),
            (
                "{% set a = 1 %}",
                "what is worked out is another field",
                "1:1",
            ),
            (
                "x @if ($name) y",
                "a condition is written `{% if note %}",
                "1:3",
            ),
            (
                "@foreach($a as $b)",
                "a loop is written `{% for post in posts %}",
                "1:1",
            ),
            (
                "{% if name %}x{% else if name %}y{% else %}z{% endif %}",
                "another condition is written `{% elif count > 1 %}`",
                "1:15",
            ),
            (
                "{% if name %}x{% elsif name %}y{% endif %}",
                "another condition is written `{% elif count > 1 %}`",
                "1:15",
            ),
            (
                "{% for a in name %}x{% else x %}y{% endfor %}",
                "another condition is written `{% elif count > 1 %}`",
                "1:21",
            ),
            (
                "<p className=\"small\">x</p>",
                "HTML's own word is `class`",
                "1:4",
            ),
            (
                "{% trans %}Hello",
                "a mail is written whole in each language",
                "1:1",
            ),
            ("Hi {name}", "`{name}` is sent as these words", "1:4"),
            (
                "<a href=\"https://a.test/{ name:.2 }\">x</a>",
                "`{ name:.2 }` is sent as these words",
                "1:25",
            ),
            // What is sent, and was not meant to be.
            (
                "<!--[if mso]>{# a note #}<![endif]-->",
                "a comment Outlook reads holds no value",
                "1:1",
            ),
            (
                "<p title=\"{# a note #}\">x</p>",
                "a tag or a note stands around an element",
                "1:11",
            ),
            (
                "{% include \"footer\" %}",
                "a template beside this one, or in `src/mails`, is named here",
                "1:12",
            ),
            (
                "<a href=\"https:///acme.test\">x</a>",
                "a mail stands on no site",
                "1:10",
            ),
            // Styles.
            (
                "<p class=\"buton\">x</p>",
                "no style is written for the class `buton`",
                "1:11",
            ),
            (
                "<style>p:first-child { color: red }</style>",
                "`p:first-child` is more than a style of a mail names",
                "1:8",
            ),
            (
                "<style>p > b { color: red }</style>",
                "`>` is more than a style of a mail names",
                "1:8",
            ),
            (
                "<style>p { display: flex }</style>",
                "Gmail, Outlook or Yahoo reads no `display: flex`",
                "1:12",
            ),
            (
                "<p style=\"position: absolute\">x</p>",
                "Gmail, Outlook or Yahoo reads no `position`",
                "1:11",
            ),
            (
                "<p style=\"overflow-wrap: anywhere\">x</p>",
                "Gmail, Outlook or Yahoo reads no `overflow-wrap`",
                "1:11",
            ),
            (
                "<style>p { background: url( 'bg.png') }</style>",
                "a mail stands on no site",
                "1:12",
            ),
            (
                "<style>p { color }</style>",
                "a style is written `property: value;`",
                "1:12",
            ),
            (
                "<style>p { color: var(--ink) }</style><p>x</p>",
                "no `:root` gives `--ink` a value",
                "1:12",
            ),
            (
                "<style>:root { --a: var(--b); --b: var(--a) }\np { color: var(--a) }</style><p>x</p>",
                "no `:root` gives `--a` a value",
                "2:5",
            ),
            (
                "<style>@media (prefers-color-scheme: dark) { p { --ink: red } }</style>",
                "Gmail, Outlook or Yahoo reads no `--ink`",
                "1:50",
            ),
            (
                "<style media=\"print\">p { color: red }</style>",
                "a `<style>` says all it does between its tags",
                "1:15",
            ),
            (
                "{% if name %}<style>p { color: red }</style>{% endif %}",
                "a `<style>` holds for the whole mail",
                "1:14",
            ),
            (
                "<style>p color: red</style>",
                "a rule says what it sets between braces",
                "1:8",
            ),
        ] {
            let refused = written(html).expect_err(html);
            let (sentence, place) = refused.split_once('\n').expect("where it stands");
            assert!(sentence.starts_with(said), "{html}: {sentence}");
            let place = place.lines().next().unwrap_or_default().trim_start();
            assert_eq!(place, format!("--> src/posts/post.html:{at}"), "{html}");
            assert_eq!(refused.matches("--> ").count(), 1, "alone: {refused}");
        }
    }

    /// Whatever its name ends with, an image is what it holds.
    #[test]
    fn an_image_is_told_by_what_it_holds() {
        let show = |name: &str, holds: &[u8]| {
            let html = format!("<img src=\"{name}\" alt=\"x\" width=\"9\">");
            let held = Crate::holding(&[("src/posts/post.html", &html)]);
            std::fs::write(held.0.path().join("src/posts").join(name), holds).expect("written");
            held.written()
        };
        for holds in [&b"\x89PNG\r\n\x1a\n"[..], b"\xff\xd8\xff\xe0", b"GIF89a"] {
            show("logo.webp", holds).expect("an image");
        }
        for (holds, is) in [
            (&b""[..], "an empty file"),
            (b"RIFF\0\0\0\0WEBPVP8 ", "a WebP"),
            (b"<svg/>", "an SVG, or another text"),
            (b"BM", "no such image"),
        ] {
            let refused = show("logo.png", holds).expect_err(is);
            let said = format!("`logo.png` leads to {is}: every client shows");
            assert!(refused.contains(&said), "{refused}");
        }
    }

    #[test]
    fn a_template_s_mistakes_are_said_at_once() {
        let refused = written(
            "<style>p { float: left; color: var(--ink) } a > .b { color: red } p { flex: 1 }</style>\n\
             <section onclick=\"x\" lang=en title={{ name }}>{{ nmae }}{{ name|upper }}</section>\n\
             <script>if (a < b) { '</p>' }</script><p class=\"b buton\" class=\"c\">Hello {name}</p>\n\
             {% if name + 1 %}{{ name }}{% else if name %}{{ nmae }}{% endif %}\n\
             {% for row in rows() %}{{ row.a }}{% endfor %}{% include \"none.html\" %}\n\
             <a href=\"/a\" title=\"{{ name.a() }}\">x</a><img src=\"x.webp\">",
        );
        let refused = refused.expect_err("all it does wrong");
        let said = refused
            .split("\n\n")
            .map(|one| one.split(['\n', ':']).next().unwrap_or_default());
        assert_eq!(
            said.collect::<Vec<_>>(),
            [
                "a mail holds no `<section>`, which Gmail, Outlook or Yahoo drops, its style with it",
                "`onclick` holds a script, which no mail client runs",
                "`lang` is written between quotes, `lang=\"…\"`",
                "`title` is written between quotes, `title=\"…\"`",
                "`safe` is the one filter, for HTML the app made",
                "a mail holds no `<script>`",
                "`<p` says `class` twice",
                "`{name}` is sent as these words",
                "an `{% if %}` asks a field, compared or not, `count > 1`, under `not`, `and` and `or`",
                "another condition is written `{% elif count > 1 %}`",
                "a field is read here, by its name",
                "a template beside this one, or in `src/mails`, is named here, `footer.html`",
                "a field is read here, by its name",
                "an image beside this template, or in `src/mails`, is named here",
                "this image has no `alt`, which says what it shows, to a reader shown no image and \
                 in the mail's text",
                "this image has no `width`, which holds it to its size, or Outlook shows every \
                 pixel of it",
                "Gmail, Outlook or Yahoo reads no `float`",
                "`>` is more than a style of a mail names",
                "Gmail, Outlook or Yahoo reads no `flex`",
                "no style is written for the class `buton`",
                "no `",
                "`nmae` is no field of `PostMail`",
                "a mail stands on no site",
            ]
        );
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
            "https://acme.test&#39;{{ name }}/a",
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

    #[test]
    fn a_style_is_written_on_what_it_names() {
        let own = "<style>\
            /* { A comment } */ .a { color: red } p { color: blue; margin: 1px } #x { color: green }\
            .b .a { color: gold } .c.a { color: teal } .i { color: pink !important }\
            :root { --text: var(--ink); --ink: navy } .v { color: var(--text) }</style>";
        for (html, said) in [
            // The sheet of the framework stands under the mail's.
            ("<b class=\"a\">x</b>", "<b style=\"color:red\">"),
            ("<p>x</p>", "color:blue;margin:1px\">x</p>"),
            // What wins: a class over an element, an id over both, what the element says
            // over all, and what is important over that.
            ("<p class=\"a\">x</p>", "margin:1px;color:red\">x</p>"),
            (
                "<b id=\"x\" class=\"a\">x</b>",
                "<b id=\"x\" style=\"color:green\">",
            ),
            (
                "<b class=\"a\" style=\"color: black\">x</b>",
                "<b style=\"color:black\">",
            ),
            (
                "<b class=\"i\" style=\"color: black\">x</b>",
                "<b style=\"color:pink\">",
            ),
            // What stands in another, and what is two at once.
            (
                "<div class=\"b\"><i><b class=\"a\">x</b></i></div>",
                "<b style=\"color:gold\">",
            ),
            ("<b class=\"a c\">x</b>", "<b style=\"color:teal\">"),
            ("<b class=\"v\">x</b>", "<b style=\"color:navy\">"),
            (
                "<b style=\"color: var(--no, rgb(1, 2, 3)) \">x</b>",
                "<b style=\"color:rgb(1, 2, 3)\">",
            ),
            (
                "<b style=\"color: var(--ink, red)\">x</b>",
                "<b style=\"color:navy\">",
            ),
            (
                "<b style=\"font-family: &quot;A &amp; B&quot;; color: red\">x</b>",
                "<b style=\"font-family:'A &amp; B';color:red\">",
            ),
            (
                "<address style=\"word-wrap: break-word\">x</address>",
                "<address style=\"word-wrap:break-word\">",
            ),
            // What a cell says itself is left to it, and stands over the sheet.
            (
                "<table class=\"table\"><tr><th align=\"center\">x</th></tr></table>",
                "<th align=\"center\" style=\"font-family:'Segoe UI', Roboto, Helvetica, Arial, \
                 sans-serif;line-height:1.5;vertical-align:top;padding:8px;",
            ),
            (
                "<table><tr><td valign=\"middle\">x</td></tr></table>",
                "line-height:1.5;color:#3f3f46\">x</td>",
            ),
            (
                "<table><tr><th align=\"right\" style=\"text-align: left\">x</th></tr></table>",
                "text-align:left\">x</th>",
            ),
        ] {
            let page = written(&format!("{own}{html}")).expect(html);
            assert!(page.contains(said), "{html}: {page}");
            assert!(!page.contains(" class=\"a"), "{html}: {page}");
        }
    }

    #[test]
    fn what_no_element_says_stays_in_the_head() {
        let page = written(
            "<style>.a:hover { color: red } @media (max-width: 9px) { .a { color: blue } }</style>\
             <b class=\"a small\">x</b>",
        );
        let page = page.expect("a page");
        assert!(page.contains(".a:hover{color:red !important;}\n"), "{page}");
        assert!(
            page.contains("@media (max-width: 9px){.a{color:blue !important;}}\n"),
            "{page}"
        );
        assert!(
            page.contains("<b class=\"a\" style=\"font-size:13px;color:#52525b\">"),
            "{page}"
        );
    }

    #[test]
    fn outlook_pads_a_cell_around_a_block_and_spaces_around_a_link_s_words() {
        let page = written(
            "<div class=\"panel\" align=\"right\">x</div><a class=\"button\" href=\"https://acme.test\">Go</a>",
        );
        let page = page.expect("a page");
        // Every other client is shown the block, and Outlook the cell alone.
        const SAYS: &str =
            "padding:16px 16px 8px;background-color:#f4f4f5;border-left:4px solid #2563eb";
        let panel = format!(
            "border=\"0\" style=\"margin:0 0 16px\"><tr><td valign=\"top\" align=\"right\" style=\"{SAYS}\"><![endif]-->\
             <!--[if !mso]><!--><div align=\"right\" style=\"margin:0 0 16px;{SAYS}\"><!--<![endif]-->x\
             <!--[if !mso]><!--></div><!--<![endif]--><!--[if mso]></td></tr></table><![endif]-->"
        );
        assert!(page.contains(&panel), "{page}");
        let space = "mso-font-width:400%;mso-text-raise:18pt\" hidden>&#8202;&#8202;&#8202;</i><![endif]-->Go<!--[if mso]>";
        assert!(page.contains(space), "{page}");
        // It says the way and the language its words are read in too, a value included.
        let page = written("<div class=\"panel\" lang=\"ar\" dir=\"{{ name }}\">x</div>");
        let page = page.expect("a page");
        const READ: &str = " dir=\"\" lang=\"ar\" style=\"margin:0 0 16px\"><tr>";
        assert!(page.contains(READ), "{page}");
        // What is no block of its own line is left as it is.
        let badge = "<div style=\"display:inline-block;padding:4px\">New</div>";
        let page = written(badge).expect("a page");
        assert!(page.contains(badge), "{page}");
    }

    #[test]
    fn a_layout_stands_around_the_mails_of_its_crate() {
        let files = |layout| {
            Crate::holding(&[
                (
                    "src/posts/post.html",
                    "<style>p { color: red }</style><p>One</p>",
                ),
                ("src/mails/layout.html", layout),
            ])
        };
        let page = files(
            "<b>Acme</b>{{ content }}<i>End</i><style>p { color: blue } b { color: blue }</style>",
        );
        let page = page.written().expect("a page");
        assert!(!page.contains("class=\"card\""), "{page}");
        // The mail's own style stands over its layout's.
        assert!(
            page.contains("<b style=\"color:blue\">Acme</b><p"),
            "{page}"
        );
        assert!(page.contains("color:red\">One</p><i>End</i>"), "{page}");
        let refused = files("<b>Acme</b>").written().expect_err("no content");
        assert!(
            refused.starts_with("a layout writes `{{ content }}` once"),
            "{refused}"
        );
        assert!(
            refused.contains("--> src/mails/layout.html:1:1"),
            "{refused}"
        );
    }

    #[test]
    fn a_whole_page_stands_in_no_other() {
        const PAGE: &str = "<!doctype html><html><body>{{ content }}</body></html>";
        let of = |post, layout| {
            let files = [
                ("src/posts/post.html", post),
                ("src/mails/layout.html", layout),
            ];
            let files = [&files[..], &[("src/mails/page.html", PAGE)]].concat();
            Crate::holding(&files).written()
        };
        for (post, layout, at) in [
            ("x", PAGE, "src/mails/layout.html:1:1"),
            (
                "{% include \"page.html\" %}",
                "{{ content }}",
                "src/posts/post.html:1:12",
            ),
            (
                "<!doctype html>{% include \"page.html\" %}",
                "{{ content }}",
                "src/posts/post.html:1:27",
            ),
        ] {
            let refused = of(post, layout).expect_err(post);
            assert!(
                refused.starts_with("a whole page, `<!doctype html>` first"),
                "{refused}"
            );
            assert!(refused.contains(at), "{refused}");
        }
        // What stands in a page of its own is written as freely as it is.
        let part = "<style>.a { display: grid }</style><main class=\"a\">x</main>";
        let page = Crate::holding(&[
            (
                "src/posts/post.html",
                "<!doctype html>{% include \"part.html\" %}",
            ),
            ("src/posts/part.html", part),
        ]);
        assert_eq!(
            page.written().as_deref(),
            Ok(format!("<!doctype html>{part}").as_str())
        );
    }

    #[test]
    fn what_a_mail_reads_is_read_in_its_language_or_the_next_wider() {
        let mut held = Crate::holding(&[
            (
                "src/posts/post.html",
                "{% include \"one.html\" %}{% include \"two.html\" %}{% include \"three.html\" %}\
                 <img src=\"logo.gif\" alt=\"\" width=\"9\">",
            ),
            ("src/posts/logo.gif", "GIF89a"),
            ("src/mails/logo.pt.gif", "GIF89a"),
            ("src/posts/one.html", "one, "),
            ("src/mails/one.pt-BR.html", "um, "),
            ("src/posts/two.html", "two, "),
            ("src/mails/two.html", "every mail's, "),
            ("src/posts/two.pt.html", "dois, "),
            ("src/posts/three.html", "three"),
            ("src/mails/layout.html", "en: {{ content }}"),
            ("src/mails/layout.pt.html", "pt: {{ content }}"),
        ]);
        for (language, said) in [
            ("", "en: one, two, three"),
            ("fr", "en: one, two, three"),
            ("pt", "pt: one, dois, three"),
            ("pt-BR", "pt: um, dois, three"),
        ] {
            held.1 = language;
            let page = held.written().expect(language);
            assert!(page.contains(said), "{language}: {page}");
            let is_shown = |logo| page.contains(&format!("/src/{logo}.gif"));
            let is_translated = language.starts_with("pt");
            assert_eq!(
                (is_shown("posts/logo"), is_shown("mails/logo.pt")),
                (!is_translated, is_translated),
                "{language}: {page}"
            );
            let says = format!(" lang=\"{language}\"");
            let times = if language.is_empty() { 0 } else { 2 };
            assert_eq!(page.matches(&says).count(), times, "{language}: {page}");
        }
    }
}
