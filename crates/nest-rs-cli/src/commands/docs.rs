//! `nestrs docs` — the documentation this CLI ships, at the release the project
//! builds.
//!
//! With no page it lists every page, sorted by slug under a line naming the
//! CLI's version; with one it writes that page's source to stdout byte for byte.
//! A page is named by its path on the site, read as a link: from the first `#`
//! dropped, the site's own URL dropped, its slashes trimmed, the root `index`;
//! the site's not-found page is none. Before writing anything, the command climbs from `-p` (or the working
//! directory) to the manifest giving `nest-rs` a version, reads the project's
//! release line off the `Cargo.lock` resolving that requirement (off the
//! requirement before a first build), and prints only when it is the line this
//! CLI was cut from: another line, or a requirement naming no one line that no
//! lock resolves, is refused with an empty stdout. A tree pinning no version —
//! no project, a `path` or `git` dependency — prints. A reader closing the pipe
//! early is no failure. It opens no socket and writes no file.

use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use crate::context::{framework_lock, nearest_framework_pin};
use crate::docs::{page, pages, slug_of, title};
use crate::error::{CliError, CliResult};
use crate::version::FrameworkLine;

pub(crate) struct DocsOptions {
    pub page: Option<String>,
    pub path: Option<PathBuf>,
}

pub(crate) fn run(opts: DocsOptions) -> CliResult<()> {
    let cli = FrameworkLine::of_cli();
    if let Some((manifest, pin)) = nearest_framework_pin(&super::resolve_start(opts.path))? {
        let (file, project) = match framework_lock(&manifest, &pin)? {
            Some((lock, version)) => (lock, FrameworkLine::of_version(&version)),
            None => match FrameworkLine::of_pin(&pin) {
                Some(line) => (manifest, line),
                None => {
                    return Err(CliError::DocsPinUnreadable {
                        pin,
                        cli: cli.to_string(),
                        manifest,
                    });
                }
            },
        };
        gate(cli, project, file)?;
    }

    match opts.page {
        None => emit(std::io::stdout().lock(), index().as_bytes()),
        Some(link) => {
            let slug = slug_of(&link);
            let page = page(slug).ok_or_else(|| CliError::DocsPageNotFound {
                page: slug.to_owned(),
                cli: cli.to_string(),
            })?;
            emit(std::io::stdout().lock(), &page.source)
        }
    }
}

/// Whether this CLI's docs are the project's: its own line prints, a line
/// published without the command has no CLI to name, and any other is refused
/// by the CLI to install.
fn gate(cli: FrameworkLine, project: FrameworkLine, file: PathBuf) -> CliResult<()> {
    if project == cli {
        return Ok(());
    }
    if project <= FrameworkLine::LAST_WITHOUT_DOCS {
        return Err(CliError::DocsOfALineShippingNone {
            cli: cli.to_string(),
            project: project.to_string(),
            file,
        });
    }
    Err(CliError::DocsOfAnotherLine {
        cli: cli.to_string(),
        project: project.to_string(),
        file,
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
        let error = gate(line("9.4"), line("7.0"), lock()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "this CLI ships the docs of nest-rs 9.4, and the project is on nest-rs 7.0 \
             (`/p/Cargo.lock`): no CLI ships that line's docs — `nestrs docs` joined the \
             published CLI after nest-rs 7.0"
        );

        let error = gate(line("9.4"), line("6.1"), lock()).unwrap_err();
        assert!(
            matches!(error, CliError::DocsOfALineShippingNone { .. }),
            "{error}"
        );
    }

    #[test]
    fn another_line_shipping_the_command_is_refused_by_its_cli() {
        for project in ["7.1", "9.3", "9.5", "10.0"] {
            let error = gate(line("9.4"), line(project), lock()).unwrap_err();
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
    fn the_cli_s_own_line_prints() {
        assert!(gate(line("9.4"), line("9.4"), lock()).is_ok());
        assert!(gate(line("7.0"), line("7.0"), lock()).is_ok());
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
