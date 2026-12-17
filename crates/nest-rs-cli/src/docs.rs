//! The documentation this CLI ships: the site's pages, as its release wrote them.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::error::{CliError, CliResult};

/// The site's pages. `docs/` beside the manifest is a link to them in the
/// repository, and the pages themselves in the published package. Every file of
/// the folder is compiled in; [`slug`] says which are pages.
#[derive(rust_embed::RustEmbed)]
#[folder = "docs/"]
struct Docs;

/// Starlight's not-found page: a page of the site, not of the documentation.
const NOT_FOUND: &str = "404";

/// The slug every upgrade guide starts with: `upgrading` alone, or followed by
/// `-` and a name (`upgrading-unreleased`).
const UPGRADE_GUIDE_PREFIX: &str = "upgrading";

/// The site's redirect tables, old route to live route, one file per section:
/// `docs-redirects/` beside the manifest links `docs/src/redirects/`, whose
/// build holds each side to a route's shape and each entry to its section's
/// table, refuses a page at a redirected route and a redirect to a route
/// nothing stands at. A chain that loops passes it, and names no page here.
/// Every file of the folder is compiled in; [`section`] says which are tables.
#[derive(rust_embed::RustEmbed)]
#[folder = "docs-redirects/"]
struct Redirects;

/// One page: the slug it is named by, and its source as the site holds it.
pub(crate) struct Page {
    pub slug: String,
    pub source: Cow<'static, [u8]>,
}

/// A page's slug: its file's path without its `.mdx` or `.md` extension, nor a
/// trailing `/index`. `None` for a file that is no page: the site serves a page
/// at its file's path because each segment of that path is lowercase ASCII
/// letters, digits and `-`, so a file named otherwise is an asset, one the
/// site's loader skips (a name led by `_` or `.`), or one on which `pageIds`
/// (`docs/src/pages.mjs`) refuses the build.
fn slug(file: &str) -> Option<&str> {
    let stem = file
        .strip_suffix(".mdx")
        .or_else(|| file.strip_suffix(".md"))?;
    if !stem.split('/').all(is_route_segment) {
        return None;
    }
    Some(stem.strip_suffix("/index").unwrap_or(stem))
}

/// Whether `segment` is one the site serves a page under: lowercase ASCII
/// letters, digits and `-`, at least one.
fn is_route_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// A redirect table's section: its file's name without `.json`. `None` for a
/// file that is no table: the site reads one from a file of the folder itself
/// named `<section>.json`, a route's segment, skips a name led by `.` and
/// refuses the build on any other (`tablesIn`, `docs/src/redirects.mjs`).
fn section(file: &str) -> Option<&str> {
    file.strip_suffix(".json")
        .filter(|section| is_route_segment(section))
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

/// The page this CLI holds under `slug`.
fn held(slug: &str) -> Option<Page> {
    pages().into_iter().find(|page| page.slug == slug)
}

/// The redirect table `name` holds, `table`, as slugs, each side read as a
/// link names it.
pub(crate) fn redirects_of(name: &str, table: &[u8]) -> CliResult<BTreeMap<String, String>> {
    let routes: BTreeMap<String, String> = serde_json::from_slice(table).map_err(|error| {
        CliError::Anyhow(anyhow::anyhow!(
            "the redirect table {name} this CLI was built with does not parse: line {}, column {}",
            error.line(),
            error.column()
        ))
    })?;
    Ok(routes
        .iter()
        .map(|(from, to)| (slug_of(from).to_owned(), slug_of(to).to_owned()))
        .collect())
}

/// Every redirect this CLI was built with.
fn redirects() -> CliResult<BTreeMap<String, String>> {
    redirects_in(
        Redirects::iter()
            .filter_map(|file| Redirects::get(&file).map(|embedded| (file, embedded.data))),
    )
}

/// The redirects `files` hold, each a file of the tables' folder and its
/// bytes: the tables among them ([`section`]) joined, any other file left
/// unread. The site files a route in the one table named for its first
/// segment, so no two tables name one route.
fn redirects_in<N: AsRef<str>, T: AsRef<[u8]>>(
    files: impl IntoIterator<Item = (N, T)>,
) -> CliResult<BTreeMap<String, String>> {
    let mut redirects = BTreeMap::new();
    for (file, table) in files {
        let file = file.as_ref();
        if section(file).is_some() {
            redirects.extend(redirects_of(file, table.as_ref())?);
        }
    }
    Ok(redirects)
}

/// Where the site sends `slug`: the end of its chain of redirects, followed as
/// a browser follows it. None for a slug no redirect names, and for a chain
/// that never ends.
fn destination<'a>(redirects: &'a BTreeMap<String, String>, slug: &str) -> Option<&'a str> {
    let mut at = redirects.get(slug)?;
    for _ in 1..redirects.len() {
        match redirects.get(at) {
            Some(next) => at = next,
            None => break,
        }
    }
    (!redirects.contains_key(at)).then_some(at.as_str())
}

