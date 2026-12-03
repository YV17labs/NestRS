//! `nestrs docs` — the documentation this CLI ships, at the release the project
//! builds.
//!
//! With no page it lists every page, sorted by slug under a line naming the
//! CLI's version; with one it writes that page's source to stdout byte for byte.
//! A page is named by its path on the site, read as a link: from the first `?`
//! or `#` dropped, the site's own URL dropped, written with its scheme or without,
//! its slashes trimmed, the root `index`; the site's not-found page is none,
//! nor is a file the site reads as no page. Before writing anything, the command
//! reads the project as Cargo lays it out: the `nest-rs` requirement of the
//! package `-p` (or the working directory) stands in, else of its workspace
//! root, and the release line that workspace's `Cargo.lock` resolves it to —
//! the release the requirement admits (the requirement itself before a first
//! build, or once the lock no longer admits it), or, under a root naming no
//! `nest-rs`, the one line its lock's releases are on: its lock alone, never
//! its members' manifests. It prints only on the line this CLI was cut from,
//! but for an upgrade guide on a line below it: another line, a requirement
//! naming no one line that no lock resolves, or a root whose lock holds several
//! lines is refused with an empty stdout. A tree on no release — no project, a
//! `path` or `git` dependency, a lock holding no release of `nest-rs` — prints.
//! A reader closing the pipe early is no failure. It opens no socket and writes
//! no file.

use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use crate::context::{
    FrameworkPin, framework_lock, framework_lock_releases, nearest_framework_pin,
};
use crate::docs::{Page, is_upgrade_guide, page, pages, slug_of, title, upgrade_guides};
use crate::error::{CliError, CliResult};
use crate::version::FrameworkLine;

pub(crate) struct DocsOptions {
    pub page: Option<String>,
    pub path: Option<PathBuf>,
}

pub(crate) fn run(opts: DocsOptions) -> CliResult<()> {
    let cli = FrameworkLine::of_cli();
    let asked = opts
        .page
        .as_deref()
        .map(slug_of)
        .map(|slug| page(slug).map(|held| (slug, held)))
        .transpose()?;
    if let Some(pin) = nearest_framework_pin(&super::resolve_start(opts.path))?
        && let Some((file, project)) = project_line(pin, cli)?
    {
        gate(
            cli,
            project,
            file,
            asks_an_upgrade_guide(asked.as_ref()),
            upgrade_guides,
        )?;
    }

    match asked {
        None => emit(std::io::stdout().lock(), index().as_bytes()),
        Some((slug, held)) => {
            let page = held.ok_or_else(|| CliError::DocsPageNotFound {
                page: slug.to_owned(),
                cli: cli.to_string(),
            })?;
            emit(std::io::stdout().lock(), &page.source)
        }
    }
}

/// Whether the page asked for is an upgrade guide: decided on the page held, a
/// redirect's destination, never on the route the argument named.
fn asks_an_upgrade_guide(asked: Option<&(&str, Option<Page>)>) -> bool {
    matches!(asked, Some((_, Some(held))) if is_upgrade_guide(&held.slug))
}

/// The project's release line and the file it was read from: the lock's where
/// it resolves the pin, else the requirement's own. `None` under a root naming
/// no `nest-rs` whose lock holds no release of it.
fn project_line(
    pin: FrameworkPin,
    cli: FrameworkLine,
) -> CliResult<Option<(PathBuf, FrameworkLine)>> {
    match pin {
        FrameworkPin::Requirement { manifest, req } => {
            if let Some((lock, version)) = framework_lock(&manifest, &req)? {
                return Ok(Some((lock, FrameworkLine::of_version(&version))));
            }
            match FrameworkLine::of_pin(&req) {
                Some(line) => Ok(Some((manifest, line))),
                None => Err(CliError::DocsPinUnreadable {
                    pin: req,
                    cli: cli.to_string(),
                    manifest,
                }),
            }
        }
        FrameworkPin::LockAlone { manifest } => {
            let Some((lock, releases)) = framework_lock_releases(&manifest)? else {
                return Ok(None);
            };
            let mut lines: Vec<FrameworkLine> =
                releases.iter().map(FrameworkLine::of_version).collect();
            lines.dedup();
            match lines.as_slice() {
                [line] => Ok(Some((lock, *line))),
                _ => Err(CliError::DocsOfSeveralLines {
                    lines: lines
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    cli: cli.to_string(),
                    lock,
                    manifest,
                }),
            }
        }
    }
}

