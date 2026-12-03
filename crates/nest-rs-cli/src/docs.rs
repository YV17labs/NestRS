//! The documentation this CLI ships: the site's pages, as its release wrote them.

use std::borrow::Cow;

/// The site's pages. `docs/` beside the manifest is a link to them in the
/// repository, and the pages themselves in the published package.
#[derive(rust_embed::RustEmbed)]
#[folder = "docs/"]
struct Docs;

/// Starlight's not-found page: a page of the site, not of the documentation.
const NOT_FOUND: &str = "404";

/// One page: the slug it is named by, and its source as the site holds it.
pub(crate) struct Page {
    pub slug: String,
    pub source: Cow<'static, [u8]>,
}

/// A file's slug: its path without its `.mdx` or `.md` extension, nor a
/// trailing `/index`.
fn slug(file: &str) -> &str {
    let stem = file
        .strip_suffix(".mdx")
        .or_else(|| file.strip_suffix(".md"))
        .unwrap_or(file);
    stem.strip_suffix("/index").unwrap_or(stem)
}

/// Every page, sorted by slug.
pub(crate) fn pages() -> Vec<Page> {
    let mut pages: Vec<Page> = Docs::iter()
        .filter(|file| slug(file) != NOT_FOUND)
        .filter_map(|file| {
            Docs::get(&file).map(|embedded| Page {
                slug: slug(&file).to_owned(),
                source: embedded.data,
            })
        })
        .collect();
    pages.sort_by(|a, b| a.slug.cmp(&b.slug));
    pages
}

/// The page named `slug`.
pub(crate) fn page(slug: &str) -> Option<Page> {
    pages().into_iter().find(|page| page.slug == slug)
}

/// What follows the site's own URL in a link written whole: its path, when a
/// `/` or nothing follows the host.
fn on_site(link: &str) -> Option<&str> {
    let rest = link.strip_prefix(env!("CARGO_PKG_HOMEPAGE").trim_end_matches('/'))?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// The slug a link names: the site's own URL and its fragment dropped, its
/// slashes trimmed, the root `index`.
pub(crate) fn slug_of(link: &str) -> &str {
    let path = link.split('#').next().unwrap_or_default();
    let path = on_site(path).unwrap_or(path);
    match path.trim_matches('/') {
        "" => "index",
        slug => slug,
    }
}

/// The `title:` of a page's frontmatter, one pair of surrounding quotes removed.
pub(crate) fn title(source: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(source).ok()?;
    let mut lines = text.lines();
    if lines.next()? != "---" {
        return None;
    }
    let value = lines
        .take_while(|line| *line != "---")
        .find_map(|line| line.strip_prefix("title:"))?
        .trim();
    let unquoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| {
            value
                .strip_prefix(quote)
                .and_then(|inner| inner.strip_suffix(quote))
        })
        .unwrap_or(value);
    (!unquoted.is_empty()).then_some(unquoted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_reached_by_its_slug() {
        for file in Docs::iter().filter(|file| slug(file) != NOT_FOUND) {
            let shipped = Docs::get(&file).unwrap().data;
            let page = page(slug(&file)).unwrap_or_else(|| panic!("{file}"));
            assert_eq!(page.source, shipped, "{file} is shadowed by another file");
        }
    }

    #[test]
    fn every_page_has_a_title() {
        for page in pages() {
            let title = title(&page.source).unwrap_or_else(|| panic!("{}", page.slug));
            assert!(
                !title.starts_with('|') && !title.starts_with('>'),
                "{}: {title}",
                page.slug
            );
        }
    }

    #[test]
    fn the_site_s_not_found_page_is_no_page() {
        assert!(Docs::iter().any(|file| slug(&file) == NOT_FOUND));
        assert!(page(NOT_FOUND).is_none());
        assert!(pages().iter().all(|page| page.slug != NOT_FOUND));
    }

    #[test]
    fn a_link_names_its_page() {
        assert_eq!(slug_of("/fundamentals/modules/#x"), "fundamentals/modules");
        assert_eq!(slug_of("fundamentals/modules/"), "fundamentals/modules");
        assert_eq!(slug_of("fundamentals/modules"), "fundamentals/modules");
        assert_eq!(slug_of("/"), "index");
        assert_eq!(slug_of(""), "index");
        assert_eq!(slug_of("#top"), "index");
        assert_eq!(slug("cli/index.mdx"), "cli");
        assert_eq!(slug("index.mdx"), "index");
        assert_eq!(slug("404.md"), NOT_FOUND);
    }

    #[test]
    fn a_link_written_as_the_site_s_url_names_its_page() {
        let site = env!("CARGO_PKG_HOMEPAGE");
        assert_eq!(
            slug_of(&format!("{site}/configuration/env-cascade/")),
            "configuration/env-cascade"
        );
        assert_eq!(slug_of(&format!("{site}/cli/#commands")), "cli");
        assert_eq!(slug_of(site), "index");
        assert_eq!(slug_of(&format!("{site}/")), "index");
        assert_eq!(
            slug_of(&format!("{site}.example/cli/")),
            format!("{site}.example/cli")
        );
    }

    #[test]
    fn a_title_is_read_off_the_frontmatter() {
        assert_eq!(title(b"---\ntitle: Plain\n---\n"), Some("Plain"));
        assert_eq!(title(b"---\ntitle: \"Double\"\n---\n"), Some("Double"));
        assert_eq!(title(b"---\ntitle: 'Single'\n---\n"), Some("Single"));
        assert_eq!(
            title(b"---\nhero:\n  title: Nested\ntitle: Top\n---\n"),
            Some("Top")
        );
        assert_eq!(title(b"---\nhero:\n  title: Nested\n---\n"), None);
        assert_eq!(title(b"---\ndescription: x\n---\ntitle: Body\n"), None);
        assert_eq!(title(b"title: No frontmatter\n"), None);
        assert_eq!(title(b"---\ntitle: \n---\n"), None);
    }
}
