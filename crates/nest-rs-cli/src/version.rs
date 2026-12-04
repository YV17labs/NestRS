//! The framework version a freshly scaffolded project pins — one source of
//! truth, derived so it can never drift.
//!
//! Derived from the CLI's own version: the workspace publishes in lockstep, so
//! the CLI's `major.minor` is the framework line it was cut from. The file also
//! holds [`FrameworkLine`], the release line a project is read at.

use std::fmt;

/// The semver requirement (`"<major>.<minor>"`) generated manifests pin for
/// every `nest-rs-*` crate. Tracks the CLI's own `CARGO_PKG_VERSION`, so a
/// lockstep release moves it with zero manual edits.
pub(crate) fn framework_req() -> String {
    FrameworkLine::of_cli().to_string()
}

/// A framework release line, `<major>.<minor>`: what a manifest pins, and what
/// this CLI was cut from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FrameworkLine {
    major: u64,
    minor: u64,
}

impl FrameworkLine {
    /// The last published release line whose CLI has no `docs` command: every
    /// line published after it ships one.
    pub(crate) const LAST_WITHOUT_DOCS: Self = Self { major: 7, minor: 0 };

    /// The line a `nest-rs` requirement pins: its floor's `<major>.<minor>`,
    /// read through one leading `^`, `~` or `=`. `None` for a requirement
    /// naming several lines — a comma, a comparator, a wildcard.
    pub(crate) fn of_pin(req: &str) -> Option<Self> {
        let req = req.trim();
        if req.contains(',') {
            return None;
        }
        let req = req.strip_prefix(['^', '~', '=']).unwrap_or(req).trim();
        let mut parts = req.split('.');
        let major = number(parts.next()?)?;
        let minor = parts.next().map_or(Some(0), number)?;
        if parts
            .next()
            .is_some_and(|patch| matches!(patch, "*" | "x" | "X"))
        {
            return None;
        }
        Some(Self { major, minor })
    }

    /// The line a resolved version belongs to.
    pub(crate) fn of_version(version: &semver::Version) -> Self {
        Self {
            major: version.major,
            minor: version.minor,
        }
    }

    /// The line this CLI was cut from.
    #[expect(
        clippy::expect_used,
        reason = "Cargo refuses a package whose version is not semver"
    )]
    pub(crate) fn of_cli() -> Self {
        Self::of_pin(env!("CARGO_PKG_VERSION")).expect("CARGO_PKG_VERSION is semver")
    }
}

impl fmt::Display for FrameworkLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// A version component: non-empty ASCII digits.
fn number(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn req_is_major_minor_of_the_cli() {
        let want: String = env!("CARGO_PKG_VERSION")
            .split('.')
            .take(2)
            .collect::<Vec<_>>()
            .join(".");
        assert_eq!(framework_req(), want);
    }

    #[test]
    fn req_drops_the_patch_component() {
        // A `"0.2"` requirement (= `^0.2`) accepts every 0.2.x patch; pinning
        // the patch would reject the very fixes a lockstep release ships.
        assert_eq!(framework_req().split('.').count(), 2);
    }

    fn line(major: u64, minor: u64) -> Option<FrameworkLine> {
        Some(FrameworkLine { major, minor })
    }

    #[test]
    fn a_pin_reads_as_the_line_of_its_floor() {
        assert_eq!(FrameworkLine::of_pin("7.0"), line(7, 0));
        assert_eq!(FrameworkLine::of_pin("7"), line(7, 0));
        assert_eq!(FrameworkLine::of_pin("^7.2.1"), line(7, 2));
        assert_eq!(FrameworkLine::of_pin("~7.3"), line(7, 3));
        assert_eq!(FrameworkLine::of_pin("=7.0.0"), line(7, 0));
        assert_eq!(FrameworkLine::of_pin(" 7.0 "), line(7, 0));
        assert_eq!(FrameworkLine::of_pin("7.0.0-rc.1"), line(7, 0));
    }

    #[test]
    fn a_requirement_naming_several_lines_reads_as_none() {
        for req in [
            ">=7.1, <8",
            "^7.2, <7.5",
            "*",
            "7.*",
            "7.x",
            "7.0.*",
            "7.0.x",
            "7.0.X",
            "+7.0",
            "",
        ] {
            assert_eq!(FrameworkLine::of_pin(req), None, "{req}");
        }
    }
}