/// Whether this CLI's docs are the project's: its own line prints, as does an
/// upgrade guide on a line below it, the project that guide is written for; a
/// line published without the command has no CLI to name, and any other is
/// refused by the CLI to install.
fn gate(
    cli: FrameworkLine,
    project: FrameworkLine,
    file: PathBuf,
    guide: bool,
    guides: impl FnOnce() -> Vec<String>,
) -> CliResult<()> {
    if project == cli || (guide && project < cli) {
        return Ok(());
    }
    // A guide moves a project up: on a line above this CLI's, none is its own.
    let guides = if project < cli { guides() } else { Vec::new() };
    if project <= FrameworkLine::LAST_WITHOUT_DOCS {
        return Err(CliError::DocsOfALineShippingNone {
            cli: cli.to_string(),
            project: project.to_string(),
            file,
            guides,
        });
    }
    Err(CliError::DocsOfAnotherLine {
        cli: cli.to_string(),
        project: project.to_string(),
        file,
        guides,
    })
}

/// The list of pages, under the line naming this CLI's version.
fn index() -> String {
    let pages = pages();
    let width = pages.iter().map(|page| page.slug.len()).max().unwrap_or(0);
    let mut out = format!(
        "NestRS {} documentation — `nestrs docs <page>` prints a page.\n\n",
        env!("CARGO_PKG_VERSION")
    );
    for page in &pages {
        match title(&page.source) {
            Some(title) => out.push_str(&format!("{:<width$}  {title}\n", page.slug)),
            None => out.push_str(&format!("{}\n", page.slug)),
        }
    }
    out
}

