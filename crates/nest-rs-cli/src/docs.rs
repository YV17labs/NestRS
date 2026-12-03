//! The documentation this CLI ships: the site's pages, as its release wrote them.

use std::borrow::Cow;

/// The site's pages. `docs/` beside the manifest is a link to them in the
/// repository, and the pages themselves in the published package. Every file of
/// the folder is compiled in; [`slug`] says which are pages.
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

/// A page's slug: its file's path without its `.mdx` or `.md` extension, nor a
/// trailing `/index`. `None` for a file that is no page: the site serves a page
/// at its file's path because each segment of that path is lowercase ASCII
/// letters, digits and `-` (`docs/src/content.config.ts` refuses any other name
/// its loader reads), so a file named otherwise is one the site does not read.
fn slug(file: &str) -> Option<&str> {
    let stem = file
        .strip_suffix(".mdx")
        .or_else(|| file.strip_suffix(".md"))?;
    let named = |segment: &str| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    if !stem.split('/').all(named) {
        return None;
    }
    Some(stem.strip_suffix("/index").unwrap_or(stem))
}

/// Every page, sorted by slug.
pub(crate) fn pages() -> Vec<Page> {
    let mut pages: Vec<Page> = Docs::iter()
        .filter_map(|file| {
            let slug = slug(&file).filter(|slug| *slug != NOT_FOUND)?;
            Docs::get(&file).map(|embedded| Page {
                slug: slug.to_owned(),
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

/// What follows the site's own URL in a link written whole, with its scheme or
/// without: its path, when a `/` or nothing follows the host.
fn on_site(link: &str) -> Option<&str> {
    let site = env!("CARGO_PKG_HOMEPAGE").trim_end_matches('/');
    let host = site.split_once("://").map_or(site, |(_, host)| host);
    let rest = link
        .strip_prefix(site)
        .or_else(|| link.strip_prefix(host))?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// The slug a link names: the site's own URL, with its scheme or without, and
/// its fragment dropped, its slashes trimmed, the root `index`.
pub(crate) fn slug_of(link: &str) -> &str {
    let path = link.split('#').next().unwrap_or_default();
    let path = on_site(path).unwrap_or(path);
    match path.trim_matches('/') {
        "" => "index",
        slug => slug,
    }
}

/// The `title:` of a page's frontmatter, one pair of surrounding quotes
/// removed; none for a block scalar.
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
    // A block scalar's text sits on the lines below its indicator, which this
    // reader does not follow.
    if value.starts_with(['|', '>']) {
        return None;
    }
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
    fn the_site_s_not_found_page_is_no_page() {
        assert!(Docs::iter().any(|file| slug(&file) == Some(NOT_FOUND)));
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
        assert_eq!(slug("cli/index.mdx"), Some("cli"));
        assert_eq!(slug("index.mdx"), Some("index"));
        assert_eq!(slug("404.md"), Some(NOT_FOUND));
    }

    #[test]
    fn a_file_the_site_reads_as_no_page_has_no_slug() {
        assert_eq!(slug("fundamentals/lifecycle.png"), None);
        assert_eq!(slug("fundamentals/_snippet.mdx"), None);
        assert_eq!(slug("_draft.md"), None);
        assert_eq!(slug("fundamentals/modules"), None);
        assert_eq!(
            slug("fundamentals/modules.mdx"),
            Some("fundamentals/modules")
        );
        for file in [
            ".hidden.mdx",
            ".drafts/page.mdx",
            "_partials/page.mdx",
            "upgrading/7.1.mdx",
            "Guides/intro.mdx",
            "guides/my page.mdx",
            "guides/caching.markdown",
            "guides//page.mdx",
            ".md",
        ] {
            assert_eq!(slug(file), None, "{file}");
        }
        assert_eq!(slug("upgrading/7-1.mdx"), Some("upgrading/7-1"));
        assert_eq!(slug("guides/index.md"), Some("guides"));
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
    fn a_link_written_as_the_site_s_host_names_its_page() {
        let site = env!("CARGO_PKG_HOMEPAGE");
        let host = site.split_once("://").unwrap().1.trim_end_matches('/');
        assert_eq!(
            slug_of(&format!("{host}/fundamentals/modules/")),
            "fundamentals/modules"
        );
        assert_eq!(slug_of(&format!("{host}/cli/#commands")), "cli");
        assert_eq!(slug_of(host), "index");
        assert_eq!(slug_of(&format!("{host}/")), "index");
        assert_eq!(
            slug_of(&format!("{host}.example/cli/")),
            format!("{host}.example/cli")
        );
        assert_eq!(
            slug_of(&format!("http://{host}/cli/")),
            format!("http://{host}/cli")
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
        assert_eq!(title(b"---\ntitle: >-\n  Folded\n---\n"), None);
        assert_eq!(title(b"---\ntitle: |\n  Literal\n---\n"), None);
    }
}
