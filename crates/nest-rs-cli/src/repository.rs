//! The framework's repository, as the release this CLI is published from left it.

/// The repository's home, as the manifest names it.
pub(crate) const HOME: &str = env!("CARGO_PKG_REPOSITORY");

/// The feature every scaffold mirrors, from the repository's root.
pub(crate) const EXEMPLAR: &str = "demo/crates/features/src/users";

/// The URL of `path` in the repository at the tag this release is published
/// from, `v<version>`: `main` carries the next major, and a line's branch its
/// later minors, which a project on this one does not build. GitHub's `tree`
/// form, which serves a folder and redirects for a file; the only place this
/// crate builds a URL of the repository.
pub(crate) fn url_of(path: &str) -> String {
    format!(
        "{}/tree/v{}/{path}",
        HOME.trim_end_matches('/'),
        env!("CARGO_PKG_VERSION")
    )
}

#[cfg(test)]
mod tests {
    use super::{EXEMPLAR, url_of};

    #[test]
    fn a_file_of_the_repository_is_named_at_the_tag_this_release_is_published_from() {
        let repository = env!("CARGO_PKG_REPOSITORY");
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            url_of("demo/apps/api"),
            format!("{repository}/tree/v{version}/demo/apps/api")
        );
        assert_eq!(
            url_of(EXEMPLAR),
            format!("{repository}/tree/v{version}/demo/crates/features/src/users")
        );
    }
}