/// The page `slug` names: its own, else the one the site redirects that route
/// to.
pub(crate) fn page(slug: &str) -> CliResult<Option<Page>> {
    page_by(redirects, slug)
}

/// The page `slug` names under the redirects `tables` answers, asked only when
/// `slug` names no page.
pub(crate) fn page_by(
    tables: impl FnOnce() -> CliResult<BTreeMap<String, String>>,
    slug: &str,
) -> CliResult<Option<Page>> {
    if let Some(page) = held(slug) {
        return Ok(Some(page));
    }
    Ok(destination(&tables()?, slug).and_then(held))
}

/// Whether `slug` names an upgrade guide, the one kind of page written for a
/// project on an earlier line than its own: `upgrading`, or `upgrading-<name>`.
pub(crate) fn is_upgrade_guide(slug: &str) -> bool {
    slug.strip_prefix(UPGRADE_GUIDE_PREFIX)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

/// The upgrade guides this CLI holds, by slug, sorted.
pub(crate) fn upgrade_guides() -> Vec<String> {
    pages()
        .into_iter()
        .map(|page| page.slug)
        .filter(|slug| is_upgrade_guide(slug))
        .collect()
}

/// The site's URL and its host, the two ways a link names the site, with its
/// scheme and without: `homepage` less the slash it may end with, and what
/// follows its `://`.
pub(crate) fn site_and_host(homepage: &str) -> (&str, &str) {
    let site = homepage.trim_end_matches('/');
    (site, site.split_once("://").map_or(site, |(_, host)| host))
}

/// `text` less `prefix` where it starts with it, ASCII case aside: a URL's
/// scheme and host are case-insensitive (RFC 3986 section 6.2.2.1), its path is
/// not.
fn strip_prefix_ignore_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let (head, rest) = text.split_at_checked(prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(rest)
}

/// What follows the site's own URL in a link written whole, with its scheme or
/// without: its path, when a `/` or nothing follows the host.
fn on_site(link: &str) -> Option<&str> {
    on_site_of(env!("CARGO_PKG_HOMEPAGE"), link)
}

/// [`on_site`], for the site a manifest names `homepage`.
fn on_site_of<'a>(homepage: &str, link: &'a str) -> Option<&'a str> {
    let (site, host) = site_and_host(homepage);
    let rest = strip_prefix_ignore_ascii_case(link, site)
        .or_else(|| strip_prefix_ignore_ascii_case(link, host))?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// Whether the characters `nearest` yields, read away from a host, make it
/// part of a longer host's name: a letter, a digit or `-` touching it, or a
/// `.` with one of those beyond it (RFC 1123 section 2.1).
#[cfg(test)]
fn extends_a_host(mut nearest: impl Iterator<Item = char>) -> bool {
    let names = |c: char| c.is_ascii_alphanumeric() || c == '-';
    match nearest.next() {
        Some('.') => nearest.next().is_some_and(names),
        Some(c) => names(c),
        None => false,
    }
}

/// Whether `c` ends a link written in text: ASCII whitespace, `"`, `<` or `>`
/// (RFC 3986 appendix C). U+00A0 is none of them and ends no link.
#[cfg(test)]
fn ends_a_link(c: char) -> bool {
    c.is_ascii_whitespace() || matches!(c, '"' | '<' | '>')
}