fn emit(mut out: impl Write, bytes: &[u8]) -> CliResult<()> {
    match out.write_all(bytes).and_then(|()| out.flush()) {
        // A reader that closed the pipe (`nestrs docs upgrading | head`) has
        // read what it wanted.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(CliError::Anyhow(
            anyhow::Error::new(e).context("cannot write to stdout"),
        )),
        Ok(()) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs::page_by;

    /// A stdout refusing every write with `kind`.
    struct Refusing(ErrorKind);

    impl Write for Refusing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(self.0.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Err(self.0.into())
        }
    }

    fn line(req: &str) -> FrameworkLine {
        FrameworkLine::of_pin(req).unwrap()
    }

    fn lock() -> PathBuf {
        PathBuf::from("/p/Cargo.lock")
    }

    #[test]
    fn a_line_published_before_the_command_has_no_cli_to_install() {
        let error = gate(line("9.4"), line("7.0"), lock(), false, Vec::new).unwrap_err();
        assert_eq!(
            error.to_string(),
            "this CLI ships the docs of nest-rs 9.4, and the project is on nest-rs 7.0 \
             (`/p/Cargo.lock`): no CLI ships that line's docs — `nestrs docs` joined the \
             published CLI after nest-rs 7.0"
        );

        let error = gate(line("9.4"), line("6.1"), lock(), false, Vec::new).unwrap_err();
        assert!(
            matches!(error, CliError::DocsOfALineShippingNone { .. }),
            "{error}"
        );
    }

    #[test]
    fn another_line_shipping_the_command_is_refused_by_its_cli() {
        for project in ["7.1", "9.3", "9.5", "10.0"] {
            let error = gate(line("9.4"), line(project), lock(), false, Vec::new).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "this CLI ships the docs of nest-rs 9.4, and the project is on nest-rs \
                     {project} (`/p/Cargo.lock`): install that line's CLI with `cargo install \
                     --locked nest-rs-cli --version '~{project}'`"
                )
            );
        }
    }

    #[test]
    fn a_pin_naming_no_one_line_names_the_manifest_and_what_to_pin() {
        let error = CliError::DocsPinUnreadable {
            pin: ">=6.0, <8.0".into(),
            cli: "7.1".into(),
            manifest: "/p/Cargo.toml".into(),
        };
        assert_eq!(
            error.to_string(),
            "`/p/Cargo.toml` pins nest-rs `>=6.0, <8.0`, which names no one release line, and \
             no `Cargo.lock` resolves it to one, so no docs are known to be its own: pin \
             `<major>.<minor>` — this CLI ships the docs of 7.1"
        );
    }

    #[test]
    fn a_root_on_several_lines_names_them_and_no_cli() {
        let error = CliError::DocsOfSeveralLines {
            lines: "7.1, 8.0".into(),
            cli: "7.1".into(),
            lock: lock(),
            manifest: "/p/Cargo.toml".into(),
        };
        assert_eq!(
            error.to_string(),
            "`/p/Cargo.lock` resolves nest-rs to several release lines (7.1, 8.0) and \
             `/p/Cargo.toml` pins none, so no docs are known to be the workspace's: run \
             `nestrs docs` from a member that pins nest-rs, or name one with `-p` — this CLI \
             ships the docs of 7.1"
        );
    }

    #[test]
    fn the_cli_s_own_line_prints() {
        assert!(gate(line("9.4"), line("9.4"), lock(), false, Vec::new).is_ok());
        assert!(gate(line("7.0"), line("7.0"), lock(), false, Vec::new).is_ok());
    }

    #[test]
    fn an_upgrade_guide_prints_on_a_line_below_the_cli_s_and_on_none_above() {
        for project in ["9.3", "8.0", "7.0", "6.1"] {
            assert!(
                gate(line("9.4"), line(project), lock(), true, Vec::new).is_ok(),
                "{project}"
            );
        }
        for project in ["9.5", "10.0"] {
            assert!(
                matches!(
                    gate(line("9.4"), line(project), lock(), true, Vec::new),
                    Err(CliError::DocsOfAnotherLine { .. })
                ),
                "{project}"
            );
        }
        assert!(matches!(
            gate(line("9.4"), line("9.3"), lock(), false, Vec::new),
            Err(CliError::DocsOfAnotherLine { .. })
        ));
    }

    /// The slug of the page an ask resolved to.
    fn page_held<'a>(asked: &'a (&str, Option<Page>)) -> Option<&'a str> {
        asked.1.as_ref().map(|page| page.slug.as_str())
    }

    #[test]
    fn an_upgrade_guide_is_the_page_held_never_the_route_asked() {
        // No page's path holds a `_` (`docs::slug`): no page the site gains can
        // stand at a fixture route and be held before the table is read.
        let table =
            r#"{"/upgrading-old_route/": "/getting-started/", "/moved_guide/": "/upgrading/"}"#;
        let ask = |link: &'static str| {
            let slug = slug_of(link);
            (slug, page_by(table, slug).unwrap())
        };

        // A refusal asserted on a page this CLI no longer holds passes on `None`:
        // each ask is held to the page it resolved to first.
        let moved_guide = ask("/moved_guide/");
        assert!(!is_upgrade_guide(moved_guide.0));
        assert_eq!(page_held(&moved_guide), Some("upgrading"));
        assert!(asks_an_upgrade_guide(Some(&moved_guide)));
        assert!(asks_an_upgrade_guide(Some(&ask("upgrading"))));

        let guide_shaped_route = ask("/upgrading-old_route/");
        assert!(is_upgrade_guide(guide_shaped_route.0));
        assert_eq!(page_held(&guide_shaped_route), Some("getting-started"));
        assert!(!asks_an_upgrade_guide(Some(&guide_shaped_route)));

        let another_page = ask("getting-started");
        assert_eq!(page_held(&another_page), Some("getting-started"));
        assert!(!asks_an_upgrade_guide(Some(&another_page)));

        let no_page = ask("upgrading-no_page");
        assert!(is_upgrade_guide(no_page.0));
        assert_eq!(page_held(&no_page), None);
        assert!(!asks_an_upgrade_guide(Some(&no_page)));
        assert!(!asks_an_upgrade_guide(None));
    }

    fn guides() -> Vec<String> {
        vec!["upgrading".to_owned(), "upgrading-unreleased".to_owned()]
    }

    #[test]
    fn a_refusal_on_a_line_below_names_the_upgrade_guides_that_print() {
        let error = gate(line("9.4"), line("9.3"), lock(), false, guides).unwrap_err();
        assert_eq!(
            error.to_string(),
            "this CLI ships the docs of nest-rs 9.4, and the project is on nest-rs 9.3 \
             (`/p/Cargo.lock`): install that line's CLI with `cargo install --locked \
             nest-rs-cli --version '~9.3'`; this CLI's upgrade guides print all the same: \
             `nestrs docs upgrading`, `nestrs docs upgrading-unreleased`"
        );

        let error = gate(line("9.4"), line("7.0"), lock(), false, guides).unwrap_err();
        assert_eq!(
            error.to_string(),
            "this CLI ships the docs of nest-rs 9.4, and the project is on nest-rs 7.0 \
             (`/p/Cargo.lock`): no CLI ships that line's docs — `nestrs docs` joined the \
             published CLI after nest-rs 7.0; this CLI's upgrade guides print all the same: \
             `nestrs docs upgrading`, `nestrs docs upgrading-unreleased`"
        );
    }

    #[test]
    fn a_refusal_on_a_line_above_names_no_upgrade_guide() {
        for project in ["9.5", "10.0"] {
            let error = gate(line("9.4"), line(project), lock(), false, guides).unwrap_err();
            let text = error.to_string();
            assert!(
                text.ends_with(&format!("--version '~{project}'`")),
                "{text}"
            );
        }
    }

    #[test]
    fn a_cli_holding_no_upgrade_guide_ends_its_refusal_as_before() {
        let error = gate(line("9.4"), line("9.3"), lock(), false, Vec::new).unwrap_err();
        let text = error.to_string();
        assert!(text.ends_with("--version '~9.3'`"), "{text}");
    }

    #[test]
    fn a_reader_that_closed_the_pipe_is_no_failure() {
        assert!(emit(Refusing(ErrorKind::BrokenPipe), b"page").is_ok());
    }

    #[test]
    fn a_write_the_system_refuses_is_named() {
        let error = emit(Refusing(ErrorKind::StorageFull), b"page").unwrap_err();

        assert!(
            crate::error::chain(&error).starts_with("cannot write to stdout"),
            "{error}"
        );
    }

    #[test]
    fn the_index_lists_each_page_once_under_the_cli_s_version() {
        let index = index();
        let mut lines = index.lines();

        assert_eq!(
            lines.next(),
            Some(
                format!(
                    "NestRS {} documentation — `nestrs docs <page>` prints a page.",
                    env!("CARGO_PKG_VERSION")
                )
                .as_str()
            )
        );
        assert_eq!(lines.next(), Some(""));
        let slugs: Vec<&str> = lines
            .map(|line| {
                line.split_once("  ")
                    .map_or(line, |(slug, _)| slug)
                    .trim_end()
            })
            .collect();
        let expected: Vec<String> = pages().into_iter().map(|page| page.slug).collect();
        assert_eq!(slugs, expected);
    }
}