/// Whether `before`, the text up to a host, ends on what opens that host's
/// authority: `//`, or `//`, a userinfo and its `@` (RFC 3986 section 3.2.1).
/// A userinfo is read as a browser reads one, to the last `@` before the host.
#[cfg(test)]
fn opens_an_authority(before: &str) -> bool {
    let opening = before.strip_suffix('@').map_or(before, |userinfo| {
        userinfo.trim_end_matches(|c: char| !matches!(c, '/' | '?' | '#') && !ends_a_link(c))
    });
    opening.ends_with("//")
}

/// Whether a URL goes on after a host that `after` follows, past the root's
/// `.` (RFC 3986 section 3.2.2) and a port (section 3.2.3).
#[cfg(test)]
fn goes_on(after: &str) -> bool {
    let after = after.strip_prefix('.').unwrap_or(after);
    let after = after.strip_prefix(':').map_or(after, |port| {
        port.trim_start_matches(|c: char| c.is_ascii_digit())
    });
    let mut next = after.chars();
    match next.next() {
        Some('/') => true,
        Some('?' | '#') => next.next().is_some_and(|c| c.is_ascii_alphanumeric()),
        _ => false,
    }
}

/// What follows the site's host at each link to the site `text` writes, each
/// to the end of `text`. The host is read whole (RFC 3986 section 3.2.2),
/// never inside a longer host's name ([`extends_a_host`], RFC 1123 section 2.1).
/// It is a link where `//` opens its authority ([`opens_an_authority`]) or a
/// URL goes on after it ([`goes_on`]), and the site's name anywhere else, as a
/// sentence writes it (`.claude/decisions/docs-line-per-branch.md`,
/// 2026-12-08).
#[cfg(test)]
pub(crate) fn site_links(text: &str) -> Vec<&str> {
    let (_, host) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
    text.char_indices()
        .filter_map(|(at, _)| {
            let rest = strip_prefix_ignore_ascii_case(&text[at..], host)?;
            if extends_a_host(text[..at].chars().rev()) || extends_a_host(rest.chars()) {
                return None;
            }
            (opens_an_authority(&text[..at]) || goes_on(rest)).then_some(rest)
        })
        .collect()
}

/// Whether `rest`, what follows the site's host in a link, is on this CLI's
/// line, written the one way [`url_of`] writes a page's URL.
#[cfg(test)]
pub(crate) fn on_line(rest: &str) -> bool {
    on_line_of(env!("CARGO_PKG_VERSION_MAJOR"), rest)
}

/// [`on_line`], for the major `major`. The link ends where [`ends_a_link`]
/// says, and reads, in order and with nothing else: `/<major>.x/`; segments
/// [`is_route_segment`] accepts, each closed by `/`; at most one `#` and a
/// fragment of lowercase ASCII letters, digits, `-` and `_`; any run of `)`,
/// `]`, `'`, a backtick and `*`; at most one of `. , ; : ! ?`, the sentence's.
#[cfg(test)]
fn on_line_of(major: &str, rest: &str) -> bool {
    let written = rest.split(ends_a_link).next().unwrap_or_default();
    let Some(route) = written
        .strip_prefix('/')
        .and_then(|rest| rest.strip_prefix(major))
        .and_then(|rest| rest.strip_prefix(".x/"))
    else {
        return false;
    };
    let route = route
        .strip_suffix(['.', ',', ';', ':', '!', '?'])
        .unwrap_or(route);
    let route = route.trim_end_matches([')', ']', '\'', '`', '*']);
    let (path, fragment) = match route.split_once('#') {
        Some((path, fragment)) => (path, Some(fragment)),
        None => (route, None),
    };
    let anchors = |fragment: &str| {
        !fragment.is_empty()
            && fragment.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'_'
            })
    };
    fragment.is_none_or(anchors)
        && (path.is_empty() || path.ends_with('/'))
        && path.split_terminator('/').all(is_route_segment)
}

/// Whether `segment` names a line the site serves under its name, as
/// `docs/src/lines.mjs` reads one: `main`, or `<major>.x`.
fn is_line(segment: &str) -> bool {
    segment == "main"
        || segment.strip_suffix(".x").is_some_and(|major| {
            !major.is_empty()
                && major.bytes().all(|byte| byte.is_ascii_digit())
                && (major == "0" || !major.starts_with('0'))
        })
}

/// The slug a link names: its query and fragment dropped (RFC 3986 section 3,
/// from the first `?` or `#`), the site's own URL, with its scheme or without,
/// dropped, its slashes trimmed, a leading line's name dropped (the page is
/// this CLI's line's), the root `index`.
pub(crate) fn slug_of(link: &str) -> &str {
    let path = link.split(['?', '#']).next().unwrap_or_default();
    let path = on_site(path).unwrap_or(path).trim_matches('/');
    let (first, rest) = path.split_once('/').unwrap_or((path, ""));
    match if is_line(first) { rest } else { path } {
        "" => "index",
        slug => slug,
    }
}

/// The URL of the page `slug` names, under the line this CLI is cut from
/// (`<homepage>/<major>.x/<slug>/`, the line's home for `index`): the one
/// address of it that still serves this release's line once a newer major is
/// the site's latest, and the only place this crate builds a URL of the site.
pub(crate) fn url_of(slug: &str) -> String {
    url_of_on(
        env!("CARGO_PKG_HOMEPAGE"),
        env!("CARGO_PKG_VERSION_MAJOR"),
        slug,
    )
}

/// [`url_of`], for the major `major` of a release whose manifest names the
/// site `homepage`.
fn url_of_on(homepage: &str, major: &str, slug: &str) -> String {
    let (site, _) = site_and_host(homepage);
    match slug {
        "index" => format!("{site}/{major}.x/"),
        slug => format!("{site}/{major}.x/{slug}/"),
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
        assert!(held(NOT_FOUND).is_none());
        assert!(pages().iter().all(|page| page.slug != NOT_FOUND));
    }

    fn table(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
            .collect()
    }

    #[test]
    fn a_moved_route_leads_where_its_redirects_end() {
        let redirects = table(&[
            ("a", "b"),
            ("b", "c"),
            ("x", "y"),
            ("loop", "back"),
            ("back", "loop"),
            ("self", "self"),
        ]);

        assert_eq!(destination(&redirects, "x"), Some("y"));
        assert_eq!(destination(&redirects, "a"), Some("c"));
        assert_eq!(destination(&redirects, "b"), Some("c"));
        assert_eq!(destination(&redirects, "c"), None);
        assert_eq!(destination(&redirects, "loop"), None);
        assert_eq!(destination(&redirects, "self"), None);
    }

    #[test]
    fn a_chain_as_long_as_the_table_is_followed_to_its_end() {
        let redirects = table(&[("a", "b"), ("b", "c"), ("c", "d")]);

        assert_eq!(destination(&redirects, "a"), Some("d"));
    }

    #[test]
    fn a_redirect_table_reads_each_route_as_a_link_names_it() {
        assert_eq!(
            redirects_of(
                "section.json",
                r#"{"/old/": "/new/", "/a/b/": "/c/d/", "/gone/": "/"}"#.as_bytes()
            )
            .unwrap(),
            table(&[("old", "new"), ("a/b", "c/d"), ("gone", "index")])
        );
    }

    #[test]
    fn a_redirect_table_that_does_not_parse_is_refused_by_where_it_stops() {
        let error = redirects_of(
            "section.json",
            "{\n  \"/old/\": [\"marked-value\"]\n}".as_bytes(),
        )
        .unwrap_err();
        let chain = crate::error::chain(&error);

        assert!(
            chain.starts_with(
                "the redirect table section.json this CLI was built with does not parse: line 2, column "
            ),
            "{chain}"
        );
        assert!(!chain.contains("marked-value"), "{chain}");
        assert!(!chain.contains("/old/"), "{chain}");
    }

    #[test]
    fn every_table_of_the_folder_is_joined() {
        // Two routes a release served, filed in two sections' tables.
        let redirects = redirects().unwrap();

        assert_eq!(
            redirects.get("throttler").map(String::as_str),
            Some("rate-limiting")
        );
        assert_eq!(
            redirects.get("graphql/dataloader").map(String::as_str),
            Some("database/dataloaders")
        );
    }

    #[test]
    fn the_tables_are_read_only_when_the_slug_names_no_page() {
        let broken = || Err(CliError::Anyhow(anyhow::anyhow!("a table was read")));

        let page = page_by(broken, "getting-started").unwrap();
        assert_eq!(
            page.map(|page| page.slug).as_deref(),
            Some("getting-started")
        );
        assert!(page_by(broken, "no_page").is_err());
    }

    #[test]
    fn a_table_is_a_file_of_the_folder_named_for_its_section() {
        assert_eq!(section("queue.json"), Some("queue"));
        assert_eq!(
            section("coming-from-nestjs.json"),
            Some("coming-from-nestjs")
        );
        assert_eq!(section("7.json"), Some("7"));
        for file in [
            ".queue.json",
            "._throttler.json",
            ".DS_Store",
            ".json",
            "queue",
            "queue.JSON",
            "queue.json.bak",
            "Queue.json",
            "a_b.json",
            "a b.json",
            "a.b.json",
            "drivers/sqs.json",
            ".parked/queue.json",
            "queue.json/x",
        ] {
            assert_eq!(section(file), None, "{file}");
        }
    }

    #[test]
    fn only_the_tables_of_the_folder_are_read() {
        let files: [(&str, &[u8]); 6] = [
            (".queue.json", br#"{"/parked/": "/queue/"}"#),
            ("._throttler.json", b"\x00\x05\x16\x07 not JSON"),
            (
                ".parked/queue.json",
                br#"{"/parked/in/a/folder/": "/queue/"}"#,
            ),
            ("Queue.json", b"not JSON"),
            ("queue.json", br#"{"/queue/wiring/": "/queue/"}"#),
            ("throttler.json", br#"{"/throttler/": "/rate-limiting/"}"#),
        ];

        assert_eq!(
            redirects_in(files).unwrap(),
            table(&[("queue/wiring", "queue"), ("throttler", "rate-limiting")])
        );
    }

    #[test]
    fn a_table_that_does_not_parse_refuses_the_join_by_its_name() {
        let error = redirects_in([("queue.json", b"{".as_slice())]).unwrap_err();
        let chain = crate::error::chain(&error);

        assert!(
            chain.starts_with(
                "the redirect table queue.json this CLI was built with does not parse: line 1, column "
            ),
            "{chain}"
        );
    }

    #[test]
    fn an_upgrade_guide_is_named_upgrading_or_upgrading_dash() {
        for slug in ["upgrading", "upgrading-unreleased", "upgrading-8"] {
            assert!(is_upgrade_guide(slug), "{slug}");
        }
        for slug in [
            "upgradings",
            "upgrading/7-1",
            "cli/upgrading",
            "upgrade",
            "whats-new",
            "semver",
            "",
        ] {
            assert!(!is_upgrade_guide(slug), "{slug}");
        }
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
    fn a_file_named_off_a_page_s_path_has_no_slug() {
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
            "upgrading-no_page.mdx",
            "no_page/index.mdx",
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
    fn a_page_s_url_is_under_the_line_this_cli_is_cut_from() {
        let (site, _) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        let line = concat!(env!("CARGO_PKG_VERSION_MAJOR"), ".x");
        assert!(is_line(line), "{line}");
        assert_eq!(url_of("cli"), format!("{site}/{line}/cli/"));
        assert_eq!(
            url_of("cli/diagnostics"),
            format!("{site}/{line}/cli/diagnostics/")
        );
        assert_eq!(url_of("index"), format!("{site}/{line}/"));
        for slug in ["cli", "cli/diagnostics", "index"] {
            assert_eq!(slug_of(&url_of(slug)), slug);
        }
    }

    #[test]
    fn the_site_is_one_url_whatever_the_homepage_ends_with() {
        for homepage in ["https://nestrs.dev/", "https://nestrs.dev"] {
            assert_eq!(
                url_of_on(homepage, "7", "cli"),
                "https://nestrs.dev/7.x/cli/",
                "{homepage}"
            );
            assert_eq!(
                url_of_on(homepage, "7", "cli/diagnostics"),
                "https://nestrs.dev/7.x/cli/diagnostics/",
                "{homepage}"
            );
            assert_eq!(
                url_of_on(homepage, "7", "index"),
                "https://nestrs.dev/7.x/",
                "{homepage}"
            );
            assert_eq!(
                on_site_of(homepage, "https://nestrs.dev/cli/"),
                Some("/cli/"),
                "{homepage}"
            );
            assert_eq!(
                on_site_of(homepage, "nestrs.dev/cli/"),
                Some("/cli/"),
                "{homepage}"
            );
            assert_eq!(
                on_site_of(homepage, "https://nestrs.dev"),
                Some(""),
                "{homepage}"
            );
            assert_eq!(
                on_site_of(homepage, "nestrs.dev.example/cli/"),
                None,
                "{homepage}"
            );
        }
    }

    #[test]
    fn the_site_is_one_site_whatever_the_case_of_its_scheme_and_host() {
        for homepage in [
            "https://nestrs.dev",
            "https://NestRS.dev/",
            "HTTPS://NESTRS.DEV",
        ] {
            for (link, rest) in [
                ("https://nestrs.dev/cli/", Some("/cli/")),
                ("https://NestRS.dev/cli/", Some("/cli/")),
                ("HTTPS://NESTRS.DEV/cli/", Some("/cli/")),
                ("NestRS.dev/cli/", Some("/cli/")),
                ("NESTRS.DEV", Some("")),
                ("https://NestRS.dev/CLI/", Some("/CLI/")),
                ("NestRS.dev.example/cli/", None),
                ("HTTP://NestRS.dev/cli/", None),
                ("nestrs.de\u{e9}", None),
                ("https://nestrs.de\u{e9}/cli/", None),
                ("//nestrs.dev/cli/", None),
                ("//NestRS.dev/cli/", None),
                ("//nestrs.dev", None),
                ("https://u@nestrs.dev/cli/", None),
                ("https://nestrs.dev:443/cli/", None),
                ("https://nestrs.dev./cli/", None),
            ] {
                assert_eq!(on_site_of(homepage, link), rest, "{homepage} {link}");
            }
        }
    }

    #[test]
    fn a_link_to_the_site_is_told_from_the_site_s_name() {
        let (site, host) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        for (text, rest) in [
            (format!("See {site}."), "."),
            (format!("at {site}"), ""),
            (format!("or {site}#"), "#"),
            (format!("[x]({site}/cli/)"), "/cli/)"),
            (format!("on {host}/cli/"), "/cli/"),
            (format!("{host}/"), "/"),
            (format!("{host}?x=1"), "?x=1"),
            (format!("{host}#cli"), "#cli"),
            (format!("[the site](//{host})."), ")."),
            (format!("<a href=\"//{host}\">"), "\">"),
            (format!("//{host}/cli/"), "/cli/"),
        ] {
            assert_eq!(site_links(&text), [rest], "{text}");
        }
        for text in [
            format!("its path on {host}, or a link to it"),
            format!("not on {host}."),
            format!("the page's {host} URL"),
            format!("the folder sites/{host}, kept"),
            format!("is it on {host}? No"),
            format!("{host}#"),
            host.to_owned(),
        ] {
            assert!(site_links(&text).is_empty(), "{text}");
        }
        let both = format!("{site}/a/ then {host}, then {host}/b/");
        assert_eq!(site_links(&both), [&both[site.len()..], "/b/"]);
    }

    #[test]
    fn a_link_to_the_site_is_read_whatever_the_case_of_its_host() {
        let (site, host) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        let (site, host) = (site.to_ascii_uppercase(), host.to_ascii_uppercase());
        for (text, rest) in [
            (
                format!("See {site}/cli/ for the reference."),
                "/cli/ for the reference.",
            ),
            (format!("Part of [NestRS]({site})"), ")"),
            (format!("[x](//{host})"), ")"),
            (format!("on {host}/cli/"), "/cli/"),
            (format!("{host}#cli"), "#cli"),
            (
                format!("\u{2014} {host}/\u{e9}/ \u{2014}"),
                "/\u{e9}/ \u{2014}",
            ),
        ] {
            assert_eq!(site_links(&text), [rest], "{text}");
        }
        for text in [
            format!("its path on {host}, or a link to it"),
            format!("not on {host}."),
            host.clone(),
        ] {
            assert!(site_links(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_longer_host_s_name_is_no_link_to_the_site() {
        let (site, host) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        for text in [
            format!("[hackathon]({site}post.example/)"),
            format!("//{host}.example/cli/"),
            format!("{site}-x.example/cli/"),
            format!("https://docs.{host}/cli/"),
            format!("https://not{host}/cli/"),
            format!("my-{host}/cli/"),
            format!("{}POST.example/cli/", site.to_ascii_uppercase()),
        ] {
            assert!(site_links(&text).is_empty(), "{text}");
        }
        for (text, rest) in [
            (format!("{site}:443/cli/"), ":443/cli/"),
            (format!("{site}./cli/"), "./cli/"),
            (format!("//user@{host}/cli/"), "/cli/"),
            (format!("{site}\u{201d}"), "\u{201d}"),
            (format!("\u{2014}{host}/cli/"), "/cli/"),
            (format!("sites/.{host}/cli/"), "/cli/"),
            (format!("https://x.example/?to=//{host}/cli/"), "/cli/"),
            (format!("{site}_x/"), "_x/"),
        ] {
            assert_eq!(site_links(&text), [rest], "{text}");
        }
    }

    #[test]
    fn a_link_is_read_by_its_whole_authority() {
        let (_, host) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        let shouted = host.to_ascii_uppercase();
        for (text, rest) in [
            (format!("[docs](https://u@{host}:443/)"), ":443/)"),
            (format!("//u@{host}./cli/"), "./cli/"),
            (format!("//u@{host}?_x=1"), "?_x=1"),
            (format!("[mail](//u@{host})"), ")"),
            (format!("//@{host}"), ""),
            (format!("//a:b@c@{host}."), "."),
            (format!("//x\u{a0}y@{host}"), ""),
            (format!("//U@{shouted}:443"), ":443"),
            (format!("{host}:443/cli/"), ":443/cli/"),
            (format!("{host}./cli/"), "./cli/"),
            (format!("{host}.:443/cli/"), ".:443/cli/"),
            (format!("{host}:/cli/"), ":/cli/"),
            (format!("{host}:443#cli"), ":443#cli"),
            (format!("{host}.?q"), ".?q"),
            (format!("mail u@{host}/cli/"), "/cli/"),
        ] {
            assert_eq!(site_links(&text), [rest], "{text}");
        }
        for text in [
            format!("mail u@{host}, then"),
            format!("mail u@{host}"),
            format!("on {host}:443, the port"),
            format!("{host}:443"),
            format!("{host}: /cli/"),
            format!("{host}. /cli/"),
            format!("{host}.:"),
            format!("{host}:x/cli/"),
            format!("{host}:443?"),
            format!("a/b@{host}."),
            format!("// see u@{host}."),
            format!("/@{host}"),
        ] {
            assert!(site_links(&text).is_empty(), "{text}");
        }
        for stop in ['/', '?', '#', '"', '<', '>', '\t'] {
            let text = format!("//x{stop}y@{host}");
            assert!(site_links(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_link_is_on_the_line_only_written_as_a_page_s_route_under_it() {
        for rest in [
            "/7.x/",
            "/7.x/cli/",
            "/7.x/cli/diagnostics/#docs",
            "/7.x/a-b/9/#c_d-9",
            "/7.x/cli/).",
            "/7.x/cli/)) and",
            "/7.x/cli/\">x</a>",
            "/7.x/cli/\nRepository:",
            "/7.x/cli/'",
            "/7.x/cli/`,",
            "/7.x/cli/**",
            "/7.x/#top]",
            "/7.x/cli/?",
            "/7.x/cli/. Then",
            "/7.x/cli/<",
            "/7.x/cli/>",
        ] {
            assert!(on_line_of("7", rest), "{rest}");
        }
        for rest in [
            "",
            "/",
            "/cli/",
            "/7.x",
            "/7.x/cli",
            "/8.x/cli/",
            "/main/cli/",
            "/77.x/cli/",
            "/7.X/cli/",
            "/7.x/../cli/",
            "/7.x/cli/../../cli/",
            "/7.x/./cli/",
            "/7.x/%2e%2e/cli/",
            "/7.x/%2E%2E/cli/",
            "/7.x/.%2e/cli/",
            "/7.x/..",
            "/7.x/cli/..",
            "/7.x/..)",
            "/7.x/cli/)/../../../cli/",
            "/7.x/cli/\\..\\..\\cli/",
            "/7.x//cli/",
            "/7.x/CLI/",
            "/7.x/cli/?x=1",
            "/7.x/cli/#",
            "/7.x/cli/#a#b",
            "/7.x/cli/#Docs",
            "/7.x/cli/).)",
            "/7.x/cli/.,",
            "/7.x/llms.txt",
            "/7.x/cli/\u{e9}/",
            "/7.x/cli/\u{201d}",
            ":443/7.x/cli/",
            "./7.x/cli/",
            "@x/7.x/cli/",
            "/7.x/cli/&amp;",
            "/7.x/cli_x/",
            "/7.x/cli/_",
        ] {
            assert!(!on_line_of("7", rest), "{rest}");
        }
        assert!(on_line_of("12", "/12.x/"));
        assert!(!on_line_of("1", "/12.x/"));
        let (site, _) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        for page in pages() {
            let url = url_of(&page.slug);
            assert!(on_line(&url[site.len()..]), "{url}");
        }
    }

    #[test]
    fn a_link_written_as_the_site_s_url_names_its_page() {
        let (site, _) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        assert_eq!(
            slug_of(&format!("{site}/configuration/env-reference/")),
            "configuration/env-reference"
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
        let (_, host) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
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
        assert_eq!(slug_of(&format!("//{host}/cli/")), format!("{host}/cli"));
        let shouted = host.to_ascii_uppercase();
        assert_eq!(
            slug_of(&format!("//{shouted}/cli/")),
            format!("{shouted}/cli")
        );
    }

    #[test]
    fn a_link_whose_scheme_and_host_are_in_another_case_names_its_page() {
        let (site, host) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        let (site, host) = (site.to_ascii_uppercase(), host.to_ascii_uppercase());
        assert_eq!(slug_of(&format!("{site}/cli/#commands")), "cli");
        assert_eq!(
            slug_of(&format!("{host}/main/fundamentals/modules/?x=1")),
            "fundamentals/modules"
        );
        assert_eq!(slug_of(&site), "index");
        assert_eq!(slug_of(&format!("{host}/CLI/")), "CLI");
        assert_eq!(slug_of(&format!("{host}/MAIN/cli/")), "MAIN/cli");
    }

    #[test]
    fn a_link_under_a_line_s_name_names_its_page() {
        let (site, _) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        assert_eq!(
            slug_of(&format!("{site}/main/cli/diagnostics/#docs")),
            "cli/diagnostics"
        );
        assert_eq!(
            slug_of(&format!("{site}/8.x/fundamentals/modules/")),
            "fundamentals/modules"
        );
        assert_eq!(slug_of("/0.x/cli/"), "cli");
        assert_eq!(slug_of("/main/"), "index");
        assert_eq!(slug_of(&format!("{site}/12.x")), "index");
        for kept in [
            "/08.x/cli/",
            "/.x/cli/",
            "/x8.x/cli/",
            "/mains/cli/",
            "/cli/main/",
        ] {
            assert_eq!(slug_of(kept), kept.trim_matches('/'), "{kept}");
        }
    }

    #[test]
    fn a_link_s_query_is_dropped_with_its_fragment() {
        let (site, host) = site_and_host(env!("CARGO_PKG_HOMEPAGE"));
        assert_eq!(slug_of("/cli/?x=1#commands"), "cli");
        assert_eq!(slug_of("cli?x"), "cli");
        assert_eq!(slug_of("/cli/#a?b"), "cli");
        assert_eq!(slug_of("?x"), "index");
        assert_eq!(
            slug_of(&format!("{site}/cli/?utm_source=newsletter")),
            "cli"
        );
        assert_eq!(slug_of(&format!("{site}?x=1")), "index");
        assert_eq!(
            slug_of(&format!("{host}/fundamentals/modules/?x=1#y")),
            "fundamentals/modules"
        );
        assert_eq!(
            slug_of(&format!("{site}.example/cli/?x")),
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
        assert_eq!(title(b"---\ntitle: >-\n  Folded\n---\n"), None);
        assert_eq!(title(b"---\ntitle: |\n  Literal\n---\n"), None);
    }
}
